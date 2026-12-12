//! The pipelines, sections and suggestions channels answered in the core
//! (rust/eo-core/src/core/channels/pipelines/, rust/W8.md C4a), and what approving a suggestion
//! asks of the record (`suggestionDoors(db)`, which the core's own pack answers now), against what
//! the TypeScript does, recorded by `apps/desktop/src/main/shell/ported.pipelineSections.test.ts`.
//!
//! Each case's rows are loaded into a database built from the backend's migrations; each call is
//! answered with the clock where the recording stopped it: a channel through [`Channels`], a door
//! through [`suggestions::refusal`] and [`suggestions::settle`], a statement run as it was. A case
//! recorded on a replica asks a store that is one. Every call must answer, push and announce as
//! recorded, and the rows after must be the recording's, with the ids each side minted named by
//! order of first appearance, whole or inside a JSON column.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::Channels;
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::channels::pipelines::{self, Answered, suggestions};
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};

use super::common;
use super::core_channels::{Pushed, Table};

/// Every UUID inside `text`, whole or embedded, with where it starts.
pub(super) fn uuids(text: &str) -> Vec<(usize, &str)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut start = 0;
    while start + 36 <= bytes.len() {
        let candidate = &bytes[start..start + 36];
        let shaped = candidate
            .iter()
            .enumerate()
            .all(|(index, byte)| match index {
                8 | 13 | 18 | 23 => *byte == b'-',
                _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
            });
        if shaped {
            found.push((start, &text[start..start + 36]));
            start += 36;
        } else {
            start += 1;
        }
    }
    found
}

/// Every UUID `value` names, whole or inside a string, so those ids are known rather than minted.
pub(super) fn known_ids(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            for (_, id) in uuids(text) {
                into.insert(id.to_owned());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| known_ids(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| known_ids(item, into)),
        _ => {}
    }
}

/// `value` with every UUID that is not `known` named by its order of first appearance, keys
/// visited in order so both sides meet their ids alike.
pub(super) fn minted(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
    match value {
        Value::String(text) => {
            let mut renamed = String::new();
            let mut from = 0;
            for (start, id) in uuids(text) {
                renamed.push_str(&text[from..start]);
                if known.contains(id) {
                    renamed.push_str(id);
                } else {
                    let index = names.iter().position(|name| name == id).unwrap_or_else(|| {
                        names.push(id.to_owned());
                        names.len() - 1
                    });
                    renamed.push_str(&format!("<minted {index}>"));
                }
                from = start + 36;
            }
            renamed.push_str(&text[from..]);
            Value::String(renamed)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| minted(item, known, names))
                .collect(),
        ),
        Value::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            let mut renamed = Map::new();
            for key in keys {
                renamed.insert(key.clone(), minted(&fields[key], known, names));
            }
            Value::Object(renamed)
        }
        other => other.clone(),
    }
}

pub(super) fn store(writer: &Arc<Writer>, recorder: &Rc<Recorder>, replica: bool) -> Store {
    let store = Store::new(Arc::clone(writer), Rc::clone(recorder) as Rc<dyn Announce>);
    if replica {
        store.with_replicas(Rc::new(|_: Option<&str>| true))
    } else {
        store
    }
}

#[test]
fn pipelines_sections_and_suggestion_doors_answer_and_write_as_the_typescript_does() {
    let recording = common::fixture("ported-pipeline-sections.json");
    let channels: Vec<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        channels
            .iter()
            .all(|channel| pipelines::CHANNELS.contains(channel)),
        "every channel recorded is one C4a answers"
    );
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    let mut calls_made = 0;
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let replica = case.get("replica") == Some(&Value::Bool(true));
        let connection = common::migrated();
        common::load(&connection, &case["tables"]);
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
        let doors = store(&writer, &recorder, replica);
        let handlers = Channels::new(
            store(&writer, &recorder, replica),
            Rc::new(Table::default()) as Rc<dyn LiveSupervisor>,
        );

        let mut known = HashSet::new();
        known_ids(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            known_ids(call.get("payload").unwrap_or(&Value::Null), &mut known);
            known_ids(call.get("itemId").unwrap_or(&Value::Null), &mut known);
            if let Some(statement) = call.get("sql").and_then(Value::as_str) {
                doors
                    .write(|connection| connection.execute_batch(statement))
                    .expect("the statement runs");
                continue;
            }
            clock.set(call["now"].as_i64().expect("now"));
            let result = if let Some(door) = call.get("door").and_then(Value::as_str) {
                let item_id = call["itemId"].as_str().expect("itemId");
                let result_key = call["resultKey"].as_str().expect("resultKey");
                let answered = match door {
                    "refusal" => suggestions::refusal(&doors, item_id, result_key),
                    "settle" => {
                        suggestions::settle(&doors, item_id, result_key).map(|()| Value::Null)
                    }
                    other => panic!("{what}: a door {other}"),
                };
                answered.unwrap_or_else(|thrown| json!({ "thrown": thrown.0 }))
            } else {
                let channel = call["channel"].as_str().expect("channel");
                runtime.block_on(
                    handlers
                        .answer_later(channel, call.get("payload"))
                        .unwrap_or_else(|| panic!("{channel} is answered here")),
                )
            };
            let fired = recorder.take();
            ours.push(json!({
                "result": result,
                "effects": fired
                    .iter()
                    .filter_map(|fired| fired.announcement())
                    .map(|announcement| announcement.to_effect())
                    .collect::<Vec<_>>(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
            }));
            theirs.push(json!({
                "result": call["result"],
                "effects": call["effects"],
                "pushes": call["pushes"],
            }));
            calls_made += 1;
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let ours = minted(
            &json!({ "calls": ours, "after": after }),
            &known,
            &mut our_names,
        );
        let theirs = minted(
            &json!({ "calls": theirs, "after": case["after"] }),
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
                call.get("channel")
                    .or_else(|| call.get("door"))
                    .unwrap_or(&Value::Null),
                call.get("payload")
                    .or_else(|| call.get("itemId"))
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
    assert!(calls_made > 80, "a recording of {calls_made} calls");
}

/// The agents section, where an agent's stored config is not an object: `PublishedAgentSchema`
/// would throw over it in the backend, so the publish is the backend's (W8 LD-3). Every other
/// agents and packs publish is answered here, and recorded.
#[test]
fn an_agents_section_the_schema_would_refuse_is_handed_back_to_the_backend() {
    let connection = common::migrated();
    connection
        .execute_batch(
            "INSERT INTO agents (id, name, role, provider, instructions, config) \
             VALUES ('01970000-0000-7000-8000-00000000a001', 'Odd', 'qa', 'claude', 'Work.', '[1]');",
        )
        .expect("an agent");
    let writer = Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(common::Frozen(1)) as _,
            Arc::new(Pushed::default()) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    let store = store(&writer, &Rc::new(Recorder::default()), false);
    let answered = pipelines::answer(
        &store,
        "sections:publish",
        Some(&json!({ "section": "agents" })),
    );
    assert!(
        matches!(answered, Some(Answered::HandBack)),
        "the agents section is handed back"
    );
    let packs = pipelines::answer(
        &store,
        "sections:publish",
        Some(&json!({ "section": "packs" })),
    );
    assert!(matches!(packs, Some(Answered::Envelope(answer)) if answer["ok"] == json!(true)));
    // A payload the contract refuses is refused here, whichever section it names.
    let refused = pipelines::answer(
        &store,
        "sections:publish",
        Some(&json!({ "section": "agents", "actingDeviceId": 7 })),
    );
    assert!(matches!(refused, Some(Answered::Envelope(answer)) if answer["ok"] == json!(false)));
}
