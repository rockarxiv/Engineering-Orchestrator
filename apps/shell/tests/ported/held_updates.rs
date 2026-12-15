//! W8 LA-2: a pipeline's held template update and its template status on both halves
//! (`pipeline:*` and `record:*`), moving a step's work off it, and what a role's action is handed,
//! replayed against what the TypeScript's real handlers answered, wrote, pushed and asked of the
//! engine (`apps/desktop/src/main/shell/ported.heldUpdates.test.ts` →
//! `fixtures/ported-held-updates.json`).
//!
//! Each case's rows are loaded into a database built from the backend's migrations and each call
//! is answered through [`Channels`], the gallery's seams reading the tree's bundled set, with the
//! clock where the recording stopped it. Every call must answer, push and announce as recorded,
//! and every table after must be the recording's, with the ids each side minted named by order
//! of first appearance, as `pipeline_sections` names them.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::Channels;
use eo_shell::core::channels::gallery::Seams;
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::channels::pipelines;
use eo_shell::core::store::{Outcome, Recorder};
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, Table};
use super::pipeline_sections::{known_ids, minted, store};

/// The tree's bundled set; nothing else of the machine is asked.
struct Tree;

impl Seams for Tree {
    fn signed_in(&self) -> LocalFuture<Outcome<Vec<String>>> {
        panic!("a held update asked which backends are signed in")
    }
    fn directory(&self) -> Outcome<PathBuf> {
        Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../desktop/resources/gallery"))
    }
    fn fetch_index(&self, url: String) -> LocalFuture<Option<Value>> {
        panic!("a held update fetched {url}")
    }
}

#[test]
fn held_updates_step_clearances_and_role_actions_answer_and_write_as_the_typescript_does() {
    let recording = common::fixture("ported-held-updates.json");
    let channels: Vec<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        channels.iter().all(|channel| {
            pipelines::HELD_CHANNELS.contains(channel) || pipelines::CHANNELS.contains(channel)
        }),
        "every channel recorded is one LA-2 answers"
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    let mut calls_made = 0;
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let tables: Vec<String> = case["names"]
            .as_array()
            .expect("names")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let connection = common::migrated();
        connection
            .execute_batch("PRAGMA foreign_keys = OFF;")
            .expect("pragma");
        for table in &tables {
            if case["tables"].get(table).is_none() {
                connection
                    .execute(&format!("DELETE FROM \"{table}\""), [])
                    .unwrap_or_else(|error| panic!("{table}: {error}"));
            }
        }
        common::load(&connection, &case["tables"]);
        connection
            .execute_batch("PRAGMA foreign_keys = ON;")
            .expect("pragma");
        let clock = Arc::new(ManualClock::new(0));
        let pushed = Arc::new(Pushed::default());
        let writer = Arc::new(
            Writer::from_connection(
                connection,
                Arc::clone(&clock) as _,
                Arc::clone(&pushed) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let recorder = Rc::new(Recorder::default());
        let statements = store(&writer, &recorder, false);
        let engine = Rc::new(Table::default());
        let handlers = Channels::new(
            store(&writer, &recorder, false),
            Rc::clone(&engine) as Rc<dyn LiveSupervisor>,
        )
        .with_gallery(Rc::new(Tree));

        let mut known = HashSet::new();
        known_ids(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            known_ids(call.get("payload").unwrap_or(&Value::Null), &mut known);
            if let Some(statement) = call.get("sql").and_then(Value::as_str) {
                statements
                    .write(|connection| connection.execute_batch(statement))
                    .expect("the statement runs");
                continue;
            }
            clock.set(call["now"].as_i64().expect("now"));
            let channel = call["channel"].as_str().expect("channel");
            let result = runtime.block_on(
                handlers
                    .answer_later(channel, call.get("payload"))
                    .unwrap_or_else(|| panic!("{channel} is answered here")),
            );
            let fired = recorder.take();
            ours.push(json!({
                "result": result,
                "effects": fired
                    .iter()
                    .filter_map(|fired| fired.announcement())
                    .map(|announcement| announcement.to_effect())
                    .collect::<Vec<_>>(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
                "engine": std::mem::take(&mut *engine.asked.borrow_mut()),
            }));
            theirs.push(json!({
                "result": call["result"],
                "effects": call["effects"],
                "pushes": call["pushes"],
                "engine": call["engine"],
            }));
            calls_made += 1;
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
        let expected: serde_json::Map<String, Value> = tables
            .iter()
            .map(|table| {
                let rows = case["after"]
                    .get(table)
                    .or_else(|| case["tables"].get(table))
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                (table.clone(), rows)
            })
            .collect();
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let ours = minted(
            &json!({ "calls": ours, "after": after }),
            &known,
            &mut our_names,
        );
        let theirs = minted(
            &json!({ "calls": theirs, "after": expected }),
            &known,
            &mut their_names,
        );
        let asked: Vec<&Value> = case["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .filter(|call| call.get("sql").is_none())
            .collect();
        for (index, (mine, recorded)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            let call = asked[index];
            assert_eq!(
                mine,
                recorded,
                "{what}, call {index} ({} {})",
                call["channel"],
                call.get("payload")
                    .map(Value::to_string)
                    .unwrap_or_default()
            );
        }
        for table in &tables {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
    }
    assert!(calls_made > 70, "a recording of {calls_made} calls");
}
