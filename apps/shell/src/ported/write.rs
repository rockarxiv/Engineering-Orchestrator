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
//! ([`Pusher`]), which emits each one as its own (LINK.md, `pushed`): its own listeners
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

/// `Date.now()`, which a recording freezes.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}

/// The wall clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0)
    }
}

/// A write connection to the backend's database.
pub struct Writer {
    path: PathBuf,
    connection: Mutex<Option<Connection>>,
    clock: Arc<dyn Clock>,
    pusher: Arc<dyn Pusher>,
}

impl Writer {
    pub fn new(path: PathBuf, clock: Arc<dyn Clock>, pusher: Arc<dyn Pusher>) -> Self {
        Self {
            path,
            connection: Mutex::new(None),
            clock,
            pusher,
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
            pusher,
        })
    }

    /// `Date.now()`.
    pub fn now(&self) -> i64 {
        self.clock.now_ms()
    }

    /// Runs `write` in one transaction that holds the write lock from its start, and commits it.
    /// Nothing is written if `write` fails.
    pub fn write<T>(
        &self,
        write: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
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

/// A fresh UUIDv7, as `uuidv7()` (packages/core/src/uuid.ts) makes one.
pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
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
