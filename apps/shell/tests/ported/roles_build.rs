//! A module's scenario chat and its change card (rust/eo-core/src/core/roles/scenario.rs, module_change.rs,
//! architect.rs; rust/CORE.md W7c) against what `roles/scenario.ts`, `roles/moduleChange.ts` and
//! `roles/architect.ts` do, recorded function by function by
//! `apps/desktop/src/main/shell/ported.rolesBuild.test.ts`.
//!
//! Replayed as `roles_assist.rs` replays the assistant's room, with the questions of
//! `tests/ported/trials.rs`: each case's rows loaded into a database built from the backend's own
//! migrations; each call made through the Rust on the Rust store with the clock stopped where the
//! recording stopped it, the questions it asks of what is not ported yet (the staging area, the
//! module catalog's writes and `applyModuleChange`'s transaction) answered from the recording's
//! table; and held to what the TypeScript returned or threw, asked, announced and pushed, and to
//! every table the TypeScript left. An argument that names an item, a comment or a module by id is
//! read first, as the recording's harness reads it. Ids either side minted are renamed by order of
//! first appearance.

use std::collections::{BTreeSet, HashSet};

use eo_shell::core::roles::module_change::{self, ChangeCases};
use eo_shell::core::roles::{architect, module_reads, scenario};
use eo_shell::core::store::{Fired, Outcome, Store, Thrown, comments};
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

/// The item a call names: read by id as `getItem` reads it (or the harness's throw), else the
/// object it was handed.
fn item(store: &Store, given: &Value) -> Outcome<Value> {
    match given {
        Value::String(id) => module_reads_item(store, id),
        other => Ok(other.clone()),
    }
}

fn module_reads_item(store: &Store, id: &str) -> Outcome<Value> {
    eo_shell::core::roles::reads::get_item(store, id)?
        .ok_or_else(|| Thrown(format!("no item {id}")))
}

/// The comment a call names, read by id as `getComment` reads it.
fn comment(store: &Store, given: &Value) -> Outcome<Value> {
    match given {
        Value::String(id) => {
            comments::get_comment(store, id)?.ok_or_else(|| Thrown(format!("no comment {id}")))
        }
        other => Ok(other.clone()),
    }
}

/// The module a call names: `null` is `undefined`, an id is read as `getModule` reads it.
fn module(store: &Store, given: &Value) -> Outcome<Option<Value>> {
    match given {
        Value::Null => Ok(None),
        Value::String(id) => module_reads::get_module(store, id)?
            .map(Some)
            .ok_or_else(|| Thrown(format!("no module {id}"))),
        other => Ok(Some(other.clone())),
    }
}

fn nullable(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::String)
}

fn undefined(done: Outcome<()>) -> Outcome<Value> {
    done.map(|()| eo_js::undefined_value())
}

/// One recorded call, made through the Rust.
fn call(deps: Deps<'_>, function: &str, args: &[Value]) -> Outcome<Value> {
    let store = deps.store;
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    let required = |given: &Value| -> Outcome<Value> {
        module(store, given)?.ok_or_else(|| Thrown("no module".into()))
    };
    match function {
        "scenarioModuleIdOf" => item(store, a(0))
            .map(|conversation| nullable(scenario::scenario_module_id_of(&conversation))),
        "scenarioModule" => scenario::scenario_module(store, &t(0)),
        "openScenarioConversation" => {
            scenario::open_scenario_conversation(store, &required(a(0))?, Some(a(1)))
        }
        "liveScenarioConversation" => scenario::live_scenario_conversation(store, &t(0))
            .map(|found| found.unwrap_or_else(eo_js::undefined_value)),
        "openScenarioRoom" => scenario::open_scenario_room(store, &required(a(0))?, Some(a(1))),
        "clearScenarioRoom" => scenario::clear_scenario_room(store, &required(a(0))?, Some(a(1))),
        "numberedCode" => Ok(json!(scenario::numbered_code(&t(0)))),
        "scenarioTaskAppendix" => {
            scenario::scenario_task_appendix(store, &item(store, a(0))?).map(Value::String)
        }
        "isScenarioChangeCard" => {
            scenario::is_scenario_change_card(store, &comment(store, a(0))?).map(Value::Bool)
        }
        "scenarioTurnOn" => scenario::scenario_turn_on(store, &t(0), &t(1)).map(Value::Bool),
        "scenarioModuleWriteRefusal" => {
            scenario::scenario_module_write_refusal(store, &t(0), a(1)).map(nullable)
        }
        "scenarioResultProblem" => {
            scenario::scenario_result_problem(store, &item(store, a(0))?, a(1)).map(nullable)
        }
        "recordScenarioApprovalWithdrawal" => undefined(
            scenario::record_scenario_approval_withdrawal(store, &t(0), a(1), a(2)),
        ),
        "moduleWritesIn" => Ok(json!(scenario::module_writes_in(
            a(0).as_array().map(Vec::as_slice).unwrap_or_default()
        ))),
        "postScenarioReply" => undefined(scenario::post_scenario_reply(
            deps,
            &item(store, a(0))?,
            &t(1),
            &t(2),
            a(3),
        )),
        "scenarioApprovalWithdrawn" => Ok(scenario::scenario_approval_withdrawn(
            &item(store, a(0))?,
            &comment(store, a(1))?,
        )
        .unwrap_or(Value::Null)),
        "scenarioChangeFor" => scenario::scenario_change_for(deps, &item(store, a(0))?, &t(1))
            .map(|found| found.unwrap_or(Value::Null)),
        "applyScenarioChange" => scenario::apply_scenario_change(deps, &item(store, a(0))?, &t(1)),
        "canonical" => Ok(json!(module_change::canonical(a(0), args.len() > 1))),
        "sameManifest" => Ok(Value::Bool(module_change::same_manifest(a(0), a(1)))),
        "changeBaseOf" => Ok(module_change::change_base_of(a(0))),
        "renderCodeDiff" => Ok(json!(module_change::render_code_diff(&t(0), &t(1)))),
        "renderManifestDiff" => Ok(json!(module_change::render_manifest_diff(a(0), a(1)))),
        "drawModuleChange" => module_change::draw_module_change(
            deps,
            module(store, a(0))?.as_ref(),
            a(1),
            &ChangeCases::of(args.get(2)),
        ),
        "applyModuleChange" => module_change::apply_module_change(
            deps,
            &required(a(0))?,
            a(1),
            args.get(2),
            &ChangeCases::of(args.get(3)),
        ),
        "appliedChangeNote" => Ok(json!(module_change::applied_change_note(a(0)))),
        "architectAgent" => {
            architect::architect_agent(store).map(|agent| agent.unwrap_or(Value::Null))
        }
        "itemCounts" => architect::item_counts(store),
        "holdingPhrase" => Ok(json!(architect::holding_phrase(a(0), &t(1)))),
        other => panic!("the scenario chat has no function {other}"),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 29] = [
    "scenarioModuleIdOf",
    "scenarioModule",
    "openScenarioConversation",
    "liveScenarioConversation",
    "openScenarioRoom",
    "clearScenarioRoom",
    "numberedCode",
    "scenarioTaskAppendix",
    "isScenarioChangeCard",
    "scenarioTurnOn",
    "scenarioModuleWriteRefusal",
    "scenarioResultProblem",
    "recordScenarioApprovalWithdrawal",
    "moduleWritesIn",
    "postScenarioReply",
    "scenarioApprovalWithdrawn",
    "scenarioChangeFor",
    "applyScenarioChange",
    "canonical",
    "sameManifest",
    "changeBaseOf",
    "renderCodeDiff",
    "renderManifestDiff",
    "drawModuleChange",
    "applyModuleChange",
    "appliedChangeNote",
    "architectAgent",
    "itemCounts",
    "holdingPhrase",
];

#[test]
fn the_scenario_chat_and_its_change_card_do_what_the_typescript_roles_do() {
    replay(None);
}

#[test]
fn the_scenario_chat_does_it_with_the_repo_answered_from_the_store() {
    let parity = super::repo_parity::Parity::new("ported-roles-build.json");
    replay(Some(&parity));
    parity.finish();
}

/// The recording replayed, its questions answered from its tables, or with `parity` by the repo's
/// ports from the rows (`repo_parity.rs`).
fn replay(parity: Option<&super::repo_parity::Parity>) {
    let recorded = common::fixture("ported-roles-build.json");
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
    let mut questions_asked = 0;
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
            let asked = recorded_call["asked"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            questions_asked += asked.len();
            let table = Table::new(asked);
            let checked = case_parity
                .as_ref()
                .map(|case_parity| case_parity.checked(&store, &table));
            let unported: &dyn eo_shell::core::unported::Unported = match &checked {
                Some(checked) => checked,
                None => &table,
            };
            let answer = call(Deps::new(&store, unported), function, &args);
            let fired = recorder.take();
            let mut mine = Map::new();
            answered(&mut mine, answer);
            mine.insert("asked".into(), Value::Array(table.asked()));
            mine.insert(
                "fired".into(),
                Value::Array(fired.iter().map(Fired::recorded).collect()),
            );
            mine.insert(
                "effects".into(),
                Value::Array(
                    fired
                        .iter()
                        .filter_map(Fired::announcement)
                        .map(|announcement| announcement.to_effect())
                        .collect(),
                ),
            );
            mine.insert(
                "pushes".into(),
                Value::Array(std::mem::take(&mut *pushed.0.lock().expect("pushes"))),
            );
            ours.push(Value::Object(mine));
            let mut recorded_out = Map::new();
            for key in [
                "returned",
                "undefined",
                "threw",
                "fired",
                "effects",
                "pushes",
            ] {
                if let Some(value) = recorded_call.get(key) {
                    recorded_out.insert(key.into(), value.clone());
                }
            }
            recorded_out.insert("asked".into(), questions(&recorded_call["asked"]));
            theirs.push(Value::Object(recorded_out));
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
    assert!(calls_made > 150, "a recording of {calls_made} calls");
    assert!(
        questions_asked > 40,
        "a recording of {questions_asked} questions"
    );
}
