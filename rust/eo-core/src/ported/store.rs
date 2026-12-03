//! EO's database, as the ported channels read it.
//!
//! The TypeScript backend owns `<userData>/eo.db`: it creates it, runs the migrations and makes
//! every write. Until the database moves to Rust (rust/MIGRATION.md, phase 3, wave 1) the shell
//! only reads it, through a connection that cannot write (`SQLITE_OPEN_READ_ONLY` and
//! `query_only`). SQLite's WAL lets that connection read beside the backend's: each read sees
//! the last write the backend committed, which is what the backend's own next read would see.
//! Every write the backend makes is committed as it is made (better-sqlite3 is synchronous), so
//! there is nothing it knows that the file does not.
//!
//! Opened on first use rather than at start: the backend has migrated the file by then, since a
//! window only exists once the backend has served IPC (`startMain`), and a window is the only
//! caller.

use std::path::PathBuf;
use std::sync::Mutex;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;

/// The database file, read-only.
pub struct Store {
    path: PathBuf,
    connection: Mutex<Option<Connection>>,
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            connection: Mutex::new(None),
        }
    }

    /// An already-open connection, as tests hand one in.
    pub fn from_connection(connection: Connection) -> Result<Self, String> {
        configure(&connection)?;
        Ok(Self {
            path: PathBuf::new(),
            connection: Mutex::new(Some(connection)),
        })
    }

    /// Runs `read` on the connection, opening it first if this is the first read.
    pub fn read<T>(
        &self,
        read: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        let mut slot = self
            .connection
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.is_none() {
            let connection = Connection::open_with_flags(
                &self.path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|error| format!("{}: {error}", self.path.display()))?;
            configure(&connection)?;
            register_functions(&connection)?;
            *slot = Some(connection);
        }
        let Some(connection) = slot.as_ref() else {
            return Err("the database is not open".into());
        };
        read(connection).map_err(|error| error.to_string())
    }

    /// `getSetting(db, key, fallback)` before the fallback: the stored JSON, or `None` when there
    /// is no row. Drizzle's json column is `JSON.parse` of the text.
    pub fn setting(&self, key: &str) -> Result<Option<Value>, String> {
        let text: Option<String> = self.read(|connection| {
            connection
                .query_row(
                    "SELECT value FROM app_settings WHERE key = ?1",
                    [key],
                    |row| row.get(0),
                )
                .optional()
        })?;
        text.map(|text| serde_json::from_str(&text).map_err(|error| format!("{key}: {error}")))
            .transpose()
    }

    /// The ids of every project, oldest first (`listProjects`).
    pub fn project_ids(&self) -> Result<Vec<String>, String> {
        self.read(|connection| {
            let mut statement =
                connection.prepare_cached("SELECT id FROM projects ORDER BY created_at ASC")?;
            let ids = statement.query_map([], |row| row.get::<_, String>(0))?;
            ids.collect()
        })
    }
}

/// [`Store::setting`] inside a read already holding the connection (calling `setting` there
/// would wait on its own lock).
pub fn setting_in(connection: &Connection, key: &str) -> rusqlite::Result<Option<Value>> {
    let text: Option<String> = connection
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()?;
    text.map(|text| {
        serde_json::from_str(&text).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })
    })
    .transpose()
}

/// What the backend's `openDb` sets that matters to a reader: wait out a writer rather than
/// fail, and never write.
fn configure(connection: &Connection) -> Result<(), String> {
    connection
        .busy_timeout(std::time::Duration::from_millis(5000))
        .and_then(|()| connection.pragma_update(None, "query_only", true))
        .map_err(|error| error.to_string())
}

/// The SQL functions the backend registers on its connection (`db/client.ts`), so a query
/// ported from it runs unchanged here. Tests register the same on their own connections
/// through [`Store::from_connection`]'s caller.
pub fn register_functions(connection: &Connection) -> Result<(), String> {
    connection
        .create_scalar_function(
            "eo_fold_case",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                Ok(match context.get_raw(0) {
                    rusqlite::types::ValueRef::Text(text) => {
                        Some(fold_case(&String::from_utf8_lossy(text)))
                    }
                    _ => None,
                })
            },
        )
        .map_err(|error| error.to_string())
}

/// `foldCase` (`db/textFold.ts`): NFKC, then upper case, then lower case, JavaScript's nearest
/// to Unicode case folding. Rust's case mappings are Unicode's defaults, as V8's are, final
/// sigma included.
pub fn fold_case(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    text.nfkc()
        .collect::<String>()
        .to_uppercase()
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::fold_case;

    #[test]
    fn folds_as_the_backend_does() {
        assert_eq!(fold_case("Échec"), "échec");
        assert_eq!(fold_case("STRASSE"), fold_case("straße"));
        assert_eq!(fold_case("ﬁ"), "fi");
        assert_eq!(fold_case("ΟΔΟΣ"), "οδος");
    }
}
