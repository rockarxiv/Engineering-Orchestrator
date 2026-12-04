//! `outbound`: W2's housekeeping loops, in the core (rust/CORE.md §2, W2; §1.11's "archive sweep,
//! message sweep"). While Rust owns `outbound` the backend starts neither sweep
//! (`startMain`'s `rust.has("outbound")`); `EO_RUST_OFF=outbound` returns them.
//!
//! - **The archive sweep** (`archive/sweep.ts`, KAN-33): at launch and daily, every finished item
//!   past the project's limit (`project.archiveAfterDays`, 14 unless set, `null` for never) is
//!   archived with the engine's note saying so, chosen by `archivableItems` (the gated
//!   `archive-rs`, CORE.md rule 6). The whole read and every write is one `BEGIN IMMEDIATE`
//!   transaction, because the backend writes the same rows (`items:restore`, `items:archive`);
//!   each note's `commentPosted` crosses after it commits, then `items:changed` when anything
//!   was archived (`announceSweep`, EO-384).
//! - **The message sweep** (`messages/messages.ts`, EO-725): at launch and daily, a handled
//!   message is deleted 7 days after it was handled, and nobody keeps more than 100 handled
//!   ones; `messages:changed` when any went.
//! - **The outbox drain** (`outbox/`): [`drain`], every twenty seconds, over the senders the
//!   installed packs contribute (`startOutboxDrain`'s `senders`).
//! - **The packs' own loops** (rust/W8.md P4, [`crate::pack::Pack::outbound`]): each ticked at its
//!   start and every interval after, and at once when Node asks (`core.<name>.kick`, where an
//!   attach would have kicked the backend's schedule). The developer pack's Jira pull is one, and
//!   its Jira sender the drain's one channel; the core names neither (invariant 13).
//!
//! While Rust owns `outbound` the backend starts none of these; `EO_RUST_OFF=outbound` returns
//! them all.
//!
//! Each loop starts when the backend's own would have, because the backend says when: the sweeps
//! where `startMain` would have started them (`core.outbound.sweep`), the drain and the packs'
//! loops where `startMain` starts what reads the keychain, once the window has loaded
//! (`core.outbound.start`). The sweeps' launch pass therefore runs at the same line of the
//! backend's start, and writes what the backend's would have; but its announcements cross the
//! link afterwards. The backend's ran inside `startMain`'s synchronous start, before its effect
//! observers were attached and before a window or the link's push relay could hear a push, so
//! nothing outside the backend saw them; these reach the backend a moment after its start returns,
//! and its listeners — and anything the shell relays pushes to — hear them then. No call over a
//! process boundary can be inside another process's synchronous section, so that difference
//! stays. No window is open at that moment, and nothing a person sees differs, so it does not
//! hold `outbound` back (`owns.rs`).

pub mod drain;
pub mod storage;
#[cfg(test)]
mod tests;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::core::actor::{Core, Install, LocalAnswer, Subsystem};
use crate::core::bus::Announcement;
use crate::core::jobs::interval::{Doing, IntervalLoop};
use crate::link::Keychain;
use crate::ported::js;
use crate::ported::store::Store;
use crate::ported::write::Writer;

/// The subsystem's name: `core.outbound.*`, and what `rustOwns` names.
pub const NAME: &str = "outbound";

/// `DAILY_MS`: both sweeps' interval.
pub const DAILY: Duration = Duration::from_secs(24 * 60 * 60);

const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

/// `HANDLED_MESSAGE_RETENTION_MS`: a handled message is kept a week.
const HANDLED_MESSAGE_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// `HANDLED_MESSAGES_KEPT_PER_PERSON`.
const HANDLED_MESSAGES_KEPT_PER_PERSON: i64 = 100;

/// `ARCHIVE_AFTER_DAYS_KEY`, and its default.
const ARCHIVE_AFTER_DAYS_KEY: &str = "project.archiveAfterDays";
const DEFAULT_ARCHIVE_AFTER_DAYS: i64 = 14;

/// `startOutboxDrain`'s default interval.
pub const DRAIN_EVERY: Duration = Duration::from_secs(20);

/// What the subsystem is made with. `Send`, so the shell can hand it to the core's thread.
pub struct Config {
    pub store: Arc<Store>,
    pub writer: Arc<Writer>,
    /// Both sweeps' interval: a day, unless a test says otherwise.
    pub interval: Duration,
    /// The data directory the packs' loops read their files and credentials under.
    pub user_data: PathBuf,
    /// The keychain those credentials are decrypted with (the one `hello` hands the backend).
    pub keychain: Keychain,
}

/// The subsystem, on the actor.
pub struct Outbound {
    deps: Config,
    core: Weak<Core>,
    /// Itself, for the methods Node calls, which start loops that hold it.
    me: Weak<Outbound>,
    /// The drain and the packs' loops (`start_sending`).
    loops: RefCell<Vec<Rc<IntervalLoop>>>,
    /// The archive and message sweeps (`start_sweeps`).
    sweeps: RefCell<Vec<Rc<IntervalLoop>>>,
    swept: Cell<bool>,
    started: Cell<bool>,
    /// The packs' own loops by name, which `core.<name>.kick` ticks now.
    pack_loops: RefCell<Vec<(&'static str, Rc<IntervalLoop>)>>,
}

/// The same subsystem under a pack loop's name, for `core.<name>.kick`.
struct Kick {
    name: &'static str,
    outbound: Weak<Outbound>,
}

thread_local! {
    /// The `outbound` installed last on this thread, which each pack loop's name, installed after
    /// it, answers for.
    static INSTALLED: RefCell<Weak<Outbound>> = const { RefCell::new(Weak::new()) };
}

/// `outbound`, then each installed pack's loop names ([`crate::pack::Pack::outbound_loops`]), as
/// [`crate::core::Config::subsystems`] takes them, in that order.
pub fn install(config: Config) -> Vec<(String, Install)> {
    let mut installs: Vec<(String, Install)> = vec![(
        NAME.to_owned(),
        Box::new(move |core: &Rc<Core>| {
            let outbound = Rc::new_cyclic(|me| Outbound {
                deps: config,
                core: Rc::downgrade(core),
                me: me.clone(),
                loops: RefCell::new(Vec::new()),
                sweeps: RefCell::new(Vec::new()),
                swept: Cell::new(false),
                started: Cell::new(false),
                pack_loops: RefCell::new(Vec::new()),
            });
            INSTALLED.with(|installed| *installed.borrow_mut() = Rc::downgrade(&outbound));
            outbound as Rc<dyn Subsystem>
        }),
    )];
    for pack in crate::pack::installed() {
        for &name in pack.outbound_loops() {
            installs.push((
                name.to_owned(),
                Box::new(move |_: &Rc<Core>| {
                    let outbound = INSTALLED.with(|installed| installed.borrow().clone());
                    Rc::new(Kick { name, outbound }) as Rc<dyn Subsystem>
                }),
            ));
        }
    }
    installs
}

/// The ported writes' kick ([`crate::ported::write::Writer::on_kick`]) where the core runs the
/// packs' loops: `core.<name>.kick`, asked and not waited for, as `requestJiraPullDrain` asks
/// (rust/W8.md C3).
pub fn kicker(core: crate::core::actor::CoreHandle) -> crate::ported::write::Kicker {
    Arc::new(move |name: &str| {
        drop(core.call(&format!("core.{name}.kick"), json!({})));
    })
}

/// `parseInt(process.env.EO_OUTBOX_INTERVAL_MS, 10)`, when it is a positive number.
pub fn drain_interval(env: Option<&str>) -> Duration {
    let text = env.unwrap_or_default().trim_start();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let leading: String = digits.chars().take_while(char::is_ascii_digit).collect();
    match leading.parse::<u64>() {
        Ok(ms) if sign > 0 && ms > 0 => Duration::from_millis(ms),
        _ => DRAIN_EVERY,
    }
}

/// What one sweep did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Swept {
    pub archived: usize,
    pub disabled: bool,
}

impl Outbound {
    /// `startArchiveSweep` and `startMessageSweep`: each now, and every interval after. Once.
    pub fn start_sweeps(self: &Rc<Self>) {
        if self.swept.replace(true) {
            return;
        }
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let held = Rc::downgrade(&core);
        let doing: Doing = Rc::new(move || held.upgrade().map(|core| core.busy()));
        let archive = Rc::downgrade(self);
        let messages = Rc::downgrade(self);
        let loops = vec![
            IntervalLoop::start(
                Rc::new(move || {
                    let outbound = archive.upgrade();
                    Box::pin(async move {
                        if let Some(outbound) = outbound {
                            match outbound.sweep_archive() {
                                Ok(swept) if swept.archived > 0 => {
                                    eprintln!(
                                        "[eo] archived {} finished ticket(s)",
                                        swept.archived
                                    );
                                    outbound.deps.writer.push("items:changed", json!({}));
                                }
                                Ok(_) => {}
                                Err(error) => eprintln!("[eo] archive sweep failed: {error}"),
                            }
                        }
                    })
                }),
                self.deps.interval,
                Arc::clone(&core.timers),
                Rc::clone(&doing),
            ),
            IntervalLoop::start(
                Rc::new(move || {
                    let outbound = messages.upgrade();
                    Box::pin(async move {
                        if let Some(outbound) = outbound {
                            match outbound.sweep_handled_messages() {
                                Ok(0) => {}
                                Ok(_) => outbound.deps.writer.push("messages:changed", json!({})),
                                Err(error) => eprintln!("[eo] message sweep failed: {error}"),
                            }
                        }
                    })
                }),
                self.deps.interval,
                Arc::clone(&core.timers),
                doing,
            ),
        ];
        self.sweeps.borrow_mut().extend(loops);
    }

    /// `startOutboxDrain`: the drain every interval from now, with no drain at the start, over
    /// the senders the installed packs contribute; and each pack's own loops, each now and every
    /// interval after. Once.
    pub fn start_sending(self: &Rc<Self>) {
        if self.started.replace(true) {
            return;
        }
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let owed = Rc::downgrade(self);
        let owe: Rc<dyn Fn(drain::Owed)> = Rc::new(move |owed_now| {
            if let Some(outbound) = owed.upgrade() {
                outbound.owe(owed_now);
            }
        });
        let mut senders = Vec::new();
        let mut pack_loops = Vec::new();
        for pack in crate::pack::installed() {
            let context = crate::pack::OutboundContext {
                store: Arc::clone(&self.deps.store),
                writer: Arc::clone(&self.deps.writer),
                user_data: self.deps.user_data.clone(),
                keychain: self.deps.keychain.clone(),
                owe: Rc::clone(&owe),
            };
            match pack.outbound(context) {
                Ok(contributed) => {
                    senders.extend(contributed.senders);
                    pack_loops.extend(contributed.loops);
                }
                Err(error) => eprintln!("[eo] {error}"),
            }
        }
        let held = Rc::downgrade(&core);
        let doing: Doing = Rc::new(move || held.upgrade().map(|core| core.busy()));
        let drained = Rc::downgrade(self);
        let senders = Rc::new(senders);
        let drain = IntervalLoop::every(
            Rc::new(move || {
                let outbound = drained.upgrade();
                let senders = Rc::clone(&senders);
                Box::pin(async move {
                    if let Some(outbound) = outbound {
                        outbound.drain(&senders).await;
                    }
                })
            }),
            drain_interval(std::env::var("EO_OUTBOX_INTERVAL_MS").ok().as_deref()),
            Arc::clone(&core.timers),
            Rc::clone(&doing),
        );
        self.loops.borrow_mut().push(drain);
        for contributed in pack_loops {
            let running = IntervalLoop::start(
                contributed.tick,
                contributed.every,
                Arc::clone(&core.timers),
                Rc::clone(&doing),
            );
            self.pack_loops
                .borrow_mut()
                .push((contributed.name, Rc::clone(&running)));
            self.loops.borrow_mut().push(running);
        }
    }

    /// The drain and the packs' loops stopped, as `stopBackgroundServices` stops the loops that
    /// waited for the keychain (rust/W8.md D1). A tick in flight finishes.
    pub fn stop_sending(&self) {
        for looped in self.loops.borrow_mut().drain(..) {
            looped.stop();
        }
        self.pack_loops.borrow_mut().clear();
    }

    /// The archive and message sweeps stopped (`stopArchiveSweep`, `stopMessageSweep`).
    pub fn stop_sweeps(&self) {
        for looped in self.sweeps.borrow_mut().drain(..) {
            looped.stop();
        }
    }

    /// A pack loop's kick (the developer pack's `requestJiraPullDrain`): it ticks now, unless a
    /// tick is in flight or it has not started.
    pub fn kick(&self, name: &str) {
        let found = self
            .pack_loops
            .borrow()
            .iter()
            .find(|(held, _)| *held == name)
            .map(|(_, running)| Rc::clone(running));
        if let Some(running) = found {
            running.kick();
        }
    }

    /// What a write of the drain or a pack's loop owes, told once it has committed.
    fn owe(&self, owed: drain::Owed) {
        if let Some(core) = self.core.upgrade() {
            for effect in owed.effects {
                match Announcement::from_effect(effect) {
                    Ok(announcement) => core.bus.announce(&announcement),
                    Err(error) => eprintln!("[eo] an outbound announcement did not read: {error}"),
                }
            }
        }
        if let Some(item_id) = owed.changed {
            self.deps
                .writer
                .push("items:changed", json!({ "itemId": item_id }));
        }
    }

    /// One drain of every channel, in order; each channel's failure is its own, logged.
    async fn drain(self: Rc<Self>, senders: &[(&'static str, Rc<dyn drain::ChannelSender>)]) {
        for (channel, sender) in senders {
            let now = self.deps.writer.now();
            let owe = |owed: drain::Owed| self.owe(owed);
            if let Err(error) = drain::drain_channel(
                &self.deps.store,
                &self.deps.writer,
                channel,
                Rc::clone(sender),
                now,
                &owe,
            )
            .await
            {
                eprintln!("[eo] {channel} drain failed: {error}");
            }
        }
    }

    /// `sweepArchive(db)`, each note's `commentPosted` told once the sweep has committed.
    pub fn sweep_archive(&self) -> Result<Swept, String> {
        let (swept, posted) = sweep_archive(&self.deps.store, &self.deps.writer)?;
        if let Some(core) = self.core.upgrade() {
            for comment_id in posted {
                core.bus.announce(&Announcement::CommentPosted {
                    comment_id,
                    stays_here: false,
                    ends_run: false,
                });
            }
        }
        Ok(swept)
    }

    /// `sweepHandledMessages(db)`.
    pub fn sweep_handled_messages(&self) -> Result<usize, String> {
        sweep_handled_messages(&self.deps.writer)
    }
}

/// `sweepArchive(db)`: what has been finished long enough, archived with a note each, in one
/// transaction; what it did, and the notes it posted in order.
pub fn sweep_archive(store: &Store, writer: &Writer) -> Result<(Swept, Vec<String>), String> {
    let now = writer.now();
    // `getSetting(db, KEY, { days: 14 }).days`: absent (`None`) is `undefined`.
    let days: Option<Value> = match store.setting(ARCHIVE_AFTER_DAYS_KEY)? {
        None => Some(Value::from(DEFAULT_ARCHIVE_AFTER_DAYS)),
        Some(Value::Null) => {
            return Err("Cannot read properties of null (reading 'days')".to_owned());
        }
        Some(Value::Object(setting)) => setting.get("days").cloned(),
        Some(_) => None,
    };
    // `{ days: null }` is never; anything else is read as JavaScript multiplies it.
    if days == Some(Value::Null) {
        let never = Swept {
            archived: 0,
            disabled: true,
        };
        return Ok((never, Vec::new()));
    }
    let day_count = days.as_ref().map_or(f64::NAN, js::to_number);
    // Nothing is ever long enough for a limit that is not a number (`now - at >= NaN`), and
    // JSON has no NaN to hand `archivableItems`.
    if day_count.is_nan() {
        let nothing = Swept {
            archived: 0,
            disabled: false,
        };
        return Ok((nothing, Vec::new()));
    }
    // `${days}` in the note.
    let written_days = match &days {
        None => "undefined".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(other) => js::number(js::to_number(other)).to_string(),
    };
    let mut posted = Vec::new();
    let archived = writer.write(|transaction| {
        let (items, terminal) =
            crate::ported::items::sweep_items(transaction).map_err(rows_error)?;
        let finished_at = last_entry_into_steps(transaction, &terminal)?;
        let candidates: Vec<Value> = items
            .iter()
            .map(|item| {
                json!({
                    "item": { "id": item.id, "parentId": item.parent_id, "stepId": item.step_id },
                    "terminalSince": finished_at.get(&item.id),
                    "finished": item.finished,
                })
            })
            .collect();
        #[allow(clippy::cast_precision_loss)]
        let doomed = archive_rs::port::archivable_items(json!({
            "candidates": candidates,
            "delayMs": day_count * DAY_MS,
            "now": now as f64,
        }))
        .map_err(rows_error)?;
        for item in &doomed {
            let id = item["id"].as_str().unwrap_or_default();
            let finished = finished_at.get(id).copied().or_else(|| {
                let children: Vec<Option<i64>> = items
                    .iter()
                    .filter(|child| child.parent_id.as_deref() == Some(id))
                    .map(|child| finished_at.get(&child.id).copied())
                    .collect();
                if children.is_empty() || children.iter().any(Option::is_none) {
                    None
                } else {
                    children.into_iter().flatten().max()
                }
            });
            #[allow(clippy::cast_precision_loss)]
            let ago = ((now - finished.unwrap_or(now)) as f64 / DAY_MS).floor();
            let body = format!(
                "Archived: finished {} day{} ago, past the {written_days}-day limit. Nothing was deleted — restore it from the archive to put it back on the project.",
                js::number(ago),
                if (ago - 1.0).abs() < f64::EPSILON { "" } else { "s" },
            );
            let comment = writer.new_id();
            crate::core::store::comments::post_engine_note_in(transaction, &comment, id, &body, now)?;
            transaction.execute(
                "UPDATE items SET archived_at = ?1 WHERE id = ?2",
                rusqlite::params![now, id],
            )?;
            posted.push(comment);
        }
        Ok(doomed.len())
    })?;
    let swept = Swept {
        archived,
        disabled: false,
    };
    Ok((swept, posted))
}

/// `sweepHandledMessages(db)`: how many handled messages went.
pub fn sweep_handled_messages(writer: &Writer) -> Result<usize, String> {
    let now = writer.now();
    writer.write(|transaction| {
        let expired = transaction.execute(
            "DELETE FROM messages WHERE (handled_at IS NOT NULL AND handled_at <= ?1)",
            [now - HANDLED_MESSAGE_RETENTION_MS],
        )?;
        let over_cap = transaction.execute(
            "DELETE FROM messages WHERE id IN ( \
               SELECT id FROM ( \
                 SELECT id AS id, \
                        ROW_NUMBER() OVER (PARTITION BY recipient_id ORDER BY handled_at DESC, id DESC) AS kept \
                 FROM messages \
                 WHERE handled_at IS NOT NULL \
               ) WHERE kept > ?1 \
             )",
            [HANDLED_MESSAGES_KEPT_PER_PERSON],
        )?;
        Ok(expired + over_cap)
    })
}

fn rows_error(error: String) -> rusqlite::Error {
    crate::core::jobs::rows::broken(error)
}

/// `lastEntryIntoStates(db, stepIds)`: when each item last entered one of these steps.
fn last_entry_into_steps(
    connection: &rusqlite::Connection,
    steps: &[String],
) -> rusqlite::Result<HashMap<String, i64>> {
    if steps.is_empty() {
        return Ok(HashMap::new());
    }
    let marks = vec!["?"; steps.len()].join(", ");
    let mut statement = connection.prepare(&format!(
        "SELECT item_id, max(ts) FROM transitions WHERE to_step_id IN ({marks}) GROUP BY item_id"
    ))?;
    let rows = statement.query_map(rusqlite::params_from_iter(steps.iter()), |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    rows.collect()
}

impl Subsystem for Outbound {
    fn call(&self, _core: &Rc<Core>, method: &str, _args: Value) -> Option<LocalAnswer> {
        let this = self.me.upgrade()?;
        match method {
            "sweep" => this.start_sweeps(),
            "start" => this.start_sending(),
            // The quit's (rust/W8.md D1).
            "stopSending" => this.stop_sending(),
            "stopSweeps" => this.stop_sweeps(),
            _ => return None,
        }
        Some(Box::pin(std::future::ready(Ok(Value::Null))))
    }
}

impl Subsystem for Kick {
    fn call(&self, _core: &Rc<Core>, method: &str, _args: Value) -> Option<LocalAnswer> {
        let outbound = self.outbound.upgrade()?;
        match method {
            "kick" => outbound.kick(self.name),
            _ => return None,
        }
        Some(Box::pin(std::future::ready(Ok(Value::Null))))
    }
}
