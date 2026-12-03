//! The assistant's parts outside the supervisor (rust/W7D.md, S11) against what the TypeScript
//! does, recorded function by function by `apps/desktop/src/main/shell/ported.assistant.test.ts`:
//! `roles/prompts.ts`'s files (rust/eo-core/src/core/roles/prompts.rs), `roles/briefedChat.ts`
//! (briefed_chat.rs) and `ipc/assistDeltas.ts`'s numbering (assist_deltas.rs).
//!
//! Replayed as `roles_assist.rs` replays the assistant's room: each case's rows loaded into a
//! database built from the backend's own migrations and its prompt files written to a directory of
//! its own; each call made on the Rust store with the clock stopped where the recording stopped it,
//! held to what the TypeScript returned or threw, announced and pushed; and every table left as the
//! TypeScript left it. Ids either side minted are renamed by order of first appearance.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::roles::assist_deltas::AssistDeltas;
use eo_shell::core::roles::{briefed_chat, prompts};
use eo_shell::core::store::{Announce, Outcome, Recorder, Store, Thrown};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};

use super::common;

/// What a call answered: a value, `undefined`, or what it threw.
type Answered = Outcome<Option<Value>>;

const FUNCTIONS: [&str; 7] = [
    "loadRolePrompt",
    "syncRolePrompts",
    "openBriefedChat",
    "assistDeltaSeq",
    "nextAssistDelta",
    "watchesAssistDeltas",
    "itemsChanged",
];

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

/// One call, made through the Rust port; a push the TypeScript made with `emitPush` is pushed.
fn call(
    store: &Store,
    dir: &Path,
    deltas: &mut AssistDeltas,
    pushed: &Pushed,
    function: &str,
    args: &[Value],
) -> Answered {
    let push = |payload: Value| pushed.push("assist:delta", payload);
    match function {
        "loadRolePrompt" => Ok(prompts::load_role_prompt(
            dir,
            arg(args, 0).as_str().unwrap_or_default(),
        )?
        .map(Value::String)),
        "syncRolePrompts" => prompts::sync_role_prompts(store, dir).map(Some),
        "openBriefedChat" => {
            let input = arg(args, 0);
            briefed_chat::open_briefed_chat(
                store,
                input["projectId"].as_str(),
                input["pipelineId"].as_str().unwrap_or_default(),
                input["brief"].as_str().unwrap_or_default(),
                input["asking"].as_str(),
            )
            .map(Some)
        }
        "assistDeltaSeq" => {
            let (seq, boundary) = deltas.seq_for_view(arg(args, 0));
            if let Some(boundary) = boundary {
                push(boundary);
            }
            Ok(Some(json!(seq)))
        }
        "nextAssistDelta" => Ok(Some(deltas.next_delta(arg(args, 0)).unwrap_or(Value::Null))),
        "watchesAssistDeltas" => Ok(Some(json!(
            deltas.watches(arg(args, 0).as_str().unwrap_or_default())
        ))),
        "itemsChanged" => {
            let view = match arg(args, 1) {
                Value::Null => Ok(None),
                thrown if thrown.get("throws").is_some() => {
                    Err(thrown["throws"].as_str().unwrap_or_default().to_owned())
                }
                view => Ok(Some(view.clone())),
            };
            if let Some(delta) =
                deltas.items_changed(arg(args, 0).as_str().unwrap_or_default(), view)
            {
                push(delta);
            }
            Ok(None)
        }
        other => panic!("no function {other}"),
    }
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Every UUID inside a string, where it sits.
fn uuids_in(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at + 36 <= bytes.len() {
        if text.is_char_boundary(at)
            && text.is_char_boundary(at + 36)
            && is_uuid(&text[at..at + 36])
        {
            found.push((at, at + 36));
            at += 36;
        } else {
            at += 1;
        }
    }
    found
}

fn strings(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            into.insert(text.clone());
            for (start, end) in uuids_in(text) {
                into.insert(text[start..end].to_owned());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| strings(item, into)),
        _ => {}
    }
}

/// Ids neither the rows nor the arguments held, renamed by first appearance, an object's keys
/// walked in sorted order so that the order the two sides wrote them in does not matter.
fn minted(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
    let mut name = |id: &str| -> String {
        let index = names.iter().position(|seen| seen == id).unwrap_or_else(|| {
            names.push(id.to_owned());
            names.len() - 1
        });
        format!("<minted {index}>")
    };
    match value {
        Value::String(text) if known.contains(text) => value.clone(),
        Value::String(text) => {
            let mut out = String::new();
            let mut last = 0;
            for (start, end) in uuids_in(text) {
                let id = &text[start..end];
                out.push_str(&text[last..start]);
                if known.contains(id) {
                    out.push_str(id);
                } else {
                    out.push_str(&name(id));
                }
                last = end;
            }
            out.push_str(&text[last..]);
            Value::String(out)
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
            let mut out = Map::new();
            for key in keys {
                out.insert(key.clone(), minted(&fields[key], known, names));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// The pushes a store made.
#[derive(Default)]
struct Pushed(std::sync::Mutex<Vec<Value>>);

impl Pusher for Pushed {
    fn push(&self, channel: &str, payload: Value) {
        if let Ok(mut pushes) = self.0.lock() {
            pushes.push(json!({ "channel": channel, "payload": payload }));
        }
    }

    fn effect(&self, effect: Value) {
        panic!("the store announced {effect} as a ported write would, rather than on its bus")
    }

    fn ask(&self, question: &str, _: Value) -> eo_shell::ported::write::Asked {
        panic!("the store asked {question}")
    }

    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        panic!("the store handed {} back", request.channel)
    }
}

/// What the recording holds a call to, from what the store did.
fn outcome(
    answered: Answered,
    fired: &[eo_shell::core::store::Fired],
    pushes: Vec<Value>,
) -> Value {
    let mut out = Map::new();
    match answered {
        Ok(Some(value)) => {
            out.insert("returned".into(), value);
        }
        Ok(None) => {
            out.insert("undefined".into(), Value::Bool(true));
        }
        Err(Thrown(message)) => {
            out.insert("threw".into(), Value::String(message));
        }
    }
    out.insert(
        "fired".into(),
        Value::Array(
            fired
                .iter()
                .map(eo_shell::core::store::Fired::recorded)
                .collect(),
        ),
    );
    out.insert("pushes".into(), Value::Array(pushes));
    Value::Object(out)
}

/// The same from the recording.
fn recorded_outcome(call: &Value) -> Value {
    let mut out = Map::new();
    for key in ["returned", "undefined", "threw", "fired", "pushes"] {
        if let Some(value) = call.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    Value::Object(out)
}

#[test]
fn the_assistants_parts_do_what_the_typescript_does() {
    let recorded = common::fixture("ported-assistant.json");
    let names: BTreeSet<&str> = recorded["functions"]
        .as_array()
        .expect("functions")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        names,
        FUNCTIONS.into_iter().collect(),
        "the recording and the replay name the same functions"
    );
    let tables: Vec<String> = recorded["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut calls_made = 0;
    let mut called = BTreeSet::new();
    for (number, case) in recorded["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .enumerate()
    {
        let what = case["what"].as_str().unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "eo-ported-assistant-{}-{number}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a prompts directory");
        for (name, text) in case["prompts"].as_object().into_iter().flatten() {
            std::fs::write(dir.join(name), text.as_str().unwrap_or_default())
                .expect("a prompt file");
        }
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
        let store = Store::new(
            Arc::clone(&writer),
            Rc::clone(&recorder) as Rc<dyn Announce>,
        );
        let mut deltas = AssistDeltas::new();
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        for recorded_call in case["calls"].as_array().expect("calls") {
            strings(&recorded_call["args"], &mut known);
            let function = recorded_call["fn"].as_str().expect("fn");
            called.insert(function.to_owned());
            clock.set(recorded_call["now"].as_i64().expect("now"));
            let args = recorded_call["args"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let answered = call(&store, &dir, &mut deltas, &pushed, function, &args);
            let pushes = std::mem::take(&mut *pushed.0.lock().expect("pushes"));
            ours.push(outcome(answered, &recorder.take(), pushes));
            theirs.push(recorded_outcome(recorded_call));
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
        for (index, (mine, recorded_call)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            assert_eq!(
                mine, recorded_call,
                "{what}, call {index} ({})",
                case["calls"][index]["fn"]
            );
        }
        for table in &tables {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(
        called,
        FUNCTIONS.iter().map(|name| (*name).to_owned()).collect()
    );
    assert!(calls_made > 200, "a recording of {calls_made} calls");
}
