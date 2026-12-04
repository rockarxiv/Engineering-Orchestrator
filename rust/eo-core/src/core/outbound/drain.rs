//! The outbox drain (`outbox/drain.ts`, `drainLoop.ts`), in the core: the policy, with the sending
//! left to whatever is being sent to (a pack's [`ChannelSender`], rust/W8.md P4).
//!
//! Every twenty seconds (`EO_OUTBOX_INTERVAL_MS`, as the backend reads it), one drain at a time
//! and no tick at launch: each due push of a channel, oldest first, is sent; an item whose push
//! failed holds its later ones back until the next drain. A push that lands is deleted; one
//! retrying cannot help is dropped, with a note on the item where silence would hide it
//! (invariant 8); one that failed is retried after 30 s, 1, 2, 4, 8 and 16 minutes, and after six
//! attempts given up on with a note — except a file's upload or deletion, which keeps retrying,
//! since dropping it would leave the two systems disagreeing for good.
//!
//! The rule for every mixed step (rust/CORE.md §2): the backend writes the same rows (it queues
//! pushes inside its own writes), so each write here — a push's deletion with its note, a retry's
//! count — is one `BEGIN IMMEDIATE` transaction that reads what it changes. Between them is the
//! network, as between the TypeScript's.

use std::collections::HashSet;
use std::rc::Rc;

use serde_json::{Map, Value};

use crate::core::supervisor::seams::LocalFuture;
use crate::ported::store::Store;
use crate::ported::write::Writer;

/// `MAX_ATTEMPTS`.
pub const MAX_ATTEMPTS: i64 = 6;

/// `backoffMs(attempts)`: 30 s, doubling, at most 16 minutes.
pub fn backoff_ms(attempts: i64) -> i64 {
    let doubled = 2_f64.powf(attempts as f64) * 30_000.0;
    #[allow(clippy::cast_possible_truncation)]
    let ms = doubled.min(16.0 * 60_000.0) as i64;
    ms
}

/// One queued push (`OutboxEntry`).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub item_id: String,
    pub workspace_id: String,
    pub kind: String,
    pub payload: Map<String, Value>,
    pub attempts: i64,
}

/// `SendOutcome`, short of an escalation, which no channel in Rust sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// Retrying cannot help: dropped, said on the item when `notify` says what.
    Dropped {
        error: String,
        notify: Option<String>,
    },
    Failed {
        error: String,
    },
}

/// What one drain did (`DrainResult`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Drained {
    pub sent: usize,
    pub deferred: usize,
    pub dropped: usize,
    pub gave_up: usize,
}

/// What a write of the drain (or of a pack's loop) owes once it commits: effects
/// (`commentPosted`, `mentionSettled`) for the bus, and the item whose files changed (a sender's
/// `settled`, `items:changed`).
#[derive(Debug, Default)]
pub struct Owed {
    pub effects: Vec<Value>,
    pub changed: Option<String>,
}

/// `ChannelSender`: how one channel's pushes are sent, and what its entries are called. A pack's
/// (rust/W8.md P4: Jira's is the developer pack's); the drain around it is the core's.
pub trait ChannelSender {
    /// `send(db, entry)`: what happened, or the error the TypeScript would have thrown out of the
    /// drain.
    fn send(self: Rc<Self>, entry: Entry) -> LocalFuture<Result<Outcome, String>>;
    /// `describe(entry)`, for the give-up comment: "a status change to Jira".
    fn describe(&self, entry: &Entry) -> String;
    /// `gaveUpNote(entry)`: what giving up means for this channel, said in the same comment.
    fn gave_up_note(&self, entry: &Entry) -> String;
    /// `settled(entry)`, once the queue row reflects this attempt: the item to announce as
    /// changed, if any.
    fn settled(&self, _entry: &Entry) -> Option<String> {
        None
    }
}

/// `duePushes(db, channel, now, limit)`.
pub fn due_pushes(
    connection: &rusqlite::Connection,
    channel: &str,
    now: i64,
    limit: i64,
) -> rusqlite::Result<Vec<Entry>> {
    let mut statement = connection.prepare(
        "SELECT id, item_id, workspace_id, kind, payload, attempts FROM outbox \
         WHERE (channel = ?1 AND next_attempt_at <= ?2) ORDER BY id ASC LIMIT ?3",
    )?;
    let rows = statement.query_map(rusqlite::params![channel, now, limit], |row| {
        let payload: String = row.get(4)?;
        Ok(Entry {
            id: row.get(0)?,
            item_id: row.get(1)?,
            workspace_id: row.get(2)?,
            kind: row.get(3)?,
            // `(row.payload ?? {})`: drizzle parses the column; what is not an object reads as one
            // with nothing in it, as `payload["…"]` reads it.
            payload: serde_json::from_str::<Value>(&payload)
                .ok()
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default(),
            attempts: row.get(5)?,
        })
    })?;
    rows.collect()
}

/// One drain of `channel` (`drainChannel`): every due push in order, each one's write in its own
/// transaction, and what the writes owe told through `owe` as each commits.
pub async fn drain_channel(
    store: &Store,
    writer: &Writer,
    channel: &str,
    sender: Rc<dyn ChannelSender>,
    now: i64,
    owe: &dyn Fn(Owed),
) -> Result<Drained, String> {
    let mut result = Drained::default();
    let mut blocked: HashSet<String> = HashSet::new();
    let due = store.read(|connection| due_pushes(connection, channel, now, 50))?;
    for entry in due {
        if blocked.contains(&entry.item_id) {
            continue;
        }
        let outcome = Rc::clone(&sender).send(entry.clone()).await?;
        let changed = sender.settled(&entry);
        match outcome {
            Outcome::Sent => {
                complete(writer, &entry.id)?;
                result.sent += 1;
                owe(Owed {
                    effects: Vec::new(),
                    changed,
                });
            }
            Outcome::Dropped { notify, .. } => {
                let effects = complete_with_note(writer, &entry, notify.as_deref())?;
                result.dropped += 1;
                owe(Owed { effects, changed });
            }
            Outcome::Failed { error } => {
                blocked.insert(entry.item_id.clone());
                // Attachment actions are durable file identity, a deletion whose local row is
                // already gone included: they keep their capped backoff and keep retrying.
                let durable =
                    entry.kind == "attachment_upload" || entry.kind == "attachment_delete";
                if !durable && entry.attempts + 1 >= MAX_ATTEMPTS {
                    let note = format!(
                        "Gave up sending {} after {MAX_ATTEMPTS} attempts: {error}\n\n{}",
                        sender.describe(&entry),
                        sender.gave_up_note(&entry)
                    );
                    let effects = complete_with_note(writer, &entry, Some(&note))?;
                    result.gave_up += 1;
                    owe(Owed { effects, changed });
                    continue;
                }
                defer(writer, &entry.id, now + backoff_ms(entry.attempts), &error)?;
                result.deferred += 1;
                owe(Owed {
                    effects: Vec::new(),
                    changed,
                });
            }
        }
    }
    Ok(result)
}

/// `completePush`.
fn complete(writer: &Writer, id: &str) -> Result<(), String> {
    writer.write(|transaction| transaction.execute("DELETE FROM outbox WHERE id = ?1", [id]))?;
    Ok(())
}

/// `completePush` and, where there is something to say, the engine's note on the item, in one
/// transaction; the note's effects.
fn complete_with_note(
    writer: &Writer,
    entry: &Entry,
    note: Option<&str>,
) -> Result<Vec<Value>, String> {
    let now = writer.now();
    let id = note.map(|_| writer.new_id());
    writer.write(|transaction| {
        transaction.execute("DELETE FROM outbox WHERE id = ?1", [&entry.id])?;
        match (note, id) {
            (Some(body), Some(id)) => {
                let (_, effects) = crate::ported::items_writes::post_core_comment(
                    transaction,
                    now,
                    id,
                    &entry.item_id,
                    body,
                    None,
                )?;
                Ok(effects)
            }
            _ => Ok(Vec::new()),
        }
    })
}

/// `deferPush`: one more attempt counted, from the row as it is now.
fn defer(writer: &Writer, id: &str, next_attempt_at: i64, error: &str) -> Result<(), String> {
    writer.write(|transaction| {
        transaction.execute(
            "UPDATE outbox SET attempts = attempts + 1, next_attempt_at = ?1, last_error = ?2 WHERE id = ?3",
            rusqlite::params![next_attempt_at, error, id],
        )
    })?;
    Ok(())
}
