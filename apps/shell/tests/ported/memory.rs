//! W7c's memory (rust/eo-core/src/core/memory) against what the TypeScript's `memory/` functions do, recorded
//! function by function by `apps/desktop/src/main/shell/ported.memory.test.ts`.
//!
//! Each case's rows are loaded into a database built from the backend's own migrations; each call
//! is made through the Rust with the clock stopped where the recording stopped it, the questions
//! it asks of functions not yet ported answered from the recording's table
//! ([`Table`](eo_shell::core::unported::Table)). It must return or throw what the TypeScript
//! did, push what it pushed, ask the same questions with the same arguments in the same order,
//! and leave a learning review's state as the TypeScript left it. Ids either side minted are
//! renamed by order of first appearance, inside strings too.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::memory::review_skills::{
    DEFAULT_SKILL_MAX_BODY_CHARS, ReviewSkillState, answer_review_skill_tool,
    commit_held_skill_writes, review_skill_state, reviewable_skills,
};
use eo_shell::core::memory::{
    consolidation, container_scope, dispatch, extraction, quiet_chats, skill_proposals, writes,
};
use eo_shell::core::store::{Announce, Outcome, Recorder, Store, Thrown};
use eo_shell::core::unported::{Deps, Table, is_undefined};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};

use super::common;

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

fn text(args: &[Value], index: usize) -> String {
    match arg(args, index) {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// One recorded call, made through the Rust.
fn call(
    deps: Deps<'_>,
    table: &Table,
    state: &mut Option<ReviewSkillState>,
    function: &str,
    args: &[Value],
    now: i64,
) -> Outcome<Value> {
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    let review = |state: &mut Option<ReviewSkillState>| -> Outcome<ReviewSkillState> {
        state
            .clone()
            .ok_or_else(|| Thrown("no review state".into()))
    };
    match function {
        "containerScopeOf" => container_scope::container_scope_of(deps, a(0)),
        "containerWorkFinishedAt" => container_scope::container_work_finished_at(deps, &t(0)),
        "containerOfScope" => container_scope::container_of_scope(deps, &t(0)),
        "memoryScopesFor" => dispatch::memory_scopes_for(deps, a(0), a(1)),
        "memoryReadScopes" => Ok(dispatch::memory_read_scopes(a(0))),
        "memoryTaskFor" => {
            dispatch::memory_task_for(deps, a(0), a(1), &t(2), a(3) == &Value::Bool(true))
        }
        "deliverMemory" => match dispatch::deliver_memory(deps, a(0))? {
            dispatch::Delivery::Delivered(delivered) => Ok(delivered),
            dispatch::Delivery::Selecting(selecting) => {
                // The side call, W7d's to make, answered from the table as the TypeScript's
                // callback was.
                let answer = table.call_side(selecting.request.clone());
                dispatch::deliver_selected(deps, a(0), selecting, answer)
            }
        },
        "runProduce" => extraction::run_produce(deps, a(0)),
        "proseWords" => extraction::prose_words(a(0), a(1)).map(|words| json!(words)),
        "extractionSkip" => extraction::extraction_skip(a(0), a(1), a(2), a(3)),
        "extractionEvent" => Ok(extraction::extraction_event(a(0))),
        "extractionItem" => extraction::extraction_item(a(0), args.get(1)),
        "reportedResult" => extraction::reported_result(a(0)),
        "extractionInput" => Ok(json!(extraction::extraction_input(a(0)))),
        "applyMemoryWrite" => writes::apply_memory_write(deps, a(0), a(1), args.get(2)),
        "reviewSkillState" => {
            let made = review_skill_state(a(0));
            let out = made.to_json();
            *state = Some(made);
            Ok(out)
        }
        "reviewableSkills" => reviewable_skills(deps, &review(state)?).map(Value::Array),
        "answerReviewSkillTool" => {
            let mut held = review(state)?;
            let given_now = args.get(2).cloned().unwrap_or_else(|| json!(now));
            let max = args
                .get(3)
                .and_then(Value::as_f64)
                .unwrap_or(DEFAULT_SKILL_MAX_BODY_CHARS);
            let answered = answer_review_skill_tool(deps, &mut held, &t(0), a(1), &given_now, max);
            *state = Some(held);
            answered
        }
        "commitHeldSkillWrites" => {
            let mut held = review(state)?;
            let answered = commit_held_skill_writes(deps, &mut held, a(0));
            *state = Some(held);
            answered
        }
        "skillScopeOf" => Ok(skill_proposals::skill_scope_of(a(0))),
        "coveringEntries" => Ok(skill_proposals::covering_entries(a(0), a(1))),
        "evidenceAgents" => skill_proposals::evidence_agents(deps, a(0)),
        "discardedSkillProposals" => skill_proposals::discarded_skill_proposals(deps, a(0)),
        "applySkillProposals" => skill_proposals::apply_skill_proposals(deps, a(0)),
        "quietChatReview" => quiet_chats::quiet_chat_review(deps, a(0)),
        "consecutiveFailures" => Ok(Value::Array(consolidation::consecutive_failures(a(0)))),
        "retryAt" => Ok(consolidation::retry_at(a(0))),
        "stuckNoticeOwed" => Ok(consolidation::stuck_notice_owed(a(0))),
        "stuckNoticeBody" => Ok(json!(consolidation::stuck_notice_body(a(0)))),
        "failedSinceSettled" => Ok(json!(consolidation::failed_since_settled(a(0)))),
        "consolidationDue" => consolidation::consolidation_due(deps, a(0)),
        "containerDoneDue" => Ok(json!(consolidation::container_done_due(a(0)))),
        other => panic!("memory has no function {other}"),
    }
}

/// The side call a delivery hands back, asked of the table as the TypeScript's callback was.
trait SideCall {
    fn call_side(&self, request: Value) -> Outcome<Value>;
}

impl SideCall for Table {
    fn call_side(&self, request: Value) -> Outcome<Value> {
        eo_shell::core::unported::Unported::call(self, "sideCall", vec![request])
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 32] = [
    "containerScopeOf",
    "containerWorkFinishedAt",
    "containerOfScope",
    "memoryScopesFor",
    "memoryReadScopes",
    "memoryTaskFor",
    "deliverMemory",
    "runProduce",
    "proseWords",
    "extractionSkip",
    "extractionEvent",
    "extractionItem",
    "reportedResult",
    "extractionInput",
    "applyMemoryWrite",
    "reviewSkillState",
    "reviewableSkills",
    "answerReviewSkillTool",
    "commitHeldSkillWrites",
    "skillScopeOf",
    "coveringEntries",
    "evidenceAgents",
    "discardedSkillProposals",
    "applySkillProposals",
    "quietChatReview",
    "consecutiveFailures",
    "retryAt",
    "stuckNoticeOwed",
    "stuckNoticeBody",
    "failedSinceSettled",
    "consolidationDue",
    "containerDoneDue",
];

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Every UUID inside a string, where it sits.
pub(super) fn uuids_in(text: &str) -> Vec<(usize, usize)> {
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

/// Every string a value holds, and every UUID inside one.
pub(super) fn strings(value: &Value, into: &mut HashSet<String>) {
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
/// walked in sorted order (as `tests/ported/store.rs` renames them).
pub(super) fn minted(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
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
pub(super) struct Pushed(pub(super) std::sync::Mutex<Vec<Value>>);

impl Pusher for Pushed {
    fn push(&self, channel: &str, payload: Value) {
        if let Ok(mut pushes) = self.0.lock() {
            pushes.push(json!({ "channel": channel, "payload": payload }));
        }
    }

    fn effect(&self, effect: Value) {
        panic!("a port announced {effect} as a ported write would, rather than on its bus")
    }

    fn ask(&self, question: &str, _: Value) -> eo_shell::ported::write::Asked {
        panic!("a port asked {question}")
    }

    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        panic!("a port handed {} back", request.channel)
    }
}

/// What a call answered, as the recording writes it: `returned`, `undefined` or `threw`.
pub(super) fn answered(out: &mut Map<String, Value>, answer: Outcome<Value>) {
    match answer {
        Ok(value) if is_undefined(&value) => {
            out.insert("undefined".into(), Value::Bool(true));
        }
        Ok(value) => {
            out.insert("returned".into(), value);
        }
        Err(Thrown(message)) => {
            out.insert("threw".into(), Value::String(message));
        }
    }
}

/// The recording's questions, as asked: `{ fn, args }`.
pub(super) fn questions(asked: &Value) -> Value {
    Value::Array(
        asked
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|one| json!({ "fn": one["fn"], "args": one["args"] }))
            .collect(),
    )
}

/// A store on a fresh migrated database holding a case's rows, with what it pushes kept.
pub(super) fn store_for(
    tables: &Value,
) -> (
    Store,
    Arc<Writer>,
    Arc<ManualClock>,
    Arc<Pushed>,
    Rc<Recorder>,
) {
    let connection = common::migrated();
    common::load(&connection, tables);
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
    (store, writer, clock, pushed, recorder)
}

#[test]
fn memory_does_what_the_typescript_memory_functions_do() {
    replay(None);
}

#[test]
fn memory_does_it_with_the_repo_answered_from_the_store() {
    let parity = super::repo_parity::Parity::new("ported-memory.json");
    replay(Some(&parity));
    parity.finish();
}

/// The recording replayed, its questions answered from its tables, or with `parity` by the repo's
/// ports from the rows (`repo_parity.rs`).
fn replay(parity: Option<&super::repo_parity::Parity>) {
    let recorded = common::fixture("ported-memory.json");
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
    let cases = recorded["cases"].as_array().expect("cases");
    let mut calls_made = 0;
    let mut called = BTreeSet::new();
    for case in cases {
        let what = case["what"].as_str().unwrap_or_default();
        let (store, _writer, clock, pushed, _recorder) = store_for(&case["tables"]);
        let case_parity = parity.map(|parity| parity.case(case));
        let mut state = None;
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for recorded_call in case["calls"].as_array().expect("calls") {
            strings(&recorded_call["args"], &mut known);
            let function = recorded_call["fn"].as_str().expect("fn");
            called.insert(function.to_owned());
            let now = recorded_call["now"].as_i64().expect("now");
            clock.set(now);
            let args = recorded_call["args"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let table = Table::new(
                recorded_call["asked"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            );
            let checked = case_parity
                .as_ref()
                .map(|case_parity| case_parity.checked(&store, &table));
            let unported: &dyn eo_shell::core::unported::Unported = match &checked {
                Some(checked) => checked,
                None => &table,
            };
            let answer = call(
                Deps::new(&store, unported),
                &table,
                &mut state,
                function,
                &args,
                now,
            );
            let mut mine = Map::new();
            answered(&mut mine, answer);
            mine.insert("asked".into(), Value::Array(table.asked()));
            mine.insert(
                "pushes".into(),
                Value::Array(std::mem::take(&mut *pushed.0.lock().expect("pushes"))),
            );
            if let Some(state) = &state {
                mine.insert("state".into(), state.to_json());
            }
            ours.push(Value::Object(mine));
            let mut recorded_out = Map::new();
            for key in ["returned", "undefined", "threw", "pushes", "state"] {
                if let Some(value) = recorded_call.get(key) {
                    recorded_out.insert(key.into(), value.clone());
                }
            }
            recorded_out.insert("asked".into(), questions(&recorded_call["asked"]));
            theirs.push(Value::Object(recorded_out));
            calls_made += 1;
        }
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let ours = minted(&Value::Array(ours), &known, &mut our_names);
        let theirs = minted(&Value::Array(theirs), &known, &mut their_names);
        for (index, (mine, recorded_call)) in ours
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs.as_array().expect("calls"))
            .enumerate()
        {
            assert_eq!(
                mine, recorded_call,
                "{what}, call {index} ({})",
                case["calls"][index]["fn"]
            );
        }
    }
    assert_eq!(
        called,
        FUNCTIONS.iter().map(|name| (*name).to_owned()).collect()
    );
    assert!(calls_made > 150, "a recording of {calls_made} calls");
}
