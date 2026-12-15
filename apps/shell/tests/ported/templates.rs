//! The template passes at start (rust/eo-core/src/core/boot/templates, rust/W8.md B2) against what
//! `startMain`'s leave behind (`ported-templates.json`, recorded by
//! apps/desktop/src/main/shell/ported.templates.test.ts): every shipped template version read
//! alike, then each case's rows loaded into a migrated database and its steps taken in order —
//! statements of SQL, a start's passes over the shipped history or an older build's, and a person
//! answering a message in the Inbox through `messages:answer`, which hands the answered message to
//! what the core set on the writer (`Writer::on_message_answered`) — with ids from the same
//! counter and the clock stopped. After each step every table's rows, as `.dump` writes them, are
//! held to the recording's, and the lines the start logged to its lines.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use eo_shell::core::boot::templates::{self, agents, history, origins};
use eo_shell::core::clock::ManualClock;
use eo_shell::core::ids::Ids;
use eo_shell::core::store::{Recorder, Store};
use eo_shell::ported::items_writes;
use eo_shell::ported::write::{Asked, Pusher, Writer};
use eo_shell::router::{Answer, Request, Router};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::common;

/// `00000000-0000-7000-8000-<n>`, as the recording's `uuidv7` mints.
#[derive(Default)]
struct Counted(AtomicU64);

impl Ids for Counted {
    fn new_id(&self) -> String {
        let next = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        format!("00000000-0000-7000-8000-{next:012x}")
    }
}

/// The pushes go nowhere: the recording holds the rows, not the windows' nudges.
struct Nowhere;

impl Pusher for Nowhere {
    fn push(&self, _: &str, _: Value) {}
    fn effect(&self, effect: Value) {
        panic!("the template passes announced {effect}");
    }
    fn ask(&self, question: &str, _: Value) -> Asked {
        panic!("the template passes asked {question} of the backend");
    }
    fn forward(&self, request: Request) -> Answer {
        panic!("{} was handed to the backend", request.channel);
    }
}

fn gallery() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../desktop/resources/gallery")
}

/// A table's rows as `.dump` writes them, in the order of that text (`migrate::dump`'s query).
fn lines_of(connection: &Connection, table: &str) -> Vec<String> {
    let quoted = table.replace('"', "\"\"");
    let columns: Vec<String> = connection
        .prepare(&format!(
            "SELECT name FROM pragma_table_info('{}')",
            table.replace('\'', "''")
        ))
        .expect("the columns")
        .query_map([], |row| row.get(0))
        .expect("the columns")
        .collect::<Result<_, _>>()
        .expect("the columns");
    let values = columns
        .iter()
        .map(|column| format!("quote(\"{}\")", column.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" || ',' || ");
    connection
        .prepare(&format!(
            "SELECT 'INSERT INTO \"{quoted}\" VALUES(' || {values} || ');' AS line FROM \"{quoted}\" ORDER BY 1"
        ))
        .expect("the rows")
        .query_map([], |row| row.get(0))
        .expect("the rows")
        .collect::<Result<_, _>>()
        .expect("the rows")
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("an array")
        .iter()
        .map(|line| line.as_str().expect("a line").to_owned())
        .collect()
}

#[test]
fn the_shipped_history_is_read_as_the_typescript_reads_it() {
    let recorded = common::fixture("ported-templates.json");
    let shipped: Vec<Value> = history::load_template_history(&gallery())
        .0
        .iter()
        .flat_map(|(_, versions)| versions.iter())
        .map(|version| {
            json!({
                "slug": version.slug,
                "version": version.version,
                "notes": version.notes,
                "digest": origins::template_digest(&version.document),
            })
        })
        .collect();
    assert_eq!(Value::Array(shipped), recorded["shipped"]);
}

#[test]
fn the_template_passes_leave_the_rows_the_typescript_leaves() {
    let recorded = common::fixture("ported-templates.json");
    let now = recorded["now"].as_i64().expect("now");
    let shipped = history::load_template_history(&gallery());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    for case in recorded["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().expect("what");
        let path = common::migrated_file();
        let tables: Vec<String> = case["tables"]
            .as_object()
            .expect("tables")
            .keys()
            .cloned()
            .collect();
        let reading = Connection::open(&path).expect("the database");
        reading
            .execute_batch("PRAGMA foreign_keys = OFF;")
            .expect("pragma");
        common::load(&reading, &case["tables"]);
        let writer = Arc::new(
            Writer::new(
                path.clone(),
                Arc::new(ManualClock::new(now)),
                Arc::new(Nowhere),
            )
            .with_ids(Arc::new(Counted::default())),
        );
        let store = Store::new(Arc::clone(&writer), Rc::new(Recorder::default()));
        // What `startMain` registers with `onMessageAnswered`, as the core host sets it: here the
        // answered message is handed back to the test, which runs the core's half on its store.
        let answered: Arc<Mutex<Vec<Value>>> = Arc::default();
        let heard = Arc::clone(&answered);
        writer.on_message_answered(
            agents::TEMPLATE_AGENT_CHOICE_SOURCE,
            Arc::new(move |message| {
                heard.lock().expect("the answers").push(message);
                Box::pin(std::future::ready(()))
            }),
        );
        let router = items_writes::register(
            Router::default(),
            Arc::new(eo_shell::ported::store::Store::new(path.clone())),
            Arc::clone(&writer),
        );
        let mut before: BTreeMap<String, Vec<String>> = tables
            .iter()
            .map(|table| (table.clone(), lines_of(&reading, table)))
            .collect();
        for (index, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            let said: Vec<String> = if let Some(statements) = step.get("sql") {
                for statement in strings(statements) {
                    writer
                        .write(|transaction| transaction.execute_batch(&statement))
                        .unwrap_or_else(|error| panic!("{what}: {statement}: {error}"));
                }
                Vec::new()
            } else if let Some(through) = step.get("run") {
                let history = match through.as_object() {
                    None => shipped.clone(),
                    Some(last) => shipped.through(
                        &last
                            .iter()
                            .map(|(slug, version)| {
                                (
                                    slug.clone(),
                                    version.as_str().expect("a version").to_owned(),
                                )
                            })
                            .collect(),
                    ),
                };
                let done = templates::at_start_with(&store, &history)
                    .unwrap_or_else(|error| panic!("{what}, step {index}: {error}"));
                strings(&done["said"])
            } else {
                let answer = &step["answer"];
                let reply = runtime.block_on(router.dispatch(
                    Request {
                        window: "main".into(),
                        channel: "messages:answer".into(),
                        payload: Some(answer.clone()),
                    },
                    &common::Unreachable,
                ));
                assert_eq!(reply["ok"], true, "{what}: {reply}");
                assert_eq!(reply["data"]["problem"], Value::Null, "{what}: {reply}");
                let messages = std::mem::take(&mut *answered.lock().expect("the answers"));
                assert_eq!(messages.len(), 1, "{what}: one answer handed on");
                assert_eq!(messages[0], reply["data"]["message"], "{what}");
                templates::answered_with(&store, &shipped, &messages[0])
                    .unwrap_or_else(|error| panic!("{what}, step {index}: {error}"))
                    .unwrap_or_default()
            };
            assert_eq!(said, strings(&step["said"]), "{what}, step {index}: said");
            let changed = step["changed"].as_object().expect("changed");
            for table in &tables {
                let after = lines_of(&reading, table);
                let expected = changed
                    .get(table)
                    .map_or_else(|| before[table].clone(), strings);
                if after != expected {
                    let missing: Vec<&String> = expected
                        .iter()
                        .filter(|line| !after.contains(line))
                        .collect();
                    let extra: Vec<&String> = after
                        .iter()
                        .filter(|line| !expected.contains(line))
                        .collect();
                    panic!(
                        "{what}, step {index}: {table} differs\n  recorded, not here: {missing:#?}\n  here, not recorded: {extra:#?}"
                    );
                }
                before.insert(table.clone(), after);
            }
        }
        drop(reading);
        let _ = std::fs::remove_file(&path);
    }
}
