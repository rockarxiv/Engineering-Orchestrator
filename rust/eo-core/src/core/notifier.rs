//! `notifier`: the inbox's badge and notifications, in the core (rust/CORE.md §2, W2; §1.10's
//! "Inbox notifier"). While Rust owns `notifier` the backend reads no inbox and shows nothing
//! (`startMain`'s `rust.has("notifier")`): it tells the core when to read, `core.notifier.refresh`,
//! and the core reads, sets the badge and shows what is new. `EO_RUST_OFF=notifier` returns it.
//!
//! What a read does is `notifications.ts`'s `createInboxNotifier`, rule for rule:
//!
//! - the badge is every open mention and open message (`listInbox`'s `openCount`), set on every
//!   read, Do Not Disturb or not;
//! - a *blocking* mention notifies, never a preview's; and every open message EO sent the person;
//! - each one at most once, by comment or message id (`announced`), and nothing that was already
//!   open at the first read (`primed`: a relaunch does not re-announce what the person knew);
//! - an id answered or handled is forgotten, so a re-opened one notifies again.
//!
//! *When* it reads stays with the backend until the engine moves (W7): the baseline at launch,
//! and the coalesced reads every change the engine announces and every `messages:changed` asks
//! for (`remoteInboxNotifier`, on the backend's timers). CORE.md's plan was a window here over
//! every relayed `items:changed`/`runs:changed`/`messages:changed` push; that reads more often
//! than the backend does, and a window on the core's timers closes after the backend's timers
//! due at the same instant rather than in the order they were set, which reads at other moments.
//!
//! And the read itself is the backend's, carried with the ask (`refresh`'s `inbox`,
//! `readInboxForNotifier`): taken on its connection at the moment `createInboxNotifier` would have
//! read. A read here when the ask arrives is one pipe round trip later, and the backend goes on
//! writing in between: a question posted and its run parked in that gap would be read a read
//! early, and notified a step before the TypeScript does (H2a). So a notification comes no
//! sooner, no later and never twice. A refresh with no reading (an ask from a caller that has
//! none, such as the core's own loop once it owns `core`) reads here, at once.
//!
//! A notification is shown through the [`Machine`] (`notify`, with an id of its own), and its
//! click comes back here (`core.notifier.clicked`, from the shell's `notificationClicked`): the
//! main window raised, and the item or the Inbox opened (`navigate`), once.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::core::actor::{Core, Install, LocalAnswer, Subsystem};
use crate::core::machine::Machine;
use crate::ported::js;
use crate::ported::store::Store;
use crate::ported::write::Pusher;

/// The subsystem's name: `core.notifier.*`, and what `rustOwns` names.
pub const NAME: &str = "notifier";

/// `DND_KEY`: Do Not Disturb, which silences notifications and leaves the badge.
const DND_KEY: &str = "notifications.doNotDisturb";

/// What the subsystem is made with. `Send`, so the shell can hand it to the core's thread.
pub struct Config {
    pub store: Arc<Store>,
    /// Where a click's `navigate` goes: the backend, which pushes it to every window.
    pub pusher: Arc<dyn Pusher>,
    /// Where the badge is set and a notification shown.
    pub machine: Arc<dyn Machine>,
}

/// The subsystem, on the actor.
pub struct Notifier {
    deps: Config,
    /// Comment and message ids already announced (or already open at the baseline).
    announced: RefCell<HashSet<String>>,
    primed: Cell<bool>,
    /// What each notification opens when clicked, by its id.
    clicks: RefCell<HashMap<i64, String>>,
    next_notification: Cell<i64>,
}

/// `notifier`, as [`crate::core::Config::subsystems`] takes it.
pub fn install(config: Config) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |_: &Rc<Core>| Rc::new(Notifier::new(config)) as Rc<dyn Subsystem>),
    )
}

/// `truncateForGlance`: a notification is a glance, at most 140 UTF-16 units.
fn truncate_for_glance(body: &str) -> String {
    let units: Vec<u16> = body.encode_utf16().collect();
    if units.len() <= 140 {
        return body.to_owned();
    }
    // JavaScript's `slice` may split a surrogate pair; the half left over is not a character
    // the shell can be sent, so it becomes U+FFFD (the backend's line would not parse at all).
    format!("{}…", String::from_utf16_lossy(&units[..139]))
}

/// One open mention, as the notifier reads it off `listInbox`.
struct Mention {
    comment_id: String,
    item_id: String,
    item_key: String,
    body: String,
    blocking: bool,
    preview: bool,
}

impl Notifier {
    pub fn new(deps: Config) -> Self {
        Self {
            deps,
            announced: RefCell::new(HashSet::new()),
            primed: Cell::new(false),
            clicks: RefCell::new(HashMap::new()),
            next_notification: Cell::new(0),
        }
    }

    /// `refresh`: the inbox as `reading` shows it (the backend's read, `readInboxForNotifier`),
    /// or as read here now where there is none; sets the badge, and notifies what is new.
    pub fn refresh(&self, reading: Option<&Value>) {
        let (inbox, do_not_disturb) = match reading {
            Some(reading) => (
                json!({
                    "items": reading["items"],
                    "messages": reading["messages"],
                    "summary": { "openCount": reading["openCount"] },
                }),
                reading["doNotDisturb"].as_bool().unwrap_or(false),
            ),
            None => match self.read() {
                Some(read) => read,
                None => return,
            },
        };
        let count = inbox["summary"]["openCount"].clone();
        self.deps
            .machine
            .perform("setBadgeCount", json!({ "count": count }));

        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let mentions: Vec<Mention> = inbox["items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|item| Mention {
                        comment_id: text(&item["commentId"]),
                        item_id: text(&item["itemId"]),
                        item_key: text(&item["itemKey"]),
                        body: text(&item["body"]),
                        blocking: item["blocking"].as_bool().unwrap_or(false),
                        preview: item["preview"].as_bool().unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let messages: Vec<(String, String)> = inbox["messages"]
            .as_array()
            .map(|messages| {
                messages
                    .iter()
                    .map(|message| (text(&message["id"]), text(&message["body"])))
                    .collect()
            })
            .unwrap_or_default();

        let announce = self.primed.get() && !do_not_disturb;
        for mention in mentions.iter().filter(|m| m.blocking && !m.preview) {
            if !self
                .announced
                .borrow_mut()
                .insert(mention.comment_id.clone())
            {
                continue;
            }
            if announce {
                self.notify(
                    format!("{} needs you", mention.item_key),
                    &mention.body,
                    format!("/items/{}", mention.item_id),
                );
            }
        }
        for (id, body) in &messages {
            if !self.announced.borrow_mut().insert(id.clone()) {
                continue;
            }
            if announce {
                self.notify("EO needs you".to_owned(), body, "/inbox".to_owned());
            }
        }

        // Forget what is no longer open, so a re-opened one can notify again.
        let open: HashSet<&str> = mentions
            .iter()
            .map(|m| m.comment_id.as_str())
            .chain(messages.iter().map(|(id, _)| id.as_str()))
            .collect();
        self.announced
            .borrow_mut()
            .retain(|id| open.contains(id.as_str()));
        self.primed.set(true);
    }

    /// The inbox and Do Not Disturb, read here now: `listInbox` and `DND_KEY`.
    fn read(&self) -> Option<(Value, bool)> {
        let inbox = match self
            .deps
            .store
            .read(|connection| Ok(crate::ported::items::unscoped_inbox(connection)))
        {
            Ok(Ok(inbox)) => inbox,
            Ok(Err(error)) | Err(error) => {
                eprintln!("[eo] could not read the inbox for the badge: {error}");
                return None;
            }
        };
        match self.deps.store.setting(DND_KEY) {
            Ok(value) => Some((inbox, value.as_ref().is_some_and(js::truthy))),
            Err(error) => {
                eprintln!("[eo] could not read the inbox for the badge: {error}");
                None
            }
        }
    }

    fn notify(&self, title: String, body: &str, opens: String) {
        // The shell's notification ids are i32 (apps/shell/LINK.md), so they wrap well inside one.
        let id = self.next_notification.get();
        self.next_notification.set((id + 1) % 0x7fff_ffff);
        self.clicks.borrow_mut().insert(id, opens);
        self.deps.machine.perform(
            "notify",
            json!({ "title": title, "body": truncate_for_glance(body), "id": id }),
        );
    }

    /// A notification was clicked: the main window forward, and what it was about opened.
    pub fn clicked(&self, id: i64) {
        let Some(opens) = self.clicks.borrow_mut().remove(&id) else {
            return;
        };
        self.deps.machine.perform("showWindow", json!({}));
        self.deps.pusher.push("navigate", json!({ "to": opens }));
    }
}

impl Subsystem for Notifier {
    fn call(&self, _core: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        match method {
            "refresh" => self.refresh(args.get("inbox").filter(|inbox| inbox.is_object())),
            "clicked" => {
                if let Some(id) = args.get("id").and_then(Value::as_i64) {
                    self.clicked(id);
                }
            }
            _ => return None,
        }
        Some(Box::pin(std::future::ready(Ok(Value::Null))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_body_is_cut_to_a_glance() {
        assert_eq!(truncate_for_glance("short"), "short");
        let exact = "x".repeat(140);
        assert_eq!(truncate_for_glance(&exact), exact);
        let long = "y".repeat(141);
        assert_eq!(truncate_for_glance(&long), format!("{}…", "y".repeat(139)));
        // Counted in UTF-16 units, as `.length` and `.slice` count.
        let wide = format!("{}{}", "é".repeat(138), "😀😀");
        assert_eq!(
            truncate_for_glance(&wide),
            format!("{}\u{fffd}…", "é".repeat(138))
        );
    }
}
