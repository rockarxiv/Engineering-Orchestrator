//! The core's own migrator (rust/W8.md, B1) against what the TypeScript backend's leaves behind:
//! `tests/fixtures/ported-migrations.json`, recorded by
//! `apps/desktop/src/main/shell/ported.migrations.test.ts`. Every case is a database migrated to
//! one point of the journal, seeded where it says, and migrated to the end; every refusal a
//! migration after the journal's end. The file is held to the recording as `dump` reads it, which
//! is the recorder's own reading, so the two are byte for byte the same file or the test fails.
//!
//! And the rollback: a database the core migrated, opened by the TypeScript backend (under `tsx`,
//! skipped where there is no Node), which finds nothing to do and nothing wrong.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use eo_shell::core::boot::migrate;
use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;
use serde_json::{Value, json};

use super::common::fixture;

fn desktop() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../desktop")
}

fn migrations() -> PathBuf {
    desktop().join("src/main/db/migrations")
}

/// A scratch directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(what: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "eo-ported-migrations-{what}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a scratch directory");
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The recorder's `folderOf`: the migrations, their journal stopping after `applied` entries,
/// with `extra` after it.
fn folder_of(root: &Path, name: &str, applied: usize, extra: &[(String, String)]) -> PathBuf {
    let folder = root.join(name);
    std::fs::create_dir_all(folder.join("meta")).expect("the folder");
    for file in std::fs::read_dir(migrations()).expect("the migrations") {
        let file = file.expect("a migration");
        if file.file_name().to_string_lossy().ends_with(".sql") {
            std::fs::copy(file.path(), folder.join(file.file_name())).expect("a copy");
        }
    }
    let mut journal: Value = serde_json::from_str(
        &std::fs::read_to_string(migrations().join("meta/_journal.json")).expect("the journal"),
    )
    .expect("the journal's JSON");
    let all = journal["entries"].as_array().cloned().unwrap_or_default();
    let last = all
        .last()
        .and_then(|entry| entry["when"].as_i64())
        .unwrap_or(0);
    let mut entries: Vec<Value> = all.iter().take(applied).cloned().collect();
    for (index, (tag, sql)) in extra.iter().enumerate() {
        std::fs::write(folder.join(format!("{tag}.sql")), sql).expect("an extra migration");
        entries.push(json!({
            "idx": all.len() + index,
            "version": "6",
            "when": last + 1000 * (index as i64 + 1),
            "tag": tag,
            "breakpoints": true,
        }));
    }
    journal["entries"] = Value::Array(entries);
    std::fs::write(
        folder.join("meta/_journal.json"),
        serde_json::to_string_pretty(&journal).expect("the journal written"),
    )
    .expect("the journal");
    folder
}

/// The recorder's `steady`: the clock and the dice overridden on the connection, the same way.
fn steady(connection: &Connection, now: i64) {
    let drawn = Arc::new(AtomicI64::new(0));
    connection
        .create_scalar_function("strftime", 2, FunctionFlags::SQLITE_UTF8, move |context| {
            let format: Option<String> = context.get(0)?;
            let at: Option<String> = context.get(1)?;
            if format.as_deref() != Some("%s") || at.as_deref() != Some("now") {
                return Err(rusqlite::Error::UserFunctionError(
                    format!("strftime({format:?}, {at:?}) is not overridden").into(),
                ));
            }
            Ok(now.to_string())
        })
        .expect("strftime");
    connection
        .create_scalar_function("unixepoch", 1, FunctionFlags::SQLITE_UTF8, move |context| {
            let modifier: Option<String> = context.get(0)?;
            if modifier.as_deref() != Some("subsec") {
                return Err(rusqlite::Error::UserFunctionError(
                    format!("unixepoch({modifier:?}) is not overridden").into(),
                ));
            }
            Ok(now as f64 + 0.25)
        })
        .expect("unixepoch");
    let dice = Arc::clone(&drawn);
    connection
        .create_scalar_function(
            "randomblob",
            1,
            FunctionFlags::SQLITE_UTF8,
            move |context| {
                let size: i64 = context.get(0)?;
                let drawn = dice.fetch_add(1, Ordering::SeqCst) + 1;
                Ok((0..size)
                    .map(|i| ((drawn * 131 + i * 17 + 7) % 256) as u8)
                    .collect::<Vec<u8>>())
            },
        )
        .expect("randomblob");
    connection
        .create_scalar_function("random", 0, FunctionFlags::SQLITE_UTF8, move |_| {
            Ok((drawn.fetch_add(1, Ordering::SeqCst) + 1) * 1_000_003)
        })
        .expect("random");
}

/// `getSchemaVersion`, as the recording holds it.
fn version(connection: &Connection) -> Value {
    let (applied, latest) = migrate::schema_version(connection).expect("the schema version");
    json!({ "migrationsApplied": applied, "latestMigrationAt": latest.map(|latest| latest as i64) })
}

fn dumped<'a>(recorded: &'a Value, index: &Value) -> &'a str {
    recorded["dumps"][index.as_u64().expect("a dump's index") as usize]
        .as_str()
        .expect("a dump")
}

/// The first line two dumps differ at, for a failure that can be read.
fn first_difference(expected: &str, actual: &str) -> String {
    for (number, (left, right)) in expected.lines().zip(actual.lines()).enumerate() {
        if left != right {
            return format!(
                "line {}:\n  TypeScript: {left}\n  Rust:       {right}",
                number + 1
            );
        }
    }
    format!(
        "{} lines in the TypeScript's dump, {} in Rust's",
        expected.lines().count(),
        actual.lines().count()
    )
}

fn assert_dump(recorded: &Value, index: &Value, connection: &Connection, what: &str) {
    let expected = dumped(recorded, index);
    let actual = migrate::dump(connection).expect("the dump");
    assert!(
        expected == actual,
        "{what}: the file is not the TypeScript's: {}",
        first_difference(expected, &actual)
    );
}

#[test]
fn every_point_migrates_to_the_same_file_as_the_typescript() {
    let recorded = fixture("ported-migrations.json");
    let now = recorded["now"].as_i64().expect("now");
    let total = recorded["total"].as_u64().expect("total") as usize;
    let scratch = Scratch::new("points");
    let all = folder_of(&scratch.0, "all", total, &[]);
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() >= 12, "a dozen points");
    for case in cases {
        let applied = case["applied"].as_u64().expect("applied") as usize;
        let what = format!("from {applied} migration(s) ({})", case["tag"]);
        let connection = migrate::open(&scratch.0.join(format!("at-{applied}.db"))).expect(&what);
        steady(&connection, now);
        assert_eq!(
            json!(migrate::is_new_database(&connection).expect("new?")),
            case["born"],
            "{what}"
        );
        migrate::run_migrations(
            &connection,
            &folder_of(&scratch.0, &format!("to-{applied}"), applied, &[]),
        )
        .unwrap_or_else(|error| panic!("{what}: {error}"));
        if let Some(seed) = case["seed"].as_str() {
            connection.execute_batch(seed).expect("the seed");
        }
        assert_dump(
            &recorded,
            &case["at"],
            &connection,
            &format!("{what}, before"),
        );
        assert_eq!(
            json!(migrate::is_new_database(&connection).expect("new?")),
            case["stillNew"],
            "{what}"
        );
        migrate::run_migrations(&connection, &all)
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        assert_dump(&recorded, &case["migrated"], &connection, &what);
        assert_eq!(version(&connection), case["version"], "{what}");
    }
}

#[test]
fn a_failing_migration_is_refused_in_the_typescripts_words() {
    let recorded = fixture("ported-migrations.json");
    let now = recorded["now"].as_i64().expect("now");
    let total = recorded["total"].as_u64().expect("total") as usize;
    let scratch = Scratch::new("refusals");
    let all = folder_of(&scratch.0, "all", total, &[]);
    for (index, refusal) in recorded["refusals"]
        .as_array()
        .expect("refusals")
        .iter()
        .enumerate()
    {
        let what = refusal["name"].as_str().expect("a name");
        let connection = migrate::open(&scratch.0.join(format!("refused-{index}.db"))).expect(what);
        steady(&connection, now);
        migrate::run_migrations(&connection, &all).expect(what);
        let extra = [(
            refusal["tag"].as_str().expect("a tag").to_owned(),
            refusal["sql"].as_str().expect("its SQL").to_owned(),
        )];
        let refused = migrate::run_migrations(
            &connection,
            &folder_of(&scratch.0, &format!("refused-{index}"), total, &extra),
        );
        assert_eq!(
            json!(refused.err()),
            refusal["error"],
            "{what}: the refusal's words"
        );
        let foreign_keys: i64 = connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .expect("the pragma");
        assert_eq!(foreign_keys, 1, "{what}: foreign keys are on again");
        assert_dump(&recorded, &refusal["left"], &connection, what);
        assert_eq!(version(&connection), refusal["version"], "{what}");
    }
}

/// The desktop's `tsx`, where Node is on the PATH to run it, or nothing.
fn tsx() -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|directory| directory.join("node"))
            .find(|candidate| candidate.is_file())
    })?;
    let tsx = desktop().join("node_modules/.bin/tsx");
    tsx.is_file().then_some(tsx)
}

#[test]
fn a_database_the_core_migrated_opens_in_the_typescript_backend() {
    let Some(tsx) = tsx() else {
        eprintln!("skipped: no node on the PATH, or apps/desktop has no tsx (pnpm install)");
        return;
    };
    let scratch = Scratch::new("rollback");
    let database = scratch.0.join("eo.db");
    // Born and migrated by the core as its boot does, with a row or two to carry.
    eo_shell::core::boot::migrate_at_start(&database, &migrations(), 1_767_225_600_000)
        .expect("the core's boot migrates it");
    let before = {
        let connection = migrate::open(&database).expect("the database");
        connection
            .execute_batch(
                "INSERT INTO projects (id, name, key_prefix, created_at, updated_at) \
                 VALUES ('p-rollback', 'Rollback', 'RB', 1, 1);",
            )
            .expect("a project");
        migrate::dump(&connection).expect("the dump")
    };
    let output = std::process::Command::new(tsx)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ts-opens-migrated.mjs"))
        .arg(desktop())
        .arg(&database)
        .current_dir(desktop())
        .output()
        .expect("tsx runs");
    assert!(
        output.status.success(),
        "the TypeScript backend could not open it: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let said: Value = serde_json::from_str(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .last()
            .expect("a line"),
    )
    .expect("its JSON");
    let total = serde_json::from_str::<Value>(
        &std::fs::read_to_string(migrations().join("meta/_journal.json")).expect("the journal"),
    )
    .expect("the journal's JSON")["entries"]
        .as_array()
        .map_or(0, Vec::len);
    assert_eq!(said["isNew"], json!(false));
    assert_eq!(said["error"], Value::Null, "nothing wrong");
    assert_eq!(said["version"]["migrationsApplied"], json!(total));
    // Nothing for it to do: the file is as the core left it.
    let after = migrate::dump(&migrate::open(&database).expect("the database")).expect("the dump");
    assert!(
        before == after,
        "the TypeScript backend changed the core's database: {}",
        first_difference(&before, &after)
    );
}
