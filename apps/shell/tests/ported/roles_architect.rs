//! The architect's drafts (rust/eo-core/src/core/roles/architect.rs, pipeline_judgements.rs; rust/CORE.md W7c)
//! against what `roles/architect.ts`, `ipc/configCommands.ts`' judgements and
//! `connectors/sideEffects.ts` do, recorded function by function by
//! `apps/desktop/src/main/shell/ported.rolesArchitect.test.ts`.
//!
//! Replayed as `roles_assist_reply.rs` replays the assistant's room: each case's rows loaded into a
//! database built from the backend's own migrations; each call made through the Rust on the Rust
//! store with the clock stopped where the recording stopped it, the questions it asks of what is
//! not ported yet (the folded registry with the proposed actions, `activeProjectId` where
//! `validateDraft` calls it, `pipelineHasWebhookEntry`, `getWorkspace`) answered from the
//! recording's table; and held to what the TypeScript returned or threw and asked, and to every
//! table the TypeScript left — none of these functions writes. An argument naming an existing
//! step (`{ pipelineId, stepId }`) is read from `listStepsForPipeline` first, as the recording's
//! harness reads it, and a catalog given as `true` is `listModules(db, true)`.

use std::collections::{BTreeSet, HashMap, HashSet};

use eo_shell::core::roles::architect::{self, RenderDraftOptions, ValidateDraftOptions};
use eo_shell::core::roles::assist_output::{list_modules, list_steps_for_pipeline};
use eo_shell::core::roles::pipeline_judgements;
use eo_shell::core::store::{Outcome, Store};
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

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// The step `{ pipelineId, stepId }` names, as `listStepsForPipeline` reads it; `None` for `null`.
fn existing(store: &Store, given: &Value) -> Outcome<Option<Value>> {
    if given.is_null() {
        return Ok(None);
    }
    let pipeline = given["pipelineId"].as_str().unwrap_or_default();
    Ok(list_steps_for_pipeline(store, pipeline)?
        .into_iter()
        .find(|step| step["id"] == given["stepId"]))
}

/// One recorded call, made through the Rust.
fn call(deps: Deps<'_>, function: &str, args: &[Value]) -> Outcome<Value> {
    let store = deps.store;
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    match function {
        "validateDraft" => {
            let options = a(3);
            architect::validate_draft(
                deps,
                &t(0),
                a(1),
                list(a(2)),
                &ValidateDraftOptions {
                    actions: list(&options["actions"]),
                    unapproved_modules_as_present: options["unapprovedModulesAsPresent"]
                        == Value::Bool(true),
                },
            )
            .map(Value::Array)
        }
        "renderDraft" => {
            let options = a(2);
            let rendered = architect::render_draft(
                deps,
                &t(0),
                a(1),
                &RenderDraftOptions {
                    new_pipeline_name: options["newPipelineName"].as_str().map(str::to_owned),
                    unapproved_modules_as_present: options["unapprovedModulesAsPresent"]
                        == Value::Bool(true),
                },
            )?;
            Ok(match rendered {
                Ok(body) => json!({ "ok": true, "body": body }),
                Err(reason) => json!({ "ok": false, "reason": reason }),
            })
        }
        "withoutDraftSettings" => Ok(architect::without_draft_settings(a(0))),
        "settledStepSettings" => {
            let was = existing(store, a(1))?;
            architect::settled_step_settings(a(0), was.as_ref())
        }
        "publishedStepInputs" => {
            let catalog = if a(2) == &Value::Bool(true) {
                list_modules(store)?
            } else {
                list(a(2)).to_vec()
            };
            architect::published_step_inputs(a(0), a(1), &catalog, list(a(3)))
        }
        "draftStepResults" => architect::draft_step_results(a(0), list(a(1)), a(2)),
        "draftStepBrief" => {
            let was = existing(store, a(1))?;
            architect::draft_step_brief(a(0), was.as_ref())
        }
        "settledTraversalLimit" => Ok(architect::settled_traversal_limit(a(0), args.get(1))),
        "toDomainSteps" => {
            let mut steps = HashMap::new();
            if let Some(from) = a(2).as_str() {
                for step in list_steps_for_pipeline(store, from)? {
                    steps.insert(step["id"].as_str().unwrap_or_default().to_owned(), step);
                }
            }
            let binder = if a(3) == &Value::Bool(true) {
                Some(architect::draft_agent_binder(store, &t(0))?)
            } else {
                None
            };
            architect::to_domain_steps(&t(0), a(1), &steps, &|kind, agent| match &binder {
                Some(binder) => binder.agent_for(kind, agent),
                None => Ok(Value::Null),
            })
            .map(Value::Array)
        }
        "toDomainRoutes" => Ok(Value::Array(architect::to_domain_routes(
            &t(0),
            list(&a(1)["routes"]),
        ))),
        "draftAgentBinder" => {
            let binder = architect::draft_agent_binder(store, &t(0))?;
            let mut bound = Vec::new();
            for step in list(a(1)) {
                bound.push(binder.agent_for(step.get("type"), step.get("agent"))?);
            }
            Ok(Value::Array(bound))
        }
        "traversalLimitProblems" => Ok(Value::Array(
            pipeline_judgements::traversal_limit_problems(list(a(0))),
        )),
        "stepAgentsForPipeline" => {
            let (agents, project_id) = pipeline_judgements::step_agents_for_pipeline(store, &t(0))?;
            Ok(json!({ "agents": agents, "projectId": project_id }))
        }
        "itemTypesJudged" => {
            let types = pipeline_judgements::item_types_judged(store, &t(0))?;
            Ok(types["$map"].clone())
        }
        "sideEffectingServersByStep" => {
            pipeline_judgements::side_effecting_servers_by_step(store, list(a(0)))
        }
        other => panic!("the architect has no function {other}"),
    }
}

/// Every function `call` makes, which must be every function the recording names.
const FUNCTIONS: [&str; 15] = [
    "validateDraft",
    "renderDraft",
    "withoutDraftSettings",
    "settledStepSettings",
    "publishedStepInputs",
    "draftStepResults",
    "draftStepBrief",
    "settledTraversalLimit",
    "toDomainSteps",
    "toDomainRoutes",
    "draftAgentBinder",
    "traversalLimitProblems",
    "stepAgentsForPipeline",
    "itemTypesJudged",
    "sideEffectingServersByStep",
];

#[test]
fn the_architect_s_drafts_are_judged_and_rendered_as_the_typescript_does() {
    replay(None);
}

#[test]
fn the_architect_s_drafts_do_it_with_the_repo_answered_from_the_store() {
    let parity = super::repo_parity::Parity::new("ported-roles-architect.json");
    replay(Some(&parity));
    parity.finish();
}

/// The recording replayed, its questions answered from its tables, or with `parity` by the repo's
/// ports from the rows (`repo_parity.rs`).
fn replay(parity: Option<&super::repo_parity::Parity>) {
    let recorded = common::fixture("ported-roles-architect.json");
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
        let (store, writer, clock, _pushed, _recorder) = store_for(&case["tables"]);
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
            let mut mine = Map::new();
            answered(&mut mine, answer);
            mine.insert("asked".into(), Value::Array(table.asked()));
            ours.push(Value::Object(mine));
            let mut recorded_out = Map::new();
            for key in ["returned", "undefined", "threw"] {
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
    assert!(calls_made > 80, "a recording of {calls_made} calls");
    assert!(
        questions_asked > 120,
        "a recording of {questions_asked} questions"
    );
}
