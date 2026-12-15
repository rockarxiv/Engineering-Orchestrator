//! The migrations, as the TypeScript backend runs them (`db/migrate.ts`'s `runMigrations` over
//! drizzle-orm 0.45's `migrate`): its journal read, each file split where drizzle splits it, the
//! pending ones applied in one transaction, and `__drizzle_migrations` written row for row as
//! drizzle writes it (the same table text, a SHA-256 of each file as `hash`, the journal's `when`
//! as `created_at`), so a database migrated here is one the TypeScript takes as its own and
//! one migrated there is one this takes (rust/W8.md, B1).
//!
//! - `readMigrationFiles` (`drizzle-orm/migrator.js`): `meta/_journal.json`'s entries in order,
//!   each `<tag>.sql` read whole and split on `--> statement-breakpoint`.
//! - `SQLiteSyncDialect.migrate` (`drizzle-orm/sqlite-core/dialect.js`): the table made if it is
//!   not there, the newest row's `created_at` read, then every migration whose `when` is later run
//!   between `BEGIN` and `COMMIT`, and the whole batch rolled back if one statement fails.
//! - `runMigrations`: foreign keys off around it (SQLite's recipe for a table rebuild), and
//!   `PRAGMA foreign_key_check` after, so a migration that orphaned a row fails loudly.
//!
//! Each failure says what the TypeScript's `String(error)` says, since that is what the refusal
//! shows the person (`startMain`'s `showErrorBox`).

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use rusqlite::types::{Value as Sql, ValueRef};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// drizzle's own bookkeeping table, by its default name.
pub const MIGRATIONS_TABLE: &str = "__drizzle_migrations";

/// What drizzle splits a migration file on.
const BREAKPOINT: &str = "--> statement-breakpoint";

/// `CREATE TABLE IF NOT EXISTS` as drizzle's template writes it, whitespace and all: SQLite keeps
/// the statement's text in `sqlite_master`, so it must be the text drizzle sends.
const CREATE_MIGRATIONS_TABLE: &str = "\n\t\t\tCREATE TABLE IF NOT EXISTS \"__drizzle_migrations\" (\n\t\t\t\tid SERIAL PRIMARY KEY,\n\t\t\t\thash text NOT NULL,\n\t\t\t\tcreated_at numeric\n\t\t\t)\n\t\t";

/// One journal entry, read: drizzle's `MigrationMeta`.
#[derive(Debug, Clone, PartialEq)]
pub struct MigrationFile {
    /// `journalEntry.tag`, for saying which one failed.
    pub tag: String,
    /// The file split on the breakpoints, each part as it is (drizzle trims nothing).
    pub sql: Vec<String>,
    /// `journalEntry.when`: what `created_at` records and what is compared with it.
    pub folder_millis: f64,
    /// SHA-256 of the file's text, lowercase hex.
    pub hash: String,
}

/// `new Error(message)` as `String(error)` shows it.
fn error(message: impl std::fmt::Display) -> String {
    format!("Error: {message}")
}

/// `readMigrationFiles({ migrationsFolder })`.
pub fn read_migration_files(folder: &Path) -> Result<Vec<MigrationFile>, String> {
    let shown = folder.to_string_lossy();
    let journal_path = folder.join("meta").join("_journal.json");
    if !journal_path.exists() {
        return Err(error("Can't find meta/_journal.json file"));
    }
    let journal = std::fs::read(&journal_path).map_err(error)?;
    let journal: Value = serde_json::from_str(&String::from_utf8_lossy(&journal))
        .map_err(|problem| format!("SyntaxError: {problem}"))?;
    let entries = journal
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| error("journal.entries is not iterable"))?;
    let mut migrations = Vec::with_capacity(entries.len());
    for entry in entries {
        let tag = js_string(entry.get("tag"));
        let path = format!("{shown}/{tag}.sql");
        let missing = || error(format!("No file {path} found in {shown} folder"));
        let bytes = std::fs::read(&path).map_err(|_| missing())?;
        // `readFileSync(…).toString()`: the bytes as UTF-8, a malformed sequence replaced.
        let query = String::from_utf8_lossy(&bytes).into_owned();
        let folder_millis = entry
            .get("when")
            .map_or(f64::NAN, |when| js_number(&json_to_sql(when)));
        migrations.push(MigrationFile {
            hash: sha256_hex(query.as_bytes()),
            sql: query.split(BREAKPOINT).map(str::to_owned).collect(),
            folder_millis,
            tag,
        });
    }
    Ok(migrations)
}

/// `String(value)` for a journal field: drizzle interpolates it into a path.
fn js_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) => "null".to_owned(),
        Some(other) => other.to_string(),
    }
}

fn json_to_sql(value: &Value) -> Sql {
    match value {
        Value::Number(number) => number.as_i64().map_or_else(
            || Sql::Real(number.as_f64().unwrap_or(f64::NAN)),
            Sql::Integer,
        ),
        Value::String(text) => Sql::Text(text.clone()),
        Value::Bool(flag) => Sql::Integer(i64::from(*flag)),
        _ => Sql::Null,
    }
}

/// `Number(value)` for what SQLite hands back: text read as JavaScript reads it (blank is 0,
/// anything unparsable `NaN`), `null` 0.
fn js_number(value: &Sql) -> f64 {
    match value {
        Sql::Null => 0.0,
        Sql::Integer(integer) => *integer as f64,
        Sql::Real(real) => *real,
        Sql::Text(text) => {
            let text = crate::ported::js_trim(text);
            if text.is_empty() {
                0.0
            } else {
                text.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
        Sql::Blob(_) => f64::NAN,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// A statement drizzle ran that failed, as `String(error)` shows its `DrizzleError`.
fn failed_query(statement: &str) -> String {
    format!("DrizzleError: Failed to run the query '{statement}'")
}

/// `created_at` bound as better-sqlite3 binds a JavaScript number: an integral one as an integer
/// (numeric affinity stores it so either way), any other as a real.
fn bound_millis(millis: f64) -> Sql {
    if millis.fract() == 0.0 && millis.abs() < 9.0e15 {
        Sql::Integer(millis as i64)
    } else {
        Sql::Real(millis)
    }
}

/// `db.dialect.migrate(migrations, session)`: what is pending applied in one transaction, each
/// with its row. Answers how many it applied.
pub fn migrate(connection: &Connection, migrations: &[MigrationFile]) -> Result<usize, String> {
    connection
        .execute_batch(CREATE_MIGRATIONS_TABLE)
        .map_err(|_| failed_query(CREATE_MIGRATIONS_TABLE))?;
    let last = format!(
        "SELECT id, hash, created_at FROM \"{MIGRATIONS_TABLE}\" ORDER BY created_at DESC LIMIT 1"
    );
    let last_created: Option<Sql> = {
        let mut statement = connection.prepare(&last).map_err(|_| failed_query(&last))?;
        let mut rows = statement.query([]).map_err(|_| failed_query(&last))?;
        match rows.next().map_err(|_| failed_query(&last))? {
            Some(row) => Some(row.get::<_, Sql>(2).map_err(|_| failed_query(&last))?),
            None => None,
        }
    };
    let last_millis = last_created.as_ref().map(js_number);
    connection
        .execute_batch("BEGIN")
        .map_err(|_| failed_query("BEGIN"))?;
    let applied = (|| {
        let mut applied = 0;
        for migration in migrations {
            // `Number(last.created_at) < migration.folderMillis`, false for a NaN as in JavaScript.
            if last_millis.is_some_and(|last| {
                last.partial_cmp(&migration.folder_millis) != Some(std::cmp::Ordering::Less)
            }) {
                continue;
            }
            for statement in &migration.sql {
                connection
                    .execute_batch(statement)
                    .map_err(|_| failed_query(statement))?;
            }
            let insert = format!(
                "INSERT INTO \"{MIGRATIONS_TABLE}\" (\"hash\", \"created_at\") VALUES(?, ?)"
            );
            connection
                .execute(
                    &insert,
                    (&migration.hash, bound_millis(migration.folder_millis)),
                )
                .map_err(|_| failed_query(&insert))?;
            applied += 1;
        }
        connection
            .execute_batch("COMMIT")
            .map_err(|_| failed_query("COMMIT"))?;
        Ok::<usize, String>(applied)
    })();
    if applied.is_err() {
        let _ = connection.execute_batch("ROLLBACK");
    }
    applied
}

/// One row of `PRAGMA foreign_key_check` as better-sqlite3 hands it to JavaScript.
fn violation(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let mut fields = Map::new();
    for (index, name) in ["table", "rowid", "parent", "fkid"].into_iter().enumerate() {
        let value = match row.get_ref(index)? {
            ValueRef::Null => Value::Null,
            ValueRef::Integer(integer) => json!(integer),
            ValueRef::Real(real) => json!(real),
            ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
            ValueRef::Blob(_) => Value::Null,
        };
        fields.insert(name.to_owned(), value);
    }
    Ok(Value::Object(fields))
}

/// `runMigrations(db, migrationsFolder)`: foreign keys off for the batch, every dangling
/// reference it left refused, and foreign keys on again whatever happened. Answers how many
/// migrations it applied.
pub fn run_migrations(connection: &Connection, folder: &Path) -> Result<usize, String> {
    connection
        .pragma_update(None, "foreign_keys", false)
        .map_err(|_| failed_query("PRAGMA foreign_keys = OFF"))?;
    let outcome = (|| {
        let migrations = read_migration_files(folder)?;
        let applied = migrate(connection, &migrations)?;
        let check = "PRAGMA foreign_key_check";
        let violations: Vec<Value> = {
            let mut statement = connection.prepare(check).map_err(|_| failed_query(check))?;
            statement
                .query_map([], violation)
                .and_then(Iterator::collect)
                .map_err(|_| failed_query(check))?
        };
        if !violations.is_empty() {
            let shown: Vec<Value> = violations.iter().take(5).cloned().collect();
            return Err(error(format!(
                "migration left {} dangling foreign key reference(s): {}",
                violations.len(),
                Value::Array(shown)
            )));
        }
        Ok(applied)
    })();
    let on = connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(|_| failed_query("PRAGMA foreign_keys = ON"));
    let applied = outcome?;
    on?;
    Ok(applied)
}

/// `isNewDatabase(db)`: no migration has ever run here, asked before the migrations run.
pub fn is_new_database(connection: &Connection) -> rusqlite::Result<bool> {
    let count: i64 = connection.query_row(
        "select count(*) as count from sqlite_master where type = 'table' and name = '__drizzle_migrations'",
        [],
        |row| row.get(0),
    )?;
    Ok(count == 0)
}

/// `getSchemaVersion(db)`: how many migrations are recorded, and the newest one's `created_at`.
pub fn schema_version(connection: &Connection) -> rusqlite::Result<(i64, Option<f64>)> {
    connection.query_row(
        "select count(*) as count, max(created_at) as latest from __drizzle_migrations",
        [],
        |row| {
            let latest = match row.get::<_, Sql>(1)? {
                Sql::Null => None,
                other => Some(js_number(&other)),
            };
            Ok((row.get(0)?, latest))
        },
    )
}

/// `openDb(dbPath)`'s connection as far as a migration is concerned: write-ahead logging (which
/// the file keeps), foreign keys, a writer waited out, and the backend's SQL functions, which a
/// migration may call (`eo_fold_case`).
pub fn open(path: &Path) -> Result<Connection, String> {
    let connection =
        Connection::open(path).map_err(|problem| format!("{}: {problem}", path.display()))?;
    connection
        .busy_timeout(std::time::Duration::from_millis(5000))
        .and_then(|()| connection.pragma_update(None, "journal_mode", "WAL"))
        .and_then(|()| connection.pragma_update(None, "foreign_keys", true))
        .and_then(|()| connection.pragma_update(None, "synchronous", "NORMAL"))
        .map_err(|problem| format!("{}: {problem}", path.display()))?;
    crate::ported::store::register_functions(&connection)?;
    Ok(connection)
}

/// `migrations` in the development build's source tree (`resources.ts`, unpackaged), beside the
/// prompts the ported channels read: found from this crate's own directory, as the backend's
/// entry is (`backend::development_entry`).
pub fn development_migrations_dir() -> PathBuf {
    development_source_main().join("db").join("migrations")
}

/// `apps/desktop/src/main`, found from this crate's own directory, spelled without `..`: what it
/// names reaches an agent's command line (the EO MCP server's path), which is held to the
/// TypeScript's (rust/W8.md P3a, the first `rust` run to reach a CLI).
pub fn development_source_main() -> PathBuf {
    let crate_directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    match crate_directory.parent().and_then(Path::parent) {
        Some(repository) => repository.join("apps/desktop/src/main"),
        None => crate_directory.join("../../apps/desktop/src/main"),
    }
}

/// A database's contents as text, to hold two of them equal (the gate's `.dump`): every schema
/// object's statement, then every table's rows, each value `quote()`d by SQLite itself and each
/// table's rows in order of that text, so the same rows read the same whichever process wrote
/// them. Virtual tables' rows are their shadow tables'. The TypeScript recorder
/// (`ported.migrations.test.ts`) makes the same text from the same queries.
pub fn dump(connection: &Connection) -> rusqlite::Result<String> {
    let mut out = String::new();
    let objects: Vec<(String, String, String, Option<String>)> = {
        let mut statement = connection
            .prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name")?;
        statement
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<rusqlite::Result<_>>()?
    };
    for (kind, name, table, sql) in &objects {
        out.push_str(&format!(
            "{kind} {name} ON {table}: {}\n",
            sql.as_deref().unwrap_or("NULL")
        ));
    }
    for (kind, name, _, sql) in &objects {
        let is_virtual = sql
            .as_deref()
            .is_some_and(|sql| sql.starts_with("CREATE VIRTUAL TABLE"));
        if kind != "table" || is_virtual {
            continue;
        }
        let quoted = name.replace('"', "\"\"");
        let columns: Vec<String> = {
            let mut statement = connection.prepare(&format!(
                "SELECT name FROM pragma_table_info('{}')",
                name.replace('\'', "''")
            ))?;
            statement
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        if columns.is_empty() {
            continue;
        }
        let values = columns
            .iter()
            .map(|column| format!("quote(\"{}\")", column.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" || ',' || ");
        let mut statement = connection.prepare(&format!(
            "SELECT 'INSERT INTO \"{quoted}\" VALUES(' || {values} || ');' AS line FROM \"{quoted}\" ORDER BY 1"
        ))?;
        let lines = statement.query_map([], |row| row.get::<_, String>(0))?;
        for line in lines {
            out.push_str(&line?);
            out.push('\n');
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(files: &[(&str, &str)], when: &[(&str, i64)]) -> tempdir::Dir {
        let dir = tempdir::Dir::new();
        std::fs::create_dir_all(dir.0.join("meta")).expect("meta");
        let entries: Vec<Value> = when
            .iter()
            .enumerate()
            .map(|(idx, (tag, when))| json!({ "idx": idx, "version": "6", "when": when, "tag": tag, "breakpoints": true }))
            .collect();
        std::fs::write(
            dir.0.join("meta/_journal.json"),
            json!({ "version": "7", "dialect": "sqlite", "entries": entries }).to_string(),
        )
        .expect("journal");
        for (tag, sql) in files {
            std::fs::write(dir.0.join(format!("{tag}.sql")), sql).expect("file");
        }
        dir
    }

    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                let path = std::env::temp_dir().join(format!(
                    "eo-boot-migrate-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                ));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).expect("a scratch folder");
                Self(path)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    fn memory() -> Connection {
        let connection = Connection::open_in_memory().expect("a database");
        crate::ported::store::register_functions(&connection).expect("functions");
        connection
    }

    fn rows(connection: &Connection) -> Vec<(Option<i64>, String, i64)> {
        let mut statement = connection
            .prepare("SELECT id, hash, created_at FROM __drizzle_migrations ORDER BY rowid")
            .expect("rows");
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("rows")
    }

    #[test]
    fn what_is_pending_is_applied_once_with_drizzles_rows() {
        let dir = folder(
            &[
                (
                    "0000_a",
                    "CREATE TABLE a (x integer);\n--> statement-breakpoint\nINSERT INTO a VALUES (1);",
                ),
                ("0001_b", "CREATE TABLE b (y text);"),
            ],
            &[("0000_a", 10), ("0001_b", 20)],
        );
        let connection = memory();
        assert!(is_new_database(&connection).expect("asked"));
        assert_eq!(run_migrations(&connection, &dir.0), Ok(2));
        assert!(!is_new_database(&connection).expect("asked"));
        let hash = sha256_hex(b"CREATE TABLE b (y text);");
        assert_eq!(rows(&connection)[1], (None, hash, 20));
        assert_eq!(schema_version(&connection).expect("read"), (2, Some(20.0)));
        // A second start finds nothing newer than the newest row.
        assert_eq!(run_migrations(&connection, &dir.0), Ok(0));
        let table: String = connection
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = '__drizzle_migrations'",
                [],
                |row| row.get(0),
            )
            .expect("the table");
        assert_eq!(
            table,
            "CREATE TABLE \"__drizzle_migrations\" (\n\t\t\t\tid SERIAL PRIMARY KEY,\n\t\t\t\thash text NOT NULL,\n\t\t\t\tcreated_at numeric\n\t\t\t)"
        );
    }

    #[test]
    fn a_failing_statement_rolls_the_whole_batch_back_and_says_drizzles_words() {
        let dir = folder(
            &[
                ("0000_a", "CREATE TABLE a (x integer);"),
                (
                    "0001_b",
                    "CREATE TABLE b (y text);\n--> statement-breakpoint\nINSERT INTO nowhere VALUES (1);",
                ),
            ],
            &[("0000_a", 10), ("0001_b", 20)],
        );
        let connection = memory();
        assert_eq!(
            run_migrations(&connection, &dir.0),
            Err(
                "DrizzleError: Failed to run the query '\nINSERT INTO nowhere VALUES (1);'"
                    .to_owned()
            )
        );
        assert!(
            rows(&connection).is_empty(),
            "the batch is undone, 0000 with it"
        );
        let tables: i64 = connection
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name IN ('a', 'b')",
                [],
                |row| row.get(0),
            )
            .expect("counted");
        assert_eq!(tables, 0);
        let on: i64 = connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .expect("pragma");
        assert_eq!(on, 1, "foreign keys are on again whatever happened");
    }

    #[test]
    fn a_dangling_reference_is_refused_with_the_first_five() {
        let dir = folder(
            &[(
                "0000_a",
                "CREATE TABLE p (id text PRIMARY KEY);\n--> statement-breakpoint\nCREATE TABLE c (p text REFERENCES p(id));\n--> statement-breakpoint\nINSERT INTO c VALUES ('gone');",
            )],
            &[("0000_a", 10)],
        );
        let connection = memory();
        assert_eq!(
            run_migrations(&connection, &dir.0),
            Err("Error: migration left 1 dangling foreign key reference(s): [{\"table\":\"c\",\"rowid\":1,\"parent\":\"p\",\"fkid\":0}]".to_owned())
        );
    }

    #[test]
    fn a_missing_journal_or_file_says_what_drizzle_says() {
        let empty = tempdir::Dir::new();
        assert_eq!(
            read_migration_files(&empty.0),
            Err("Error: Can't find meta/_journal.json file".to_owned())
        );
        let dir = folder(&[], &[("0000_a", 10)]);
        let shown = dir.0.to_string_lossy().into_owned();
        assert_eq!(
            read_migration_files(&dir.0),
            Err(format!(
                "Error: No file {shown}/0000_a.sql found in {shown} folder"
            ))
        );
    }

    #[test]
    fn a_journal_entry_no_later_than_the_newest_row_is_never_run() {
        let dir = folder(
            &[
                ("0000_a", "CREATE TABLE a (x integer);"),
                ("0001_b", "CREATE TABLE b (y text);"),
            ],
            &[("0000_a", 30), ("0001_b", 20)],
        );
        let connection = memory();
        assert_eq!(
            run_migrations(&connection, &dir.0),
            Ok(2),
            "a new database runs every one"
        );
        let later = folder(
            &[
                ("0000_a", "CREATE TABLE a (x integer);"),
                ("0001_b", "CREATE TABLE b (y text);"),
                ("0002_c", "CREATE TABLE c (z text);"),
            ],
            &[("0000_a", 30), ("0001_b", 20), ("0002_c", 25)],
        );
        assert_eq!(
            run_migrations(&connection, &later.0),
            Ok(0),
            "25 is not after 30"
        );
    }
}
