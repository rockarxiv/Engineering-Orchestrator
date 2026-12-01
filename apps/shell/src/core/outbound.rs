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
//!
//! Not here yet, and so still the backend's while Rust owns `outbound`: **the outbox drain and
//! the Jira pull and sender**. They speak HTTP to Jira, and the shell has no HTTP client among
//! its dependencies (adding one is a person's decision, CLAUDE.md). Until they are here,
//! `outbound` is not on by default anywhere (`owns.rs`).
//!
//! Where it is not yet the backend: the sweeps' first pass runs once the backend is serving
//! (`Ready`), where the backend's ran inside `startMain` before its door opened. What a launch
//! pass archives is the same; but the backend's announcements of it went out before any window
//! or listener of the link existed, and these go out after.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::core::actor::{Core, Install, LocalAnswer, Subsystem};
use crate::core::bus::Announcement;
use crate::core::jobs::interval::{Doing, IntervalLoop};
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

/// What the subsystem is made with. `Send`, so the shell can hand it to the core's thread.
pub struct Config {
    pub store: Arc<Store>,
    pub writer: Arc<Writer>,
    /// Both sweeps' interval: a day, unless a test says otherwise.
    pub interval: Duration,
}

/// The subsystem, on the actor.
pub struct Outbound {
    deps: Config,
    core: Weak<Core>,
    loops: RefCell<Vec<Rc<IntervalLoop>>>,
}

thread_local! {
    /// Installed and not yet started: the loops start once the backend has migrated the database
    /// ([`start_installed`]), as `jobs`' do.
    static INSTALLED: RefCell<Vec<Rc<Outbound>>> = const { RefCell::new(Vec::new()) };
}

/// `outbound`, as [`crate::core::Config::subsystems`] takes it.
pub fn install(config: Config) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |core: &Rc<Core>| {
            let outbound = Rc::new(Outbound {
                deps: config,
                core: Rc::downgrade(core),
                loops: RefCell::new(Vec::new()),
            });
            INSTALLED.with(|installed| installed.borrow_mut().push(Rc::clone(&outbound)));
            outbound as Rc<dyn Subsystem>
        }),
    )
}

/// Starts the sweeps of every `outbound` installed on this thread: run it on the core.
pub fn start_installed() {
    for outbound in INSTALLED.with(|installed| std::mem::take(&mut *installed.borrow_mut())) {
        outbound.start();
    }
}

/// What one sweep did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Swept {
    pub archived: usize,
    pub disabled: bool,
}

impl Outbound {
    /// `startArchiveSweep` and `startMessageSweep`: each now, and every interval after.
    pub fn start(self: &Rc<Self>) {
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
        *self.loops.borrow_mut() = loops;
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
            crate::core::jobs::rows::post_engine_note(transaction, &comment, id, &body, now)?;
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
    fn call(&self, _core: &Rc<Core>, _method: &str, _args: Value) -> Option<LocalAnswer> {
        None
    }
}
