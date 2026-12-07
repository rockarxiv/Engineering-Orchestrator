//! What every ported group's test shares (rust/eo-core/src/ported/PORTING.md): EO's schema, built from the
//! backend's own migrations, and the replay of a recording through a group's handlers.

#![allow(dead_code)]

use std::sync::Arc;

use eo_shell::ported::store::{Store, register_functions};
use eo_shell::router::{Answer, Fallback, Request, Router};
use rusqlite::types::Value as Sql;
use serde_json::Value;

/// No ported channel may fall through to the backend.
pub struct Unreachable;

impl Fallback for Unreachable {
    fn forward(&self, request: Request) -> Answer {
        panic!("{} reached the backend", request.channel)
    }
}

pub fn fixture(name: &str) -> Value {
    // The registry a recording was made against is the developer pack's over the core's.
    eo_shell::compose();
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// A database with EO's own schema: every migration the backend runs, in its journal's order,
/// split where drizzle splits them, with the SQL functions the backend registers.
pub fn migrated() -> rusqlite::Connection {
    eo_shell::compose();
    let folder = format!(
        "{}/../desktop/src/main/db/migrations",
        env!("CARGO_MANIFEST_DIR")
    );
    let journal: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{folder}/meta/_journal.json")).expect("the journal"),
    )
    .expect("the journal is JSON");
    let connection = rusqlite::Connection::open_in_memory().expect("a database");
    connection
        .execute_batch("PRAGMA foreign_keys = OFF;")
        .expect("pragma");
    register_functions(&connection).expect("the backend's SQL functions");
    for entry in journal["entries"].as_array().expect("entries") {
        let tag = entry["tag"].as_str().expect("tag");
        let sql = std::fs::read_to_string(format!("{folder}/{tag}.sql")).expect("a migration");
        for statement in sql.split("--> statement-breakpoint") {
            if !statement.trim().is_empty() {
                connection
                    .execute_batch(statement)
                    .unwrap_or_else(|error| panic!("{tag}: {error}"));
            }
        }
    }
    connection
}

/// A recorded column value as SQLite holds it. Recordings are raw rows (`SELECT *`), so a value
/// is already what the column stores: JSON columns arrive as their text.
fn sql_value(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        Value::Bool(flag) => Sql::Integer(i64::from(*flag)),
        Value::Number(number) => number
            .as_i64()
            .map(Sql::Integer)
            .unwrap_or_else(|| Sql::Real(number.as_f64().unwrap_or(f64::NAN))),
        Value::String(text) => Sql::Text(text.clone()),
        Value::Array(_) | Value::Object(_) => Sql::Text(value.to_string()),
    }
}

/// Replaces every row of each recorded table with the recorded rows.
pub fn load(connection: &rusqlite::Connection, tables: &Value) {
    for (table, rows) in tables.as_object().expect("tables") {
        connection
            .execute(&format!("DELETE FROM \"{table}\""), [])
            .unwrap_or_else(|error| panic!("{table}: {error}"));
        for row in rows.as_array().expect("rows") {
            let row = row.as_object().expect("a row");
            let columns: Vec<String> = row.keys().map(|column| format!("\"{column}\"")).collect();
            let marks: Vec<String> = (1..=row.len()).map(|index| format!("?{index}")).collect();
            let values: Vec<Sql> = row.values().map(sql_value).collect();
            connection
                .execute(
                    &format!(
                        "INSERT INTO \"{table}\" ({}) VALUES ({})",
                        columns.join(", "),
                        marks.join(", ")
                    ),
                    rusqlite::params_from_iter(values),
                )
                .unwrap_or_else(|error| panic!("{table}: {error}: {row:?}"));
        }
    }
}

/// `rows` (`{ table: [row] }`) inserted as [`load`] inserts them, over what the tables hold.
pub fn append(connection: &rusqlite::Connection, rows: &Value) {
    for (table, rows) in rows.as_object().expect("tables") {
        for row in rows.as_array().expect("rows") {
            let row = row.as_object().expect("a row");
            let columns: Vec<String> = row.keys().map(|column| format!("\"{column}\"")).collect();
            let marks: Vec<String> = (1..=row.len()).map(|index| format!("?{index}")).collect();
            let values: Vec<Sql> = row.values().map(sql_value).collect();
            connection
                .execute(
                    &format!(
                        "INSERT INTO \"{table}\" ({}) VALUES ({})",
                        columns.join(", "),
                        marks.join(", ")
                    ),
                    rusqlite::params_from_iter(values),
                )
                .unwrap_or_else(|error| panic!("{table}: {error}: {row:?}"));
        }
    }
}

/// Replays a recording (`tests/fixtures/<name>`) through `register`'s handlers: each case's
/// tables loaded into a migrated database, each call answered exactly as recorded. And every
/// channel the group ports was recorded.
pub async fn replay(name: &str, channels: &[&str], register: fn(Router, Arc<Store>) -> Router) {
    let recorded = fixture(name);
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(!cases.is_empty(), "{name} records nothing");
    let mut seen = std::collections::BTreeSet::new();
    for case in cases {
        let connection = migrated();
        load(&connection, &case["tables"]);
        let store = Arc::new(Store::from_connection(connection).expect("a store"));
        let router = register(Router::default(), store);
        for call in case["calls"].as_array().expect("calls") {
            let channel = call["channel"].as_str().expect("channel").to_owned();
            seen.insert(channel.clone());
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.clone(),
                        payload: call.get("payload").cloned(),
                    },
                    &Unreachable,
                )
                .await;
            assert_eq!(
                answer,
                call["result"],
                "{name}, {}: {channel} {}",
                case["what"],
                call.get("payload")
                    .map(Value::to_string)
                    .unwrap_or_default()
            );
        }
    }
    let mut ported: Vec<&str> = channels.to_vec();
    ported.sort_unstable();
    assert_eq!(
        seen.iter().map(String::as_str).collect::<Vec<_>>(),
        ported,
        "{name} must record every channel the group ports, and only those"
    );
}

/// A migrated database in a file of its own, since a write test's reader and writer are two
/// connections to it, as the shell's are.
pub fn migrated_file() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "eo-ported-{}-{}.db",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
    let connection = migrated();
    connection
        .execute("VACUUM INTO ?1", [path.to_string_lossy().as_ref()])
        .expect("the database written to a file");
    path
}

/// Every row of each table as better-sqlite3 hands it to JavaScript (`SELECT *`, rowid order):
/// integers and reals as numbers, text as strings, a blob as `JSON.stringify` writes a Buffer.
pub fn snapshot(connection: &rusqlite::Connection, tables: &[String]) -> Value {
    let mut out = serde_json::Map::new();
    for table in tables {
        let mut statement = connection
            .prepare(&format!("SELECT * FROM \"{table}\" ORDER BY rowid"))
            .expect("a snapshot");
        let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
        let rows: Vec<Value> = statement
            .query_map([], |row| {
                let mut fields = serde_json::Map::new();
                for (index, column) in columns.iter().enumerate() {
                    let value = match row.get_ref(index)? {
                        rusqlite::types::ValueRef::Null => Value::Null,
                        rusqlite::types::ValueRef::Integer(integer) => integer.into(),
                        // As JavaScript writes the number better-sqlite3 hands it: `10.0` is `10`.
                        rusqlite::types::ValueRef::Real(real) => eo_shell::ported::js::number(real),
                        rusqlite::types::ValueRef::Text(text) => {
                            Value::String(String::from_utf8_lossy(text).into_owned())
                        }
                        rusqlite::types::ValueRef::Blob(bytes) => serde_json::json!({
                            "type": "Buffer",
                            "data": bytes,
                        }),
                    };
                    fields.insert(column.clone(), value);
                }
                Ok(Value::Object(fields))
            })
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("rows");
        out.insert(table.clone(), Value::Array(rows));
    }
    Value::Object(out)
}

/// The pushes and effects a replayed write made.
#[derive(Default)]
pub struct Pushes(
    pub std::sync::Mutex<Vec<Value>>,
    pub std::sync::Mutex<Vec<Value>>,
);

impl eo_shell::ported::write::Pusher for Pushes {
    fn push(&self, channel: &str, payload: Value) {
        if let Ok(mut pushes) = self.0.lock() {
            pushes.push(serde_json::json!({ "channel": channel, "payload": payload }));
        }
    }

    fn effect(&self, effect: Value) {
        if let Ok(mut effects) = self.1.lock() {
            effects.push(effect);
        }
    }

    /// As a solo desktop answers, which is what every recording is made on: nobody's replica,
    /// so no published section locks anything.
    fn ask(&self, question: &str, _args: Value) -> eo_shell::ported::write::Asked {
        let answer = match question {
            "isReplica" | "isProjectReplica" => Ok(Value::Bool(false)),
            "sectionLock" => Ok(Value::Null),
            other => Err(format!("no answer to {other}")),
        };
        Box::pin(std::future::ready(answer))
    }

    /// A recording is made on a solo desktop, where nothing is handed back; a test that hands
    /// a request back sees this marker in place of the backend's answer.
    fn forward(&self, request: Request) -> Answer {
        Box::pin(std::future::ready(
            serde_json::json!({ "handedBackToTheBackend": request.channel }),
        ))
    }
}

/// The frozen `Date.now()` a recording ran at.
pub struct Frozen(pub i64);

impl eo_shell::ported::write::Clock for Frozen {
    fn now_ms(&self) -> i64 {
        self.0
    }
}

/// Ids minted during a write (UUIDv7s that were in neither the starting rows nor the request)
/// replaced by their order of first appearance, on both sides, so a fresh id is held to being
/// fresh and to being used where the TypeScript used it.
pub fn minted(
    value: &Value,
    known: &std::collections::HashSet<String>,
    names: &mut Vec<String>,
) -> Value {
    match value {
        Value::String(text) if is_uuid(text) && !known.contains(text) => {
            let index = names
                .iter()
                .position(|name| name == text)
                .unwrap_or_else(|| {
                    names.push(text.clone());
                    names.len() - 1
                });
            Value::String(format!("<minted {index}>"))
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| minted(item, known, names))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), minted(item, known, names)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Every string in `value`, so the ids it names are known rather than minted.
pub fn strings(value: &Value, into: &mut std::collections::HashSet<String>) {
    match value {
        Value::String(text) => {
            into.insert(text.clone());
        }
        Value::Array(items) => items.iter().for_each(|item| strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| strings(item, into)),
        _ => {}
    }
}

/// Replays a write recording (`tests/fixtures/<name>`): each case's rows loaded into a migrated
/// database file, the clock frozen where the recording froze it, each call answered as recorded
/// with the same pushes, and the tables left exactly as the TypeScript left them.
pub async fn replay_writes(
    name: &str,
    channels: &[&str],
    register: fn(Router, Arc<Store>, Arc<eo_shell::ported::write::Writer>) -> Router,
) {
    let recorded = fixture(name);
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(!cases.is_empty(), "{name} records nothing");
    let mut seen = std::collections::BTreeSet::new();
    for case in cases {
        let path = migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            register_functions(&connection).expect("functions");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            load(&connection, &case["tables"]);
        }
        let pushes = Arc::new(Pushes::default());
        let writer = Arc::new(eo_shell::ported::write::Writer::new(
            path.clone(),
            Arc::new(Frozen(case["now"].as_i64().expect("now"))),
            Arc::clone(&pushes) as Arc<dyn eo_shell::ported::write::Pusher>,
        ));
        let router = register(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            writer,
        );
        let mut known = std::collections::HashSet::new();
        strings(&case["tables"], &mut known);
        let mut got = Vec::new();
        let mut want = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            let channel = call["channel"].as_str().expect("channel").to_owned();
            seen.insert(channel.clone());
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.clone(),
                        payload: call.get("payload").cloned(),
                    },
                    &Unreachable,
                )
                .await;
            let made: Vec<Value> = std::mem::take(&mut *pushes.0.lock().expect("pushes"));
            let announced: Vec<Value> = std::mem::take(&mut *pushes.1.lock().expect("effects"));
            got.push(serde_json::json!({ "result": answer, "pushes": made, "effects": announced }));
            // A recording made before effects were recorded announced none.
            let effects = call
                .get("effects")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            want.push(serde_json::json!({ "result": call["result"], "pushes": call["pushes"], "effects": effects }));
        }
        let tables: Vec<String> = case["after"]
            .as_object()
            .expect("after")
            .keys()
            .cloned()
            .collect();
        let after = snapshot(
            &rusqlite::Connection::open(&path).expect("the file"),
            &tables,
        );
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        let got = minted(
            &serde_json::json!({ "calls": got, "after": after }),
            &known,
            &mut ours,
        );
        let want = minted(
            &serde_json::json!({ "calls": want, "after": case["after"] }),
            &known,
            &mut theirs,
        );
        let _ = std::fs::remove_file(&path);
        assert_eq!(got, want, "{name}, {}", case["what"]);
    }
    let mut ported: Vec<&str> = channels.to_vec();
    ported.sort_unstable();
    assert_eq!(
        seen.iter().map(String::as_str).collect::<Vec<_>>(),
        ported,
        "{name} must record every channel the group ports, and only those"
    );
}
