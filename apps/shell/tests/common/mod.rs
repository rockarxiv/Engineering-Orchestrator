//! What every ported group's test shares (src/ported/PORTING.md): EO's schema, built from the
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
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// A database with EO's own schema: every migration the backend runs, in its journal's order,
/// split where drizzle splits them, with the SQL functions the backend registers.
pub fn migrated() -> rusqlite::Connection {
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
