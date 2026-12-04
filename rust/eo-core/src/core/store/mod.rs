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
//! What is here, each function held to the TypeScript by `apps/shell/tests/ported/store.rs` replaying
//! `apps/shell/tests/fixtures/ported-store.json` (recorded by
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

use std::cell::Cell;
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
    /// How deep the transactions [`Store::begin`] opened are: 0 outside one.
    open: Cell<usize>,
}

thread_local! {
    /// How many [`Store::write`] and [`Store::read`] closures this thread is running, over any
    /// store: the writer's connection is held while one is, and every store on a core's thread
    /// (the supervisor's, the device record's) shares one writer.
    static HOLDING: Cell<usize> = const { Cell::new(0) };
}

/// One [`Store::write`] or [`Store::read`] closure running on this thread, until dropped.
struct Holding;

/// Whether this thread is inside a store's write or read, where the connection it would read is
/// held (W8 C8a: the assistant's watcher, which reads the chat as a push is made).
pub fn holding() -> bool {
    Holding::held()
}

impl Holding {
    fn new() -> Self {
        HOLDING.with(|holding| holding.set(holding.get() + 1));
        Self
    }

    /// Whether this thread is inside a store's write or read.
    fn held() -> bool {
        HOLDING.with(|holding| holding.get() > 0)
    }
}

impl Drop for Holding {
    fn drop(&mut self) {
        HOLDING.with(|holding| holding.set(holding.get().saturating_sub(1)));
    }
}

impl Store {
    /// A store on `writer`'s connection, announcing to `announce`, on a desktop that is nobody's
    /// replica.
    pub fn new(writer: Arc<Writer>, announce: Rc<dyn Announce>) -> Self {
        Self {
            writer,
            announce,
            replicas: Rc::new(|_| false),
            open: Cell::new(0),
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

    /// The writer under the store, for a port that takes its clock's or its ids' trait.
    pub fn writer(&self) -> &Arc<Writer> {
        &self.writer
    }

    /// `isReplica(db, itemId)`.
    ///
    /// Never inside a [`Store::write`] or a [`Store::read`] (rust/W8.md M1a): the device record
    /// answers it by reading the sign-in and the item on the same writer, whose connection the
    /// closure holds, and the connection's lock is not reentrant, so the question would wait on
    /// itself for ever. Asked there, it panics naming itself rather than hanging the core; ask it
    /// before the write begins and carry the answer in (`transitionItem`'s and `postComment`'s
    /// `ours`).
    pub fn is_replica(&self, item_id: Option<&str>) -> bool {
        assert!(
            !Holding::held(),
            "isReplica was asked inside a store write or read, which holds the connection it \
             would read: ask it before the write begins (rust/W8.md M1a)"
        );
        (self.replicas)(item_id)
    }

    /// One transaction, as drizzle's `db.transaction` runs one: committed when `write` returns,
    /// rolled back when it fails, which is answered as what the TypeScript threw. Inside a
    /// transaction [`Store::begin`] opened, it is a savepoint of that one, as better-sqlite3 nests
    /// a transaction.
    pub fn write<T>(
        &self,
        write: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>,
    ) -> Outcome<T> {
        if self.open.get() == 0 {
            return self
                .writer
                .write(|transaction| {
                    let _holding = Holding::new();
                    write(transaction)
                })
                .map_err(Thrown);
        }
        self.writer
            .read(|connection| {
                let _holding = Holding::new();
                connection.execute_batch("SAVEPOINT eo_store_write")?;
                match write(connection) {
                    Ok(done) => {
                        connection.execute_batch("RELEASE eo_store_write")?;
                        Ok(done)
                    }
                    Err(error) => {
                        connection
                            .execute_batch("ROLLBACK TO eo_store_write; RELEASE eo_store_write")?;
                        Err(error)
                    }
                }
            })
            .map_err(Thrown)
    }

    /// `db.transaction(work)` as it begins, where the work spans calls of its own (a port's
    /// `transaction` question): `BEGIN IMMEDIATE` outside any transaction, so the write lock is
    /// held from the start as [`Writer::write`]'s is; a savepoint inside one.
    pub fn begin(&self) -> Outcome<()> {
        let depth = self.open.get();
        let statement = if depth == 0 {
            "BEGIN IMMEDIATE".to_owned()
        } else {
            format!("SAVEPOINT eo_store_{depth}")
        };
        self.writer
            .read(|connection| connection.execute_batch(&statement))
            .map_err(Thrown)?;
        self.open.set(depth + 1);
        Ok(())
    }

    /// The transaction [`Store::begin`] opened last, committed or rolled back.
    pub fn end(&self, committed: bool) -> Outcome<()> {
        let Some(depth) = self.open.get().checked_sub(1) else {
            return Err(Thrown("no transaction is open".into()));
        };
        let statement = match (depth, committed) {
            (0, true) => "COMMIT".to_owned(),
            (0, false) => "ROLLBACK".to_owned(),
            (_, true) => format!("RELEASE eo_store_{depth}"),
            (_, false) => format!("ROLLBACK TO eo_store_{depth}; RELEASE eo_store_{depth}"),
        };
        self.open.set(depth);
        self.writer
            .read(|connection| connection.execute_batch(&statement))
            .map_err(Thrown)
    }

    /// Whether a transaction [`Store::begin`] opened is open.
    pub fn in_transaction(&self) -> bool {
        self.open.get() > 0
    }

    /// A read on the store's connection, outside any transaction.
    pub fn read<T>(
        &self,
        read: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>,
    ) -> Outcome<T> {
        self.writer
            .read(|connection| {
                let _holding = Holding::new();
                read(connection)
            })
            .map_err(Thrown)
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
