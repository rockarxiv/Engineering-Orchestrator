//! Writes made in Rust (rust/MIGRATION.md, phase 3b), for the channels whose handlers do nothing
//! but write the database and emit pushes.
//!
//! The backend still runs, and still writes the same file. Two writers on one SQLite file are
//! what SQLite is built for: a write takes the database's write lock (`BEGIN IMMEDIATE`), waits
//! out the other writer (`busy_timeout`, as the backend's `openDb` sets it), and commits before
//! the channel answers, as better-sqlite3's synchronous writes do. What the backend reads next is
//! what was written here.
//!
//! What a write cannot do from here is reach the backend's memory. So only a handler whose
//! effects are the database and its pushes may move. The pushes go back to the backend
//! ([`Pusher`]), which emits each one as its own (apps/shell/LINK.md, `pushed`): its own listeners
//! (`onPush`) hear it, and every window gets it, exactly as if the backend had made the write.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use serde_json::Value;

use super::store::register_functions;

/// Where a write's pushes and effects go: the backend, which emits each push as its own and
/// applies each effect as its own writes do (`ipc/shellEffects.ts`).
pub trait Pusher: Send + Sync {
    /// `channel` without the `push:` prefix, as `emitPush` names it.
    fn push(&self, channel: &str, payload: Value);
    /// One of `ShellEffectSchema`'s effects: `{ "kind": "commentPosted", … }`.
    fn effect(&self, effect: Value);
    /// One of `shellAnswers`' questions about the backend's memory (`isReplica`,
    /// `isProjectReplica`, `sectionLock`), answered by the backend.
    fn ask(&self, question: &str, args: Value) -> Asked;
    /// Hands a request to the backend unchanged, as the router does for a channel nobody
    /// ported: for a handler that learns only after asking (`ask`) that this request is one the
    /// backend must answer (a replica's, sent to the organisation's record).
    fn forward(&self, request: crate::router::Request) -> crate::router::Answer;
}

/// The backend's answer to an `ask`, when it comes.
pub type Asked = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>>;

/// What answering a source's messages sets going here rather than in the backend
/// (`onMessageAnswered`, `messages/messages.ts`): given the answered message, done when its
/// future is (rust/W8.md, B2). Set only where no backend is spawned.
pub type AnswerHandler = Arc<
    dyn Fn(Value) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync,
>;

/// What asks a pack's loop to tick now, by its name (`requestJiraPullDrain`): the core's
/// `core.<loop>.kick`, set where the core runs the packs' loops ([`Writer::on_kick`]).
pub type Kicker = Arc<dyn Fn(&str) + Send + Sync>;

/// What only the core can answer for a ported write, where this launch's core does (rust/W8.md,
/// LE-1): `core.<method>` asked by name, set where the core owns what answers it
/// ([`Writer::on_reach`]). A write that needs one of these and finds none here hands its request
/// back, as before.
pub trait Reach: Send + Sync {
    /// Whether `core.<method>` is answered by this launch's core.
    fn answers(&self, method: &str) -> bool;
    /// `core.<method>(args)`.
    fn ask(&self, method: &str, args: Value) -> Asked;
}

// `Date.now()` and `uuidv7()` are the core's (`crate::core`), so a ported write and the core
// read one clock and mint alike; a recording freezes the clock through the same trait.
pub use crate::core::clock::{Clock, SystemClock};
pub use crate::core::ids::Ids;

/// A write connection to the backend's database.
pub struct Writer {
    path: PathBuf,
    connection: Mutex<Option<Connection>>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn Ids>,
    pusher: Arc<dyn Pusher>,
    /// `answerHandlers`, by the message's source.
    answered: Mutex<Vec<(String, AnswerHandler)>>,
    /// The packs' loops' kick, where they are the core's.
    kicker: Mutex<Option<Kicker>>,
    /// What only the core answers, where it does.
    reach: Mutex<Option<Arc<dyn Reach>>>,
}

impl Writer {
    pub fn new(path: PathBuf, clock: Arc<dyn Clock>, pusher: Arc<dyn Pusher>) -> Self {
        Self {
            path,
            connection: Mutex::new(None),
            clock,
            ids: Arc::new(crate::core::ids::Uuidv7),
            pusher,
            answered: Mutex::default(),
            kicker: Mutex::default(),
            reach: Mutex::default(),
        }
    }

    /// An already-open connection, as tests hand one in.
    pub fn from_connection(
        connection: Connection,
        clock: Arc<dyn Clock>,
        pusher: Arc<dyn Pusher>,
    ) -> Result<Self, String> {
        configure(&connection)?;
        Ok(Self {
            path: PathBuf::new(),
            connection: Mutex::new(Some(connection)),
            clock,
            ids: Arc::new(crate::core::ids::Uuidv7),
            pusher,
            answered: Mutex::default(),
            kicker: Mutex::default(),
            reach: Mutex::default(),
        })
    }

    /// The same writer minting its ids from `ids` (the core's, or a harness's [`Ids`]) rather
    /// than the process's UUIDv7s.
    #[must_use]
    pub fn with_ids(mut self, ids: Arc<dyn Ids>) -> Self {
        self.ids = ids;
        self
    }

    /// `onMessageAnswered(source, handler)`: one handler per source, a later one replacing it.
    pub fn on_message_answered(&self, source: &str, handler: AnswerHandler) {
        let mut answered = self
            .answered
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        answered.retain(|(held, _)| held != source);
        answered.push((source.to_owned(), handler));
    }

    /// The handler [`Writer::on_message_answered`] set for `source`, if any.
    pub fn answer_handler(&self, source: &str) -> Option<AnswerHandler> {
        let answered = self
            .answered
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        answered
            .iter()
            .find(|(held, _)| held == source)
            .map(|(_, handler)| Arc::clone(handler))
    }

    /// Where a write asks a pack's loop to tick now (rust/W8.md C3): set where the core runs the
    /// packs' loops, so a write that would kick the backend's own is answered here only then.
    pub fn on_kick(&self, kicker: Kicker) {
        *self
            .kicker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(kicker);
    }

    /// The kick [`Writer::on_kick`] set, if any.
    pub fn kicker(&self) -> Option<Kicker> {
        self.kicker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Where this launch's core answers what a ported write cannot reach itself ([`Reach`]).
    pub fn on_reach(&self, reach: Arc<dyn Reach>) {
        *self
            .reach
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(reach);
    }

    /// `core.<method>(args)`, or `None` where nothing here answers it and the backend must.
    pub fn reach(&self, method: &str, args: Value) -> Option<Asked> {
        let reach = self
            .reach
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()?;
        reach.answers(method).then(|| reach.ask(method, args))
    }

    /// Whether `core.<method>` is answered here ([`Writer::reach`]).
    pub fn reaches(&self, method: &str) -> bool {
        self.reach
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|reach| reach.answers(method))
    }

    /// `Date.now()`.
    pub fn now(&self) -> i64 {
        self.clock.now_ms()
    }

    /// `uuidv7()`, from this writer's [`Ids`]: [`new_id`] unless [`Writer::with_ids`] said
    /// otherwise.
    pub fn new_id(&self) -> String {
        self.ids.new_id()
    }

    /// Runs `write` in one transaction that holds the write lock from its start, and commits it.
    /// Nothing is written if `write` fails.
    pub fn write<T>(
        &self,
        write: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        let mut slot = self.opened()?;
        let Some(connection) = slot.as_mut() else {
            return Err("the database is not open".into());
        };
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| error.to_string())?;
        let result = write(&transaction).map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(result)
    }

    /// Runs `read` on the write connection outside any transaction, as a better-sqlite3 read
    /// runs: for the core's store (`core::store`), whose reads sit between its writes on the one
    /// connection.
    pub fn read<T>(
        &self,
        read: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        let slot = self.opened()?;
        let Some(connection) = slot.as_ref() else {
            return Err("the database is not open".into());
        };
        read(connection).map_err(|error| error.to_string())
    }

    /// The connection, opened on first use.
    fn opened(&self) -> Result<std::sync::MutexGuard<'_, Option<Connection>>, String> {
        let mut slot = self
            .connection
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.is_none() {
            let connection = Connection::open_with_flags(
                &self.path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|error| format!("{}: {error}", self.path.display()))?;
            configure(&connection)?;
            *slot = Some(connection);
        }
        Ok(slot)
    }

    /// Asks the backend what it holds in memory (`ipc/shellAnswers.ts`).
    pub fn ask(&self, question: &str, args: Value) -> Asked {
        self.pusher.ask(question, args)
    }

    /// `handleIpcRequest`'s first check for a lockable channel: the section-locked refusal the
    /// backend would give, or `None`. Asked of the backend, since whether this desktop is a
    /// replica of an organisation's record is in its memory.
    pub async fn section_lock(
        &self,
        channel: &str,
        payload: Option<&Value>,
    ) -> Result<Option<Value>, String> {
        let refusal = self
            .ask(
                "sectionLock",
                serde_json::json!({ "channel": channel, "payload": payload.cloned().unwrap_or(Value::Null) }),
            )
            .await?;
        Ok((!refusal.is_null()).then_some(refusal))
    }

    /// Hands `request` to the backend unchanged and answers with whatever it answers.
    pub fn forward(&self, request: crate::router::Request) -> crate::router::Answer {
        self.pusher.forward(request)
    }

    /// `emitPush(channel, payload)`, by way of the backend.
    pub fn push(&self, channel: &str, payload: Value) {
        self.pusher.push(channel, payload);
    }

    /// An announcement the backend's own write would have made after committing
    /// (`notifyCommentPosted`, `engine.notifyStateChange`, …), made by the backend. Called after
    /// [`Writer::write`] has committed, as the TypeScript announces after its transaction.
    pub fn effect(&self, effect: Value) {
        self.pusher.effect(effect);
    }

    /// `setSetting(db, key, value)`: the JSON text, and `updated_at` now, inserted or replaced.
    pub fn set_setting(
        &self,
        transaction: &Transaction<'_>,
        key: &str,
        value: &Value,
    ) -> rusqlite::Result<()> {
        let now = self.now();
        transaction.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            (key, value.to_string(), now),
        )?;
        Ok(())
    }
}

/// A writer mints as [`Writer::new_id`] does, for a write handed an [`Ids`] (W8 C4a).
impl crate::core::ids::Ids for Writer {
    fn new_id(&self) -> String {
        Writer::new_id(self)
    }
}

/// A fresh UUIDv7, as `uuidv7()` (packages/core/src/uuid.ts) makes one: the core's
/// [`crate::core::ids::uuidv7`].
pub fn new_id() -> String {
    crate::core::ids::uuidv7()
}

/// What the backend's `openDb` sets: foreign keys enforced, writers waited out, and its SQL
/// functions, which a trigger may call.
fn configure(connection: &Connection) -> Result<(), String> {
    connection
        .busy_timeout(std::time::Duration::from_millis(5000))
        .and_then(|()| connection.pragma_update(None, "foreign_keys", true))
        .and_then(|()| connection.pragma_update(None, "synchronous", "NORMAL"))
        .map_err(|error| error.to_string())?;
    register_functions(connection)
}
