//! The developer pack's contributions as the Rust pack answers them (rust/W8.md P5,
//! `rust/eo-pack-developer`), against what Node's pack answered (`ported-pack-contributions.json`,
//! recorded by apps/desktop/src/main/shell/ported.packContributions.test.ts): the scheduling
//! answers and the dispatch gate in them, the pack's section texts, task framing and dependency
//! notes, its paragraphs on a route limit's hold, and, in order on one database, where a finished
//! run sends its item and what the pack leaves in the thread for it, with the rows each left; and
//! the forge queue the boot retires (`retireForgeQueue`), with the escalations it posts.
//!
//! A case the recording marks `node` is one the Rust pack hands to Node's pack whole: the replay
//! holds it to doing so (its native answer is none) rather than to an answer.

use std::rc::Rc;
use std::sync::Arc;

use eo_pack_developer::answering::Nothing;
use eo_pack_developer::{boot, route_limits, scheduling, sections, wiring};
use eo_shell::core::repo::StoreUnported;
use eo_shell::core::store::{Announce, Outcome, Recorder, Store};
use eo_shell::core::unported::{Deps, Unported};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};

use super::common;

/// The core's store over the recording's world, foreign keys off as a replay's are.
fn store_with(tables: &Value) -> (Store, Arc<Writer>) {
    let connection = common::migrated();
    connection
        .execute_batch("PRAGMA foreign_keys = OFF")
        .expect("foreign keys off");
    common::load(&connection, tables);
    let writer = Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(common::Frozen(1_767_225_600_000)) as _,
            Arc::new(common::Pushes::default()) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    writer
        .read(|connection| connection.execute_batch("PRAGMA foreign_keys = OFF"))
        .expect("foreign keys off");
    let store = Store::new(
        Arc::clone(&writer),
        Rc::new(Recorder::default()) as Rc<dyn Announce>,
    );
    (store, writer)
}

/// What the supervisor answers beside the database that the pack's routes ask: whether a
/// hand-off's data entry rules refuse the item (`itemEntryRefusal`). The recording's pipelines
/// declare none (`entry_rules` is `[]` on each), so nothing is refused.
struct Supervisor;

impl Unported for Supervisor {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        match function {
            "itemEntryRefusal" => Ok(Value::Null),
            _ => Nothing.call(function, args),
        }
    }
}

/// `work` given the store's ports and [`Supervisor`].
fn with_deps<T>(store: &Store, work: impl FnOnce(Deps<'_>) -> T) -> T {
    let supervisor = Supervisor;
    let unported = StoreUnported::new(store, &supervisor);
    work(Deps::new(store, &unported))
}

/// A native answer as the recording holds an answer: `{ answer }` or `{ thrown }`.
fn as_recorded(answer: Result<Value, String>) -> Value {
    match answer {
        Ok(answer) => json!({ "answer": answer }),
        Err(thrown) => json!({ "thrown": thrown }),
    }
}

/// What the recording says the case answered.
fn recorded(case: &Value) -> Value {
    let mut held = Map::new();
    for key in ["answer", "thrown"] {
        if let Some(value) = case.get(key) {
            held.insert(key.to_owned(), value.clone());
        }
    }
    Value::Object(held)
}

/// Each case of a read: answered natively as Node's pack answered, or handed on where marked.
fn replay_reads(
    store: &Store,
    cases: &Value,
    native: impl Fn(Deps<'_>, &Value) -> Option<Result<Value, String>>,
) -> usize {
    let cases = cases.as_array().expect("cases");
    let mut handed_on = 0;
    for case in cases {
        let answer = with_deps(store, |deps| native(deps, &case["args"]));
        match (case.get("node"), answer) {
            (Some(_), None) => handed_on += 1,
            (Some(why), Some(answer)) => {
                panic!(
                    "{}: answered natively, but the recording hands it to Node ({why}): {answer:?}",
                    case["what"]
                )
            }
            (None, None) => panic!("{}: handed to Node, which it should not be", case["what"]),
            (None, Some(answer)) => {
                assert_eq!(as_recorded(answer), recorded(case), "{}", case["what"]);
            }
        }
    }
    handed_on
}

/// The rows the recording compares after a write, read with its own queries.
fn left(writer: &Writer, queries: &Value) -> Value {
    let mut held = Map::new();
    for (what, query) in queries.as_object().expect("queries") {
        let query = query.as_str().expect("a query").to_owned();
        let rows = writer
            .read(|connection| {
                let mut statement = connection.prepare(&query)?;
                let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
                let rows = statement.query_map([], |row| {
                    let mut fields = Map::new();
                    for (index, name) in names.iter().enumerate() {
                        let value = match row.get::<_, rusqlite::types::Value>(index)? {
                            rusqlite::types::Value::Text(text) => json!(text),
                            rusqlite::types::Value::Integer(number) => json!(number),
                            rusqlite::types::Value::Real(number) => json!(number),
                            _ => Value::Null,
                        };
                        fields.insert(name.clone(), value);
                    }
                    Ok(Value::Object(fields))
                })?;
                rows.collect::<rusqlite::Result<Vec<Value>>>()
            })
            .expect("the rows");
        held.insert(what.clone(), json!(rows));
    }
    Value::Object(held)
}

#[test]
fn the_scheduling_answers_are_node_packs() {
    let recording = common::fixture("ported-pack-contributions.json");
    let (store, _writer) = store_with(&recording["world"]);
    let answer = with_deps(&store, scheduling::answers);
    assert_eq!(as_recorded(answer), recording["scheduling"]);
    let gates = recording["scheduling"]["answer"]["gates"]
        .as_array()
        .expect("gates");
    // Both rules and the open way through each, so the gate is held to more than "nothing".
    for kind in ["no_acceptance_criteria", "dependency_pull_request_pending"] {
        assert!(
            gates.iter().any(|gate| gate["answer"]["kind"] == kind),
            "{kind}"
        );
    }
}

#[test]
fn the_section_texts_framing_and_notes_are_node_packs() {
    let recording = common::fixture("ported-pack-contributions.json");
    let (store, _writer) = store_with(&recording["world"]);
    let handed_on = replay_reads(&store, &recording["sections"], sections::section_texts);
    assert_eq!(handed_on, 0);
    let handed_on = replay_reads(&store, &recording["appendices"], sections::task_appendix);
    assert_eq!(handed_on, 0);
    // The dependency notes are answered here whole (rust/W8.md LE-2): the stacked-on dependency's
    // note, its step and branch, is the pack's own now, not a hand-off to Node.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    for case in recording["notes"].as_array().expect("notes") {
        assert!(
            case.get("node").is_none(),
            "{}: still marked for Node",
            case["what"]
        );
        let answer = runtime.block_on(sections::dependency_notes(&store, &case["args"]));
        assert_eq!(as_recorded(answer), recorded(case), "{}", case["what"]);
    }
}

#[test]
fn the_route_limit_notes_are_node_packs() {
    let recording = common::fixture("ported-pack-contributions.json");
    let (store, _writer) = store_with(&recording["world"]);
    let handed_on = replay_reads(&store, &recording["limits"], |deps, args| {
        Some(Ok(route_limits::notes(deps.store, args)))
    });
    assert_eq!(handed_on, 0);
}

#[test]
fn where_runs_go_and_what_they_leave_are_node_packs() {
    let recording = common::fixture("ported-pack-contributions.json");
    let (store, writer) = store_with(&recording["world"]);
    let queries = &recording["left"];
    let mut handed_on = 0;
    for case in recording["writes"].as_array().expect("writes") {
        let answer = with_deps(&store, |deps| match case["method"].as_str() {
            Some("resolveNextState") => wiring::resolve_next_state(deps, &case["args"]),
            Some("onRunSucceeded") => wiring::on_run_succeeded(deps, &case["args"]),
            other => panic!("no such write: {other:?}"),
        });
        match (case.get("node"), answer) {
            (Some(_), None) => handed_on += 1,
            (Some(why), Some(answer)) => panic!(
                "{}: answered natively, but the recording hands it to Node ({why}): {answer:?}",
                case["what"]
            ),
            (None, None) => panic!("{}: handed to Node, which it should not be", case["what"]),
            (None, Some(answer)) => {
                assert_eq!(as_recorded(answer), recorded(case), "{}", case["what"]);
            }
        }
        assert_eq!(left(&writer, queries), case["left"], "{}", case["what"]);
    }
    assert_eq!(handed_on, 0);
}

#[test]
fn the_forge_queue_is_retired_as_node_packs() {
    let recording = common::fixture("ported-pack-contributions.json");
    let (store, writer) = store_with(&recording["world"]);
    let retired = boot::retire_forge_queue(&store).map(|count| json!(count));
    assert_eq!(as_recorded(retired), recorded(&recording["retired"]));
    assert_eq!(
        left(&writer, &recording["retiredLeft"]),
        recording["retired"]["left"]
    );
}
