//! The assistant's room (rust/eo-core/src/core/roles/assist.rs, conversation_thread.rs; rust/CORE.md W7c)
//! against what `roles/assist.ts` and `roles/conversationThread.ts` do, recorded function by
//! function by `apps/desktop/src/main/shell/ported.rolesAssist.test.ts`.
//!
//! Replayed as `roles.rs` replays the rest of `roles/`: each case's rows loaded into a database
//! built from the backend's own migrations; each call made through the Rust room on the Rust
//! store with the clock stopped where the recording stopped it, and held to what the TypeScript
//! returned or threw, announced and pushed; and every table left exactly as the TypeScript left
//! it. A call that names an item (a comment) by id reads it with the store first, as the
//! recording's harness reads it with `getItem` (`getComment`). Ids either side minted are renamed
//! by order of first appearance.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::roles::conversation_thread::{self, RESPOND_OUTPUT, Schema};
use eo_shell::core::roles::{assist, cli_tool_cards};
use eo_shell::core::store::{Announce, Outcome, Recorder, Store, Thrown, comments};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};

use super::common;

/// What a call answered: a value, `undefined`, or what it threw.
type Answered = Outcome<Option<Value>>;

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

/// A string argument, or `None` for `null`.
fn optional(args: &[Value], index: usize) -> Option<String> {
    arg(args, index).as_str().map(str::to_owned)
}

fn text(args: &[Value], index: usize) -> String {
    match arg(args, index) {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The item a call names: read by id as `getItem` reads it (or the harness's throw), else the
/// object it was handed.
fn item(store: &Store, given: &Value) -> Outcome<Value> {
    match given {
        Value::String(id) => assist::conversation(store, id),
        other => Ok(other.clone()),
    }
}

/// The schemas a recorded question names.
fn schema(name: &Value) -> Schema {
    match name.as_str() {
        Some("RespondOutputSchema") => RESPOND_OUTPUT,
        other => panic!("no schema {other:?}"),
    }
}

fn number(x: f64) -> Value {
    eo_shell::ported::js::number(x)
}

/// `threadOf(db, conversationId)`, asked each recorded question in turn.
fn thread(store: &Store, conversation_id: &str, questions: &Value) -> Answered {
    let thread = conversation_thread::thread_of(store, conversation_id, None)?;
    let mut answers = Vec::new();
    for question in questions.as_array().into_iter().flatten() {
        let first = question.get(1).and_then(Value::as_str);
        let listed = |found: Vec<&Value>| Value::Array(found.into_iter().cloned().collect());
        answers.push(match question[0].as_str() {
            Some("comments") => Value::Array(thread.comments.clone()),
            Some("find") => thread
                .find(first.unwrap_or_default())
                .cloned()
                .unwrap_or(Value::Null),
            Some("agentCommentsOf") => listed(thread.agent_comments_of(first)),
            Some("under") => listed(thread.under(first.unwrap_or_default())),
            Some("run") => thread.run(first)?.unwrap_or(Value::Null),
            Some("output") => thread
                .output(first, schema(&question[2]))?
                .unwrap_or(Value::Null),
            other => panic!("no question {other:?}"),
        });
    }
    Ok(Some(Value::Array(answers)))
}

/// One recorded call, made through the room.
fn call(store: &Store, function: &str, args: &[Value]) -> Answered {
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    let o = |index: usize| optional(args, index);
    let some = |value: Outcome<Value>| value.map(Some);
    let list = |values: Outcome<Vec<Value>>| values.map(|values| Some(Value::Array(values)));
    let maybe = |value: Outcome<Option<Value>>| value;
    let nullable = |value: Outcome<Option<String>>| {
        value.map(|value| Some(value.map_or(Value::Null, Value::String)))
    };
    match function {
        "readAssistExpiryDays" => {
            assist::read_assist_expiry_days(store).map(|days| Some(number(days)))
        }
        "writeAssistExpiryDays" => {
            assist::write_assist_expiry_days(store, a(0)).map(|days| Some(number(days)))
        }
        "openAssistConversation" => some(assist::open_assist_conversation(store, o(0).as_deref())),
        "assistChatProjectId" => item(store, a(0)).and_then(|conversation| {
            nullable(assist::assist_chat_project_id(store, &conversation))
        }),
        "liveAssistConversations" => {
            let project = (!args.is_empty()).then(|| o(0));
            list(assist::live_assist_conversations(
                store,
                project.as_ref().map(Option::as_deref),
            ))
        }
        "shownAssistConversation" => {
            maybe(assist::shown_assist_conversation(store, o(0).as_deref()))
        }
        "orderedAssistConversations" => {
            list(assist::ordered_assist_conversations(store, o(0).as_deref()))
        }
        "reorderAssistConversation" => some(assist::reorder_assist_conversation(
            store,
            &t(0),
            a(1).as_f64().unwrap_or(f64::NAN),
        )),
        "openAssistRoom" => some(assist::open_assist_room(store, o(0).as_deref())),
        "newAssistRoom" => some(assist::new_assist_room(store, o(0).as_deref())),
        "clearAssistRoom" => some(assist::clear_assist_room(store, o(0).as_deref())),
        "freshAssistRoom" => some(assist::fresh_assist_room(store, o(0).as_deref())),
        "listAssistThreads" => list(assist::list_assist_threads(store, o(0).as_deref())),
        "resumeAssistRoom" => some(assist::resume_assist_room(store, &t(0))),
        "assistBoards" => item(store, a(0))
            .map(|conversation| Some(Value::Array(assist::assist_boards(&conversation)))),
        "recordAssistBoard" => item(store, a(0)).and_then(|conversation| {
            some(assist::record_assist_board(
                store,
                &conversation,
                &t(1),
                o(2).as_deref(),
            ))
        }),
        "assistBoardFor" => item(store, a(0)).and_then(|conversation| {
            nullable(assist::assist_board_for(
                store,
                &conversation,
                o(1).as_deref(),
            ))
        }),
        "isAssistProposal" => {
            let comment = comments::get_comment(store, &t(0))?
                .ok_or_else(|| Thrown(format!("no comment {}", t(0))))?;
            let thread = if a(1) == &Value::Bool(true) {
                let item_id = comment["itemId"].as_str().unwrap_or_default().to_owned();
                Some(conversation_thread::thread_of(store, &item_id, None)?)
            } else {
                None
            };
            assist::is_assist_proposal(store, &comment, thread.as_ref())
                .map(|answer| Some(Value::Bool(answer)))
        }
        "draftsOf" => Ok(Some(Value::Array(assist::drafts_of(a(0))))),
        "approvedModuleTestWriteRefusal" => nullable(assist::approved_module_test_write_refusal(
            store,
            &t(0),
            a(1),
        )),
        "threadOf" => thread(store, &t(0), a(1)),
        "outputOf" => conversation_thread::output_of(store, o(0).as_deref(), schema(a(1)), None)
            .map(|output| Some(output.unwrap_or(Value::Null))),
        "runOf" => conversation_thread::run_of(store, o(0).as_deref(), None),
        "isCliToolCard" => Ok(Some(Value::Bool(cli_tool_cards::is_cli_tool_card(a(0))))),
        "cliToolAddProblem" => nullable(cli_tool_cards::cli_tool_add_problem(store, a(0))),
        "cliToolCardRefusal" => nullable(cli_tool_cards::cli_tool_card_refusal(store, a(0))),
        "cliToolCardDetail" => some(cli_tool_cards::cli_tool_card_detail(store, a(0), a(1))),
        "cliToolCardBody" => {
            cli_tool_cards::cli_tool_card_body(store, a(0)).map(|body| Some(Value::String(body)))
        }
        "cliToolsAssignDetail" => some(cli_tool_cards::cli_tools_assign_detail(
            store,
            a(0),
            a(1).as_array().map_or(&[], Vec::as_slice),
        )),
        "cliToolsAssignPress" => some(cli_tool_cards::cli_tools_assign_press(
            store,
            a(0),
            Some(a(1)),
        )),
        "cliToolsAssignedSaid" => cli_tool_cards::cli_tools_assigned_said(store, a(0), a(1))
            .map(|said| Some(Value::String(said))),
        other => panic!("the room has no function {other}"),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 31] = [
    "readAssistExpiryDays",
    "writeAssistExpiryDays",
    "openAssistConversation",
    "assistChatProjectId",
    "liveAssistConversations",
    "shownAssistConversation",
    "orderedAssistConversations",
    "reorderAssistConversation",
    "openAssistRoom",
    "newAssistRoom",
    "clearAssistRoom",
    "freshAssistRoom",
    "listAssistThreads",
    "resumeAssistRoom",
    "assistBoards",
    "recordAssistBoard",
    "assistBoardFor",
    "isAssistProposal",
    "draftsOf",
    "approvedModuleTestWriteRefusal",
    "threadOf",
    "outputOf",
    "runOf",
    "isCliToolCard",
    "cliToolAddProblem",
    "cliToolCardRefusal",
    "cliToolCardDetail",
    "cliToolCardBody",
    "cliToolsAssignDetail",
    "cliToolsAssignPress",
    "cliToolsAssignedSaid",
];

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
    out.insert(
        "effects".into(),
        Value::Array(
            fired
                .iter()
                .filter_map(eo_shell::core::store::Fired::announcement)
                .map(|announcement| announcement.to_effect())
                .collect(),
        ),
    );
    out.insert("pushes".into(), Value::Array(pushes));
    Value::Object(out)
}

/// The same from the recording.
fn recorded_outcome(call: &Value) -> Value {
    let mut out = Map::new();
    for key in [
        "returned",
        "undefined",
        "threw",
        "fired",
        "effects",
        "pushes",
    ] {
        if let Some(value) = call.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    Value::Object(out)
}

#[test]
fn the_assistants_room_does_what_the_typescript_room_does() {
    let recorded = common::fixture("ported-roles-assist.json");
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
    let cases = recorded["cases"].as_array().expect("cases");
    let mut calls_made = 0;
    let mut called = BTreeSet::new();
    for case in cases {
        let what = case["what"].as_str().unwrap_or_default();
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
            let answered = call(&store, function, &args);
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
    }
    assert_eq!(
        called,
        FUNCTIONS.iter().map(|name| (*name).to_owned()).collect()
    );
    assert!(calls_made > 100, "a recording of {calls_made} calls");
}
