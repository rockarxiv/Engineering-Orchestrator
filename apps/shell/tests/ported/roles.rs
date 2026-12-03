//! The roles (rust/eo-core/src/core/roles, rust/CORE.md W7c) against what the TypeScript's `roles/` functions
//! do, recorded function by function by `apps/desktop/src/main/shell/ported.roles.test.ts`.
//!
//! As W7a's store is replayed (`store.rs`): each case's rows are loaded into a database built from
//! the backend's own migrations; each call is made through the Rust roles on the Rust store, with
//! the clock stopped where the recording stopped it, and must return or throw what the TypeScript
//! did, announce what it announced and push what it pushed; and the case must leave every table
//! exactly as the TypeScript left it, byte for byte in every stored column. A call that names an
//! item (or a run) reads it with the store first, as the recording's harness reads it with
//! `getItem` (`getRun`). Ids either side minted are renamed by order of first appearance.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::roles::{
    answers, feature, guards, intake, interpretation, item_dependencies, pipeline_read, posters,
    prompts, proposal, reads, review_verdict, spec_issues,
};
use eo_shell::core::store::{Announce, Outcome, Recorder, Store, Thrown, comments, runs};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};

use super::common;

/// What a call answered: a value, `undefined`, or what it threw.
type Answered = Outcome<Option<Value>>;

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

fn text(args: &[Value], index: usize) -> String {
    match arg(args, index) {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// `getItem(db, id)`, or the harness's own throw.
fn item(store: &Store, id: &str) -> Outcome<Value> {
    reads::get_item(store, id)?.ok_or_else(|| Thrown(format!("no item {id}")))
}

/// `packMeaningInForce` answered from the table the recording made of the registry's answers; a
/// question the table does not hold is one the TypeScript never asked.
fn meanings(table: &Value) -> impl Fn(&Value, Option<&str>, &str) -> Outcome<bool> + use<> {
    let table = table.as_array().cloned().unwrap_or_default();
    move |item, role, action| {
        let id = item.get("id").and_then(Value::as_str);
        table
            .iter()
            .find(|row| {
                row[0].as_str() == id && row[1].as_str() == role && row[2].as_str() == Some(action)
            })
            .and_then(|row| row[3].as_bool())
            .ok_or_else(|| {
                Thrown(format!(
                    "the registry was not asked about {id:?}, {role:?}, {action}"
                ))
            })
    }
}

/// One recorded call, made through the roles.
fn call(store: &Store, function: &str, args: &[Value]) -> Answered {
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    let list = |values: Outcome<Vec<Value>>| values.map(|values| Some(Value::Array(values)));
    let nullable =
        |value: Outcome<Option<Value>>| value.map(|value| Some(value.unwrap_or(Value::Null)));
    let none = |done: Outcome<()>| done.map(|()| None);
    match function {
        "answersSinceLastAsk" => list(answers::answers_since_last_ask(store, &t(0))),
        "answersInThread" => list(answers::answers_in_thread(store, &t(0))),
        "newestAnswerToLastAsk" => nullable(answers::newest_answer_to_last_ask(store, &t(0))),
        "answerToLastAsk" => nullable(answers::answer_to_last_ask(store, &t(0))),
        "postImplementHandoff" => none(
            item(store, &t(0))
                .and_then(|item| posters::post_implement_handoff(store, &item, &t(1), &t(2), a(3))),
        ),
        "postClarificationNote" => {
            none(item(store, &t(0)).and_then(|item| {
                posters::post_clarification_note(store, &item, &t(1), &t(2), a(3))
            }))
        }
        "postMentionReply" => none(
            item(store, &t(0))
                .and_then(|item| posters::post_mention_reply(store, &item, &t(1), &t(2), a(3))),
        ),
        "postClarificationQuestions" => none(item(store, &t(0)).and_then(|item| {
            posters::post_clarification_questions(store, &item, &t(1), &t(2), a(3))
        })),
        "unansweredQuestions" => list(posters::unanswered_questions(store, &t(0))),
        "pendingInterpretation" => nullable(item(store, &t(0)).and_then(|item| {
            let run =
                runs::get_run(store, &t(1))?.ok_or_else(|| Thrown(format!("no run {}", t(1))))?;
            interpretation::pending_interpretation(store, &item, &run, a(2) == &Value::Bool(true))
        })),
        "interpretationsOn" => {
            interpretation::interpretations_on(store, &t(0)).map(|state| Some(state.to_json()))
        }
        "awaitsTheStep" => {
            let state = interpretation::InterpretationsOn::from_json(a(1));
            let pending = Some(a(2)).filter(|pending| !pending.is_null());
            Ok(Some(Value::Bool(interpretation::awaits_the_step(
                a(0),
                &state,
                pending,
            ))))
        }
        "postInterpretation" => none(item(store, &t(0)).and_then(|item| {
            interpretation::post_interpretation(store, &item, &t(1), &t(2), a(3))
        })),
        "postReviewFeedback" => none(item(store, &t(0)).and_then(|item| {
            review_verdict::post_review_feedback(store, &item, &t(1), &t(2), a(3))
        })),
        "refuseIfUntouchable" => item(store, &t(0)).and_then(|item| {
            guards::refuse_if_untouchable(store, &item, &t(1))
                .map(|refusal| Some(refusal.map_or(Value::Null, Value::String)))
        }),
        "postIntakeSummary" => none(
            item(store, &t(0))
                .and_then(|item| intake::post_intake_summary(store, &item, &t(1), &t(2), a(3))),
        ),
        "specIssues" => list(spec_issues::spec_issues(a(0), Some(a(1)))),
        "postRefineProposal" => none(
            item(store, &t(0))
                .and_then(|item| proposal::post_refine_proposal(store, &item, &t(1), &t(2), a(3))),
        ),
        "isProposal" => {
            let meaning = meanings(a(1));
            comments::get_comment(store, &t(0))?
                .ok_or_else(|| Thrown(format!("no comment {}", t(0))))
                .and_then(|comment| proposal::is_proposal(store, &meaning, &comment))
                .map(|answer| Some(Value::Bool(answer)))
        }
        "latestProposal" => {
            let meaning = meanings(a(1));
            nullable(proposal::latest_proposal(store, &meaning, &t(0)))
        }
        "featureProgress" => feature::feature_progress(store, &t(0)).map(Some),
        "featureIsDone" => Ok(Some(Value::Bool(feature::feature_is_done(a(0))))),
        "pipelineReadToolOf" => nullable(pipeline_read::pipeline_read_tool_of(&t(0))),
        "adminToolOf" => pipeline_read::admin_tool_of(&t(0)).map(Some),
        "asksForDependencyChange" => Ok(Some(Value::Bool(
            item_dependencies::asks_for_dependency_change(a(0)),
        ))),
        "gateStepName" => item_dependencies::gate_step_name(store, a(0)).map(Some),
        "waitableSteps" => item_dependencies::waitable_steps(store, a(0)).map(Some),
        "judgeGate" => item_dependencies::judge_gate(store, a(0), a(1)).map(Some),
        "promptHash" => Ok(Some(Value::String(prompts::prompt_hash(&t(0))))),
        "conversationTurnOptions" => prompts::conversation_turn_options(a(0)).map(Some),
        other => panic!("the roles have no function {other}"),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 30] = [
    "answersSinceLastAsk",
    "answersInThread",
    "newestAnswerToLastAsk",
    "answerToLastAsk",
    "postImplementHandoff",
    "postClarificationNote",
    "postMentionReply",
    "postClarificationQuestions",
    "unansweredQuestions",
    "pendingInterpretation",
    "interpretationsOn",
    "awaitsTheStep",
    "postInterpretation",
    "postReviewFeedback",
    "refuseIfUntouchable",
    "promptHash",
    "conversationTurnOptions",
    "postIntakeSummary",
    "specIssues",
    "postRefineProposal",
    "isProposal",
    "latestProposal",
    "featureProgress",
    "featureIsDone",
    "pipelineReadToolOf",
    "adminToolOf",
    "asksForDependencyChange",
    "gateStepName",
    "waitableSteps",
    "judgeGate",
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
fn the_roles_do_what_the_typescript_roles_do() {
    let recorded = common::fixture("ported-roles.json");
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
        let replica = case.get("replica") == Some(&Value::Bool(true));
        let store = Store::new(
            Arc::clone(&writer),
            Rc::clone(&recorder) as Rc<dyn Announce>,
        )
        .with_replicas(Rc::new(move |_| replica));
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
