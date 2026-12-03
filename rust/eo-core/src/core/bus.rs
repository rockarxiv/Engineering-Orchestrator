//! The write announcements (rust/CORE.md §1.9): `db/*Events.ts`, in Rust.
//!
//! In the TypeScript each bus is a `WeakMap<Db, Set<listener>>`, fired after its write commits
//! and muted by `withEventsHeld` (`db/heldEvents.ts`). The listeners are why a write is not just
//! a row: the engine's announcers, the outbound queue, the trial loop, the consolidator. This is
//! the same arrangement for the core: one [`Bus`], owned by the actor, whose subscribers will
//! replace the backend's listeners wave by wave.
//!
//! Its vocabulary is the link's (CORE.md, rule 4): an [`Announcement`] is one of
//! `ShellEffectSchema`'s effects (`ipc/shellEffects.ts`), spelled as they are on the wire. A kind
//! is added there first, as PORTING.md says, and then here.
//!
//! Until a listener moves, Node holds it. So what Rust announces is also forwarded to Node as the
//! existing `effect` line (apps/shell/LINK.md), as the ported writes' effects are today, for as long as the
//! subsystem that owns that kind's listeners in Node is not Rust's ([`listeners_owner`]). What
//! Node announces about its own writes arrives the other way ([`Bus::heard`]) and reaches only
//! the Rust subscribers: it is never echoed back.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::owns::RustOwns;

/// Who a settled mention was waiting on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MentionTarget {
    Human,
    Agent,
}

/// `AssignmentAsked` (`db/assignmentEvents.ts`): a claim, assignment or takeover sent to the
/// organisation's record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum AssignmentAsked {
    Claim {
        item_id: String,
        comment_id: String,
    },
    Assign {
        item_id: String,
        person_id: String,
        comment_id: String,
    },
    Takeover {
        item_id: String,
        from_person_id: String,
        comment_id: String,
    },
}

/// One write announcement: a `ShellEffectSchema` effect, field for field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Announcement {
    /// `engine.notifyStateChange`.
    StateChanged { promptly: bool },
    /// `notifyCommentPosted`.
    CommentPosted {
        comment_id: String,
        stays_here: bool,
        ends_run: bool,
    },
    /// `notifyCommentPinned`.
    CommentPinned {
        comment_id: String,
        item_id: String,
        pinned: bool,
    },
    /// `notifyCommentsRemoved`.
    CommentsRemoved { item_id: String },
    /// `notifyMentionSettled`.
    MentionSettled {
        comment_id: String,
        item_id: String,
        target_type: MentionTarget,
        target_id: Option<String>,
        status: String,
        addressed_by: Option<String>,
    },
    /// `notifyAssignmentAsked`.
    AssignmentAsked { asked: AssignmentAsked },
    /// `notifyVersionMoveAsked`.
    VersionMoveAsked {
        item_id: String,
        version: i64,
        comment_id: String,
        note: String,
    },
    /// `notifyItemAttachmentsAdded` (the ids of the files put on the item, read back once
    /// committed) and `notifyItemAttachmentRemoved` (each removed file, whole, since its row is
    /// gone).
    ItemAttachmentsChanged {
        item_id: String,
        added: Vec<String>,
        removed: Vec<Value>,
    },
    /// `runtimeSignedIn` (`runtimes/signedIn.ts`, EO-795): a sign-in EO ran finished, which lifts
    /// a block on that runtime (rust/CORE.md W3).
    RuntimeSignedIn { runtime: String },
    /// `notifyTransitionApplied` (`db/transitionEvents.ts`): a move, as written — the
    /// `AppliedTransition` its listeners are handed, whole (rust/W7D.md, H1).
    TransitionApplied { transition: Value },
}

/// Which bus an announcement is on: what a subscriber listens to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    StateChanged,
    CommentPosted,
    CommentPinned,
    CommentsRemoved,
    MentionSettled,
    AssignmentAsked,
    VersionMoveAsked,
    ItemAttachmentsChanged,
    RuntimeSignedIn,
    TransitionApplied,
}

impl Announcement {
    pub fn kind(&self) -> Kind {
        match self {
            Self::StateChanged { .. } => Kind::StateChanged,
            Self::CommentPosted { .. } => Kind::CommentPosted,
            Self::CommentPinned { .. } => Kind::CommentPinned,
            Self::CommentsRemoved { .. } => Kind::CommentsRemoved,
            Self::MentionSettled { .. } => Kind::MentionSettled,
            Self::AssignmentAsked { .. } => Kind::AssignmentAsked,
            Self::VersionMoveAsked { .. } => Kind::VersionMoveAsked,
            Self::ItemAttachmentsChanged { .. } => Kind::ItemAttachmentsChanged,
            Self::RuntimeSignedIn { .. } => Kind::RuntimeSignedIn,
            Self::TransitionApplied { .. } => Kind::TransitionApplied,
        }
    }

    /// The `effect` line's `effect`.
    pub fn to_effect(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// An effect as the backend sent it, or why it is not one.
    pub fn from_effect(effect: Value) -> Result<Self, String> {
        serde_json::from_value(effect).map_err(|error| error.to_string())
    }
}

/// The subsystem whose move takes a kind's listeners out of Node. Every listener in §1.9 is the
/// engine's, the device record's, the trial loop's or the consolidator's. The engine's move with
/// `core` (S5); the device record's and the trial loop's are Node's until the flip, so a write
/// the core makes is still relayed to them.
pub fn listeners_owner(kind: Kind) -> &'static str {
    match kind {
        // The engine's own nudge: the core's once it owns the loop (S5), and then observed on the
        // core's side rather than told to Node (`Bus::state_changed`, F1).
        Kind::StateChanged => "core",
        // A sign-in EO completed lifts the supervisor's runtime block, which the core hears on
        // this bus once it owns the loop (S9); Node's own listeners on it (`onRuntimeSignedIn`'s,
        // whatever observes the backend's effects) still hear it until the flip.
        Kind::RuntimeSignedIn
        // The writes Node still has listeners for while the core owns the loop — the device
        // record's queue, the trial loop, the Jira mirror and the recorder (rust/W7D.md, "The
        // flip", step 4: "while a Node listener remains") — are relayed until the flip moves the
        // last of them (F1/F2).
        | Kind::CommentPosted
        | Kind::CommentPinned
        | Kind::CommentsRemoved
        | Kind::MentionSettled
        | Kind::AssignmentAsked
        | Kind::VersionMoveAsked
        | Kind::ItemAttachmentsChanged
        | Kind::TransitionApplied => NODE_LISTENS_UNTIL_THE_FLIP,
    }
}

/// What owns the listeners Node keeps while the core owns the loop: nothing a launch can own.
pub const NODE_LISTENS_UNTIL_THE_FLIP: &str = "the flip";

/// Where an announcement goes when Node still holds its listeners: the link's `effect` line.
pub trait Relay: Send + Sync {
    /// One `ShellEffectSchema` effect, applied by the backend as its own writes' are.
    fn effect(&self, effect: Value);
    /// A comment the core has been told of, posted by itself or by Node, before any subscriber
    /// hears it (S13b). Whatever carries the core's pushes to the backend stamps each with the
    /// newest one ([`newest_comment`]), so the backend can tell what a push it relays announces:
    /// the backend wrote the comments, and may have written more since the core heard them.
    fn comment_heard(&self, _comment_id: &str) {}
    /// The core nudged its own supervisor ([`Bus::state_changed`]): nothing for Node to apply,
    /// since the loop is the core's, but the `stateChanged` effect the TypeScript's handlers and
    /// listeners made is still something a recording observes (rust/W7D.md, F1). The core host
    /// tells the harness (`effect`, apps/shell/LINK.md); a shell with no harness has nobody to tell.
    fn state_changed(&self, _promptly: bool) {}
}

/// The newer of two comment ids, as `heard` holds them: UUIDv7s, which sort by when they were
/// minted (`@eo/core`'s `uuidv7`, the core's `ids`).
pub fn newest_comment(held: &mut Option<String>, comment_id: &str) {
    if held.as_deref().is_none_or(|newest| newest < comment_id) {
        *held = Some(comment_id.to_owned());
    }
}

/// What a subscriber is handed. An error is said and the next subscriber is told regardless, as
/// a listener that throws is logged and skipped in the TypeScript: telling a listener about a
/// write must never take down the thing that wrote it.
pub type Listener = Box<dyn Fn(&Announcement) -> Result<(), String>>;

struct Entry {
    kind: Kind,
    live: Cell<bool>,
    /// Told before Node's listeners are (see [`Bus::subscribe_ahead`]).
    ahead: bool,
    listener: Listener,
}

/// A subscription, until [`Subscription::cancel`]. Dropping it does not cancel it: most
/// listeners live as long as the core, as most of the TypeScript's disposers are never called.
pub struct Subscription(Rc<Entry>);

impl Subscription {
    /// The listener is told nothing more, including by an announcement being delivered now
    /// that has not reached it yet (a `Set` deleted from mid-iteration).
    pub fn cancel(&self) {
        self.0.live.set(false);
    }
}

/// The core's write announcements. Single-threaded: it lives on the actor.
pub struct Bus {
    owns: RustOwns,
    relay: Arc<dyn Relay>,
    held: Cell<u32>,
    delivering: Cell<u32>,
    entries: RefCell<Vec<Rc<Entry>>>,
}

impl Bus {
    pub fn new(owns: RustOwns, relay: Arc<dyn Relay>) -> Self {
        Self {
            owns,
            relay,
            held: Cell::new(0),
            delivering: Cell::new(0),
            entries: RefCell::new(Vec::new()),
        }
    }

    /// `on…(db, listener)`: called with every announcement of `kind`, in the order subscribed.
    pub fn subscribe(
        &self,
        kind: Kind,
        listener: impl Fn(&Announcement) -> Result<(), String> + 'static,
    ) -> Subscription {
        self.add(kind, false, Box::new(listener))
    }

    /// As [`Bus::subscribe`], for a listener the core took over from Node that Node registered
    /// before anything observing the backend's writes did (the trial loop, S10b): told of the
    /// core's own writes before they are forwarded to Node, so what it writes in answer reaches
    /// Node first, as the TypeScript's listener's did. Node's writes it hears after Node's own
    /// listeners, as every subscriber does.
    pub fn subscribe_ahead(
        &self,
        kind: Kind,
        listener: impl Fn(&Announcement) -> Result<(), String> + 'static,
    ) -> Subscription {
        self.add(kind, true, Box::new(listener))
    }

    fn add(&self, kind: Kind, ahead: bool, listener: Listener) -> Subscription {
        self.compact();
        let entry = Rc::new(Entry {
            kind,
            live: Cell::new(true),
            ahead,
            listener,
        });
        self.entries.borrow_mut().push(Rc::clone(&entry));
        Subscription(entry)
    }

    /// `notify…(db, …)` after a write Rust made has committed: dropped while held; otherwise
    /// forwarded to Node while Node holds this kind's listeners, then told to every Rust
    /// subscriber.
    pub fn announce(&self, announcement: &Announcement) {
        if self.held() {
            return;
        }
        if let Announcement::StateChanged { promptly } = announcement {
            self.state_changed(*promptly);
            return;
        }
        self.note_comment(announcement);
        if self.node_listens(announcement.kind()) {
            self.deliver_to(announcement, Some(true));
            self.relay.effect(announcement.to_effect());
            self.deliver_to(announcement, Some(false));
            return;
        }
        self.deliver(announcement);
    }

    /// What Node announced about a write it made (the backend's `effect` line): told to the
    /// Rust subscribers only. Node has already told its own.
    pub fn heard(&self, announcement: &Announcement) {
        self.note_comment(announcement);
        self.deliver(announcement);
    }

    /// A posted comment, told to the relay before anyone hears it ([`Relay::comment_heard`]):
    /// only while the core owns the loop, the one arrangement in which the backend tells the core
    /// of every comment it writes, so that the newest one heard is the newest one written.
    fn note_comment(&self, announcement: &Announcement) {
        if !self.owns.has("core") {
            return;
        }
        if let Announcement::CommentPosted { comment_id, .. } = announcement {
            self.relay.comment_heard(comment_id);
        }
    }

    /// `engine.notifyStateChange({ promptly })` made by the core from outside its loop — a
    /// channel's handler, a subsystem (the job scheduler, the runtime manager), the trial loop —
    /// and the one way such a nudge is made (rust/W7D.md, F1), so no channel can make it and
    /// leave it unobserved. The loop's own nudges (a run settling, a hold lifting) are the
    /// supervisor's and never reach here, as they never reached the handle the TypeScript's
    /// recorder wrapped.
    ///
    /// While Node's engine is the loop, it is told the nudge as the `effect` line, as every
    /// announcement Node listens for is. Once the core owns the loop, the core's supervisor hears
    /// it, and Node is told nothing: the nudge is observed on the core's side
    /// ([`Relay::state_changed`]), the same way whichever channel or subsystem made it, and the
    /// same way with no Node backend at all. Not held by [`Bus::hold`] when made directly: a
    /// handler's nudge was never muted by `withEventsHeld` ([`Bus::announce`] still drops one
    /// announced inside a hold, as it drops every announcement).
    pub fn state_changed(&self, promptly: bool) {
        let announcement = Announcement::StateChanged { promptly };
        if self.node_listens(Kind::StateChanged) {
            self.deliver_to(&announcement, Some(true));
            self.relay.effect(announcement.to_effect());
            self.deliver_to(&announcement, Some(false));
            return;
        }
        self.relay.state_changed(promptly);
        self.deliver(&announcement);
    }

    /// Whether Node, not Rust, holds the listeners for `kind` this launch.
    pub fn node_listens(&self, kind: Kind) -> bool {
        !self.owns.has(listeners_owner(kind))
    }

    /// `withEventsHeld(db, work)`: every announcement made while `work` runs is dropped, Node's
    /// forwarding included, for work inside a transaction that is always rolled back. A hold
    /// inside a hold ends with the outer one. Synchronous only, as there: the hold ends when
    /// `work` returns (or unwinds).
    pub fn hold<T>(&self, work: impl FnOnce() -> T) -> T {
        struct Release<'a>(&'a Cell<u32>);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get().saturating_sub(1));
            }
        }
        self.held.set(self.held.get().saturating_add(1));
        let _release = Release(&self.held);
        work()
    }

    /// `eventsHeld(db)`.
    pub fn held(&self) -> bool {
        self.held.get() > 0
    }

    /// Every live subscriber of the announcement's kind, by index over the live list, so one
    /// added while this runs is told too and one cancelled before its turn is not, as iterating
    /// a JavaScript `Set` behaves.
    fn deliver(&self, announcement: &Announcement) {
        self.deliver_to(announcement, None);
    }

    /// [`Bus::deliver`] to the subscribers told ahead of Node (`Some(true)`), the others
    /// (`Some(false)`), or all of them in order (`None`).
    fn deliver_to(&self, announcement: &Announcement, ahead: Option<bool>) {
        let kind = announcement.kind();
        self.delivering.set(self.delivering.get().saturating_add(1));
        let mut index = 0;
        loop {
            let entry = match self.entries.borrow().get(index) {
                Some(entry) => Rc::clone(entry),
                None => break,
            };
            index += 1;
            if entry.kind != kind
                || !entry.live.get()
                || ahead.is_some_and(|ahead| ahead != entry.ahead)
            {
                continue;
            }
            if let Err(error) = (entry.listener)(announcement) {
                eprintln!("[eo-core] a {kind:?} listener failed: {error}");
            }
        }
        self.delivering.set(self.delivering.get().saturating_sub(1));
        self.compact();
    }

    /// Forgets cancelled subscribers, except while a delivery is walking the list.
    fn compact(&self) {
        if self.delivering.get() == 0 {
            self.entries.borrow_mut().retain(|entry| entry.live.get());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorded(Mutex<Vec<Value>>);

    impl Relay for Recorded {
        fn effect(&self, effect: Value) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(effect);
        }
        fn state_changed(&self, promptly: bool) {
            self.effect(json!({ "observed": { "kind": "stateChanged", "promptly": promptly } }));
        }
    }

    impl Recorded {
        fn taken(&self) -> Vec<Value> {
            std::mem::take(
                &mut *self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            )
        }
    }

    fn posted(id: &str) -> Announcement {
        Announcement::CommentPosted {
            comment_id: id.into(),
            stays_here: false,
            ends_run: true,
        }
    }

    fn bus(owns: RustOwns) -> (Rc<Bus>, Arc<Recorded>) {
        let relay = Arc::new(Recorded::default());
        (
            Rc::new(Bus::new(owns, Arc::clone(&relay) as Arc<dyn Relay>)),
            relay,
        )
    }

    fn heard_by(bus: &Bus, kind: Kind) -> Rc<RefCell<Vec<Announcement>>> {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let into = Rc::clone(&heard);
        let _ = bus.subscribe(kind, move |announcement| {
            into.borrow_mut().push(announcement.clone());
            Ok(())
        });
        heard
    }

    /// The newest comment heard, as a relay keeps it ([`newest_comment`]).
    #[derive(Default)]
    struct Heard(Mutex<Option<String>>);

    impl Relay for Heard {
        fn effect(&self, _: Value) {}
        fn comment_heard(&self, comment_id: &str) {
            newest_comment(
                &mut self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
                comment_id,
            );
        }
    }

    #[test]
    fn a_relay_hears_the_newest_comment_only_while_the_core_owns_the_loop() {
        for (owns, expected) in [
            (RustOwns::of(["core"]), Some("c3".to_owned())),
            (RustOwns::of(["jobs"]), None),
        ] {
            let relay = Arc::new(Heard::default());
            let bus = Bus::new(owns, Arc::clone(&relay) as Arc<dyn Relay>);
            bus.announce(&posted("c3"));
            bus.heard(&posted("c1"));
            bus.heard(&Announcement::StateChanged { promptly: false });
            assert_eq!(*relay.0.lock().expect("heard"), expected);
        }
    }

    #[test]
    fn every_announcement_is_spelled_as_shell_effects_spells_it() {
        let cases = [
            (
                Announcement::StateChanged { promptly: true },
                json!({ "kind": "stateChanged", "promptly": true }),
            ),
            (
                posted("c1"),
                json!({ "kind": "commentPosted", "commentId": "c1", "staysHere": false, "endsRun": true }),
            ),
            (
                Announcement::CommentPinned {
                    comment_id: "c".into(),
                    item_id: "i".into(),
                    pinned: false,
                },
                json!({ "kind": "commentPinned", "commentId": "c", "itemId": "i", "pinned": false }),
            ),
            (
                Announcement::CommentsRemoved {
                    item_id: "i".into(),
                },
                json!({ "kind": "commentsRemoved", "itemId": "i" }),
            ),
            (
                Announcement::MentionSettled {
                    comment_id: "c".into(),
                    item_id: "i".into(),
                    target_type: MentionTarget::Human,
                    target_id: None,
                    status: "answered".into(),
                    addressed_by: Some("r".into()),
                },
                json!({ "kind": "mentionSettled", "commentId": "c", "itemId": "i", "targetType": "human", "targetId": null, "status": "answered", "addressedBy": "r" }),
            ),
            (
                Announcement::AssignmentAsked {
                    asked: AssignmentAsked::Takeover {
                        item_id: "i".into(),
                        from_person_id: "p".into(),
                        comment_id: "c".into(),
                    },
                },
                json!({ "kind": "assignmentAsked", "asked": { "how": "takeover", "itemId": "i", "fromPersonId": "p", "commentId": "c" } }),
            ),
            (
                Announcement::AssignmentAsked {
                    asked: AssignmentAsked::Assign {
                        item_id: "i".into(),
                        person_id: "p".into(),
                        comment_id: "c".into(),
                    },
                },
                json!({ "kind": "assignmentAsked", "asked": { "how": "assign", "itemId": "i", "personId": "p", "commentId": "c" } }),
            ),
            (
                Announcement::AssignmentAsked {
                    asked: AssignmentAsked::Claim {
                        item_id: "i".into(),
                        comment_id: "c".into(),
                    },
                },
                json!({ "kind": "assignmentAsked", "asked": { "how": "claim", "itemId": "i", "commentId": "c" } }),
            ),
            (
                Announcement::VersionMoveAsked {
                    item_id: "i".into(),
                    version: 3,
                    comment_id: "c".into(),
                    note: "n".into(),
                },
                json!({ "kind": "versionMoveAsked", "itemId": "i", "version": 3, "commentId": "c", "note": "n" }),
            ),
            (
                Announcement::ItemAttachmentsChanged {
                    item_id: "i".into(),
                    added: vec!["a".into()],
                    removed: vec![json!({ "id": "r", "itemId": "i" })],
                },
                json!({ "kind": "itemAttachmentsChanged", "itemId": "i", "added": ["a"], "removed": [{ "id": "r", "itemId": "i" }] }),
            ),
            (
                Announcement::RuntimeSignedIn {
                    runtime: "codex".into(),
                },
                json!({ "kind": "runtimeSignedIn", "runtime": "codex" }),
            ),
            (
                Announcement::TransitionApplied {
                    transition: json!({ "id": "t", "itemId": "i", "fromStepId": null, "toStepId": "s", "actor": "human", "runId": null, "reason": null, "ts": 1, "toPipelineId": null }),
                },
                json!({ "kind": "transitionApplied", "transition": { "id": "t", "itemId": "i", "fromStepId": null, "toStepId": "s", "actor": "human", "runId": null, "reason": null, "ts": 1, "toPipelineId": null } }),
            ),
        ];
        for (announcement, effect) in cases {
            assert_eq!(announcement.to_effect(), effect);
            // Key order too: the line is compared byte for byte by the recorder.
            assert_eq!(announcement.to_effect().to_string(), effect.to_string());
            assert_eq!(Announcement::from_effect(effect).ok(), Some(announcement));
        }
        assert!(Announcement::from_effect(json!({ "kind": "no such thing" })).is_err());
        assert!(Announcement::from_effect(json!({ "kind": "stateChanged" })).is_err());
    }

    #[test]
    fn what_rust_announces_reaches_node_while_node_holds_the_listeners() {
        let (bus, relay) = bus(RustOwns::of(["jobs"]));
        let heard = heard_by(&bus, Kind::CommentPosted);
        bus.announce(&posted("c1"));
        assert_eq!(
            relay.taken(),
            [
                json!({ "kind": "commentPosted", "commentId": "c1", "staysHere": false, "endsRun": true })
            ]
        );
        assert_eq!(*heard.borrow(), [posted("c1")]);
        assert!(bus.node_listens(Kind::CommentPosted));
    }

    #[test]
    fn a_listener_told_ahead_writes_before_node_hears_the_write_it_answers() {
        let (bus, relay) = bus(RustOwns::of(["core"]));
        let answered = Rc::clone(&bus);
        let _ = bus.subscribe_ahead(Kind::TransitionApplied, move |_| {
            answered.announce(&posted("wake"));
            answered.state_changed(false);
            Ok(())
        });
        let after = heard_by(&bus, Kind::TransitionApplied);
        let transition = Announcement::TransitionApplied {
            transition: json!({ "id": "t" }),
        };
        bus.announce(&transition);
        let kinds: Vec<Value> = relay
            .taken()
            .iter()
            .map(|effect| effect.get("observed").unwrap_or(effect)["kind"].clone())
            .collect();
        assert_eq!(
            kinds,
            [
                json!("commentPosted"),
                json!("stateChanged"),
                json!("transitionApplied")
            ]
        );
        assert_eq!(*after.borrow(), std::slice::from_ref(&transition));
        // Node's own write: Node's listeners heard it first; the core's are told in order.
        bus.heard(&transition);
        assert_eq!(after.borrow().len(), 2);
        assert_eq!(relay.taken().len(), 2);
    }

    #[test]
    fn once_the_core_is_rusts_a_nudge_is_observed_and_not_forwarded() {
        let (bus, relay) = bus(RustOwns::of(["core"]));
        let heard = heard_by(&bus, Kind::StateChanged);
        bus.announce(&Announcement::StateChanged { promptly: false });
        bus.state_changed(true);
        assert_eq!(
            relay.taken(),
            [
                json!({ "observed": { "kind": "stateChanged", "promptly": false } }),
                json!({ "observed": { "kind": "stateChanged", "promptly": true } })
            ]
        );
        assert_eq!(heard.borrow().len(), 2);
        // Node's own nudge reaches the supervisor and is not observed again: Node observed it.
        bus.heard(&Announcement::StateChanged { promptly: false });
        assert!(relay.taken().is_empty());
        assert_eq!(heard.borrow().len(), 3);
    }

    #[test]
    fn while_node_is_the_loop_a_nudge_is_told_to_node() {
        let (bus, relay) = bus(RustOwns::of(["jobs"]));
        bus.state_changed(false);
        assert_eq!(
            relay.taken(),
            [json!({ "kind": "stateChanged", "promptly": false })]
        );
    }

    #[test]
    fn a_nudge_made_directly_is_not_held_and_one_announced_inside_a_hold_is() {
        let (bus, relay) = bus(RustOwns::of(["core"]));
        let heard = heard_by(&bus, Kind::StateChanged);
        bus.hold(|| {
            bus.announce(&Announcement::StateChanged { promptly: false });
            bus.state_changed(false);
        });
        assert_eq!(relay.taken().len(), 1);
        assert_eq!(heard.borrow().len(), 1);
    }

    #[test]
    fn what_node_announced_reaches_rust_subscribers_and_is_not_echoed() {
        let (bus, relay) = bus(RustOwns::none());
        let heard = heard_by(&bus, Kind::CommentPosted);
        bus.heard(&posted("from-node"));
        assert!(relay.taken().is_empty());
        assert_eq!(*heard.borrow(), [posted("from-node")]);
    }

    #[test]
    fn a_subscriber_hears_only_its_kind_in_the_order_subscribed() {
        let (bus, _) = bus(RustOwns::none());
        let order = Rc::new(RefCell::new(Vec::new()));
        for name in ["first", "second"] {
            let order = Rc::clone(&order);
            let _ = bus.subscribe(Kind::CommentsRemoved, move |_| {
                order.borrow_mut().push(name);
                Ok(())
            });
        }
        let pinned = heard_by(&bus, Kind::CommentPinned);
        bus.announce(&Announcement::CommentsRemoved {
            item_id: "i".into(),
        });
        assert_eq!(*order.borrow(), ["first", "second"]);
        assert!(pinned.borrow().is_empty());
    }

    #[test]
    fn a_hold_drops_every_announcement_until_the_outer_one_ends() {
        let (bus, relay) = bus(RustOwns::none());
        let heard = heard_by(&bus, Kind::CommentPosted);
        assert!(!bus.held());
        let answer = bus.hold(|| {
            bus.announce(&posted("a"));
            bus.hold(|| bus.announce(&posted("b")));
            assert!(bus.held(), "the inner hold ended, the outer one has not");
            bus.announce(&posted("c"));
            7
        });
        assert_eq!(answer, 7);
        assert!(!bus.held());
        assert!(heard.borrow().is_empty());
        assert!(relay.taken().is_empty(), "nothing held reaches Node either");
        bus.announce(&posted("d"));
        assert_eq!(*heard.borrow(), [posted("d")]);
        assert_eq!(relay.taken().len(), 1);
    }

    #[test]
    fn a_hold_ends_when_its_work_unwinds() {
        let (bus, _) = bus(RustOwns::none());
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            bus.hold(|| -> u8 { std::panic::resume_unwind(Box::new("thrown")) })
        }));
        assert!(unwound.is_err());
        assert!(!bus.held());
    }

    #[test]
    fn a_failing_subscriber_does_not_stop_the_next() {
        let (bus, _) = bus(RustOwns::none());
        let _ = bus.subscribe(Kind::StateChanged, |_| Err("broken".into()));
        let heard = heard_by(&bus, Kind::StateChanged);
        bus.announce(&Announcement::StateChanged { promptly: true });
        assert_eq!(heard.borrow().len(), 1);
    }

    #[test]
    fn subscribing_and_cancelling_mid_delivery_behaves_as_a_set_does() {
        let (bus, _) = bus(RustOwns::none());
        let told = Rc::new(RefCell::new(Vec::new()));
        let later: Rc<RefCell<Option<Subscription>>> = Rc::new(RefCell::new(None));
        {
            let (bus_, told, later) = (Rc::clone(&bus), Rc::clone(&told), Rc::clone(&later));
            let _ = bus.subscribe(Kind::StateChanged, move |_| {
                told.borrow_mut().push("canceller");
                if let Some(next) = later.borrow_mut().take() {
                    next.cancel();
                }
                let told = Rc::clone(&told);
                let _ = bus_.subscribe(Kind::StateChanged, move |_| {
                    told.borrow_mut().push("added");
                    Ok(())
                });
                Ok(())
            });
        }
        {
            let told = Rc::clone(&told);
            *later.borrow_mut() = Some(bus.subscribe(Kind::StateChanged, move |_| {
                told.borrow_mut().push("cancelled");
                Ok(())
            }));
        }
        bus.announce(&Announcement::StateChanged { promptly: false });
        assert_eq!(*told.borrow(), ["canceller", "added"]);
        assert_eq!(
            bus.entries.borrow().len(),
            2,
            "the cancelled one is forgotten"
        );
    }
}
