//! W7c's trials (rust/eo-core/src/core/trials) against what the TypeScript's `trials/` functions do, recorded
//! function by function by `apps/desktop/src/main/shell/ported.trials.test.ts`.
//!
//! As `tests/ported/memory.rs`: each call is made through the Rust on the case's rows with the
//! clock stopped, the questions it asks of functions not yet ported (and the engine's nudge)
//! answered from the recording's table, and must return or throw what the TypeScript did and ask
//! the same questions in the same order. Here it also posts comments through W7a's store: what
//! they announce must be what the TypeScript's announced, whole, and the comment rows the case
//! leaves must be the TypeScript's, byte for byte.

use std::collections::{BTreeSet, HashSet};

use eo_shell::core::store::{Fired, Outcome, Thrown};
use eo_shell::core::trials::{modules, on_behalf, step_modes, trial_loop};
use eo_shell::core::unported::{Deps, Table};
use serde_json::{Map, Value, json};

use super::common;
use super::memory::{answered, minted, questions, store_for, strings};

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

fn text(args: &[Value], index: usize) -> String {
    match arg(args, index) {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The loop's listeners and functions answer nothing: `undefined`.
fn nothing(done: Outcome<()>) -> Outcome<Value> {
    done.map(|()| eo_js::undefined_value())
}

/// One recorded call, made through the Rust.
fn call(deps: Deps<'_>, function: &str, args: &[Value]) -> Outcome<Value> {
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    match function {
        "trialStepMode" => step_modes::trial_step_mode(deps, a(0), args.get(1)),
        "stepScopeFor" => step_modes::step_scope_for(deps, a(0), args.get(1)),
        "onYourBehalfNote" => Ok(json!(on_behalf::on_your_behalf_note(&t(0)))),
        "withOnYourBehalfNote" => Ok(json!(on_behalf::with_on_your_behalf_note(&t(0), &t(1)))),
        "standInBody" => Ok(json!(on_behalf::stand_in_body(a(0), &t(1), &t(2)))),
        "actingAgentFor" => on_behalf::acting_agent_for(deps, args.first()),
        "trialModuleFor" => modules::trial_module_for(deps, &t(0), a(1)),
        "moduleShownFor" => Ok(modules::module_shown_for(a(0))),
        "moduleCodeDigest" => modules::module_code_digest(deps, &t(0)).map(Value::String),
        "onTransitionApplied" => nothing(trial_loop::on_transition_applied(deps, a(0))),
        "onCommentPosted" => nothing(trial_loop::on_comment_posted(deps, a(0), a(1))),
        "wakeOnFiling" => nothing(trial_loop::wake_on_filing(deps, &t(0))),
        "startTrialRound" => trial_loop::start_trial_round(deps, a(0), args.get(1)),
        "agentStopAnswerRefusal" => trial_loop::agent_stop_answer_refusal(deps, args.first()),
        // The recorded loop was given no attachment storage, so it cannot discard here.
        "answerTrialStop" => {
            trial_loop::answer_trial_stop(deps, false, a(0)).and_then(|discard| match discard {
                None => Ok(eo_js::undefined_value()),
                Some(asked) => Err(Thrown(format!(
                    "a discard of {:?} was asked",
                    asked.trial_pipeline_id
                ))),
            })
        }
        other => panic!("the trials have no function {other}"),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 15] = [
    "trialStepMode",
    "stepScopeFor",
    "onYourBehalfNote",
    "withOnYourBehalfNote",
    "standInBody",
    "actingAgentFor",
    "trialModuleFor",
    "moduleShownFor",
    "moduleCodeDigest",
    "onTransitionApplied",
    "onCommentPosted",
    "wakeOnFiling",
    "startTrialRound",
    "agentStopAnswerRefusal",
    "answerTrialStop",
];

#[test]
fn the_trials_do_what_the_typescript_trial_functions_do() {
    replay(None);
}

#[test]
fn the_trials_do_it_with_the_repo_answered_from_the_store() {
    let parity = super::repo_parity::Parity::new("ported-trials.json");
    replay(Some(&parity));
    parity.finish();
}

/// The recording replayed, its questions answered from its tables, or with `parity` by the repo's
/// ports from the rows (`repo_parity.rs`).
fn replay(parity: Option<&super::repo_parity::Parity>) {
    let recorded = common::fixture("ported-trials.json");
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
    let written: Vec<String> = recorded["written"]
        .as_array()
        .expect("written")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut calls_made = 0;
    let mut called = BTreeSet::new();
    for case in recorded["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let (store, writer, clock, pushed, recorder) = store_for(&case["tables"]);
        let case_parity = parity.map(|parity| parity.case(case));
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for recorded_call in case["calls"].as_array().expect("calls") {
            strings(&recorded_call["args"], &mut known);
            let function = recorded_call["fn"].as_str().expect("fn");
            called.insert(function.to_owned());
            clock.set(recorded_call["now"].as_i64().expect("now"));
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
            let answer = call(Deps::new(&store, unported), function, &args);
            let mut mine = Map::new();
            answered(&mut mine, answer);
            mine.insert("asked".into(), Value::Array(table.asked()));
            mine.insert(
                "fired".into(),
                Value::Array(recorder.take().iter().map(Fired::recorded).collect()),
            );
            assert!(
                pushed.0.lock().expect("pushes").is_empty(),
                "{what}: the trials push nothing"
            );
            ours.push(Value::Object(mine));
            let mut recorded_out = Map::new();
            for key in ["returned", "undefined", "threw", "fired"] {
                if let Some(value) = recorded_call.get(key) {
                    recorded_out.insert(key.into(), value.clone());
                }
            }
            recorded_out.insert("asked".into(), questions(&recorded_call["asked"]));
            theirs.push(Value::Object(recorded_out));
            calls_made += 1;
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &written)))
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
        for table in &written {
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
