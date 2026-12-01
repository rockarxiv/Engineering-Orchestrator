//! `eo-store` (rust/CORE.md, W7a): the repo functions the core calls, in Rust.
//!
//! The TypeScript's `db/repos` are synchronous functions over one better-sqlite3 connection: each
//! opens its own transaction where it needs one, reads `Date.now()` and mints `uuidv7()`, and
//! announces what it wrote on the write buses (`db/*Events.ts`) once it has committed. This is the
//! same arrangement for the core, built on what the ported writes already share rather than a
//! second database layer: the connection, its transactions, the clock and the ids are
//! [`Writer`]'s (`ported::write`), the pushes go through its [`Pusher`](super::super::ported::write::Pusher),
//! and the announcements go to an [`Announce`] — the core's [`Bus`](super::bus::Bus) in production —
//! held as `withEventsHeld` holds them.
//!
//! What is here, each function held to the TypeScript by `tests/ported/store.rs` replaying
//! `tests/fixtures/ported-store.json` (recorded by
//! `apps/desktop/src/main/shell/ported.store.test.ts`), byte for byte in every stored column:
//!
//! - [`transitions`]: `transitionItem`, the only writer of `items.step_id` (invariant 1), with
//!   what it does on the way — the pipeline and version checks it refuses on, the version an
//!   arrival on another pipeline binds to, the assignee an arrival on a person's step gives, and
//!   the Jira status it queues — and its announcement.
//! - [`comments`]: `postComment` (its files, mentions, the mentions it answers and its Jira
//!   mirror), `postOutputComment`, the mention writes (`resolveMentions`, `settleMention`,
//!   `askAgentAbout`, `dismissOpenMentionsForComment`, `dismissOpenMentionForAgent`), the pin
//!   (`setCommentPinned`) and the reads the scheduler asks of them.
//! - [`runs`]: `createRun`, `updateRun` and the reads and bookkeeping of a run's row.
//! - [`run_events`]: the run's events, which are append-only (invariant 3: nothing here updates
//!   or deletes a row of `run_events`), and the [`run_events::RunEventBuffer`] that allocates
//!   their `seq` in memory.
//! - [`leases`]: the organisation's dispatch leases.
//! - [`messages`]: `messagesRepo` and the sending, revising and resolving of `messages/messages.ts`,
//!   with their pushes.
//! - [`guards`]: `readGuards`, the guardrails as the tick reads them.
//!
//! Dark: nothing in production calls this yet. The backend still makes every one of these writes
//! until W7's flip.

pub mod comments;
pub mod events;
pub mod guards;
pub mod items;
pub mod leases;
pub mod messages;
pub mod run_events;
pub mod runs;
pub(crate) mod sql;
#[cfg(test)]
mod tests;
pub mod transitions;

use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;

use crate::ported::write::Writer;

pub use events::{Announce, Fired, Recorder};

/// What a TypeScript repo function threw, in its words: a refusal it makes itself
/// (`transitionItem: ticket … not found`), SQLite's (`FOREIGN KEY constraint failed`), or what
/// JavaScript says of a row that was not there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thrown(pub String);

impl std::fmt::Display for Thrown {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Thrown {}

/// A repo function's answer, or what it threw.
pub type Outcome<T> = Result<T, Thrown>;

/// A throw from inside a write, carried out through rusqlite's error so that the transaction rolls
/// back as a throw rolls back drizzle's.
pub(crate) fn refuse(message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(Box::new(Thrown(message.into())))
}

/// `isReplica(db, itemId)` (`db/recordRole.ts`): whether this installation holds the item as a
/// copy of the organisation's record (EO-324). The device record answers it; a solo desktop never
/// is one.
pub type Replicas = Rc<dyn Fn(Option<&str>) -> bool>;

/// The store: the core's way to the database.
pub struct Store {
    writer: Arc<Writer>,
    announce: Rc<dyn Announce>,
    replicas: Replicas,
}

impl Store {
    /// A store on `writer`'s connection, announcing to `announce`, on a desktop that is nobody's
    /// replica.
    pub fn new(writer: Arc<Writer>, announce: Rc<dyn Announce>) -> Self {
        Self {
            writer,
            announce,
            replicas: Rc::new(|_| false),
        }
    }

    /// The same store asking `replicas` whether an item is the record's copy.
    #[must_use]
    pub fn with_replicas(mut self, replicas: Replicas) -> Self {
        self.replicas = replicas;
        self
    }

    /// `withEventsHeld(db, work)`: every announcement a write makes while `work` runs is dropped.
    pub fn hold<T>(&self, work: impl FnOnce() -> T) -> T {
        let mut work = Some(work);
        let mut done = None;
        self.announce.hold(&mut || {
            if let Some(work) = work.take() {
                done = Some(work());
            }
        });
        // An `Announce` runs what it is handed; one that did not would have the work run here,
        // unheld, rather than lose the write.
        match (done, work) {
            (Some(done), _) => done,
            (None, Some(work)) => work(),
            (None, None) => unreachable!("the work either ran or is still here"),
        }
    }

    /// `Date.now()`.
    pub fn now(&self) -> i64 {
        self.writer.now()
    }

    /// `uuidv7()`.
    pub fn new_id(&self) -> String {
        self.writer.new_id()
    }

    /// `isReplica(db, itemId)`.
    pub fn is_replica(&self, item_id: Option<&str>) -> bool {
        (self.replicas)(item_id)
    }

    /// One transaction, as drizzle's `db.transaction` runs one: committed when `write` returns,
    /// rolled back when it fails, which is answered as what the TypeScript threw.
    pub fn write<T>(
        &self,
        write: impl FnOnce(&rusqlite::Transaction<'_>) -> rusqlite::Result<T>,
    ) -> Outcome<T> {
        self.writer.write(write).map_err(Thrown)
    }

    /// A read on the store's connection, outside any transaction.
    pub fn read<T>(
        &self,
        read: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>,
    ) -> Outcome<T> {
        self.writer.read(read).map_err(Thrown)
    }

    /// The announcements of a write that has committed, unless held.
    pub fn fire(&self, fired: impl IntoIterator<Item = Fired>) {
        for one in fired {
            if !self.announce.held() {
                self.announce.fired(&one);
            }
        }
    }

    /// `emitPush(channel, payload)`.
    pub fn push(&self, channel: &str, payload: Value) {
        self.writer.push(channel, payload);
    }
}
