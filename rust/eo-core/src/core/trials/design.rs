//! Approving a design and running its rounds (`trials/design.ts`, `trials/designCard.ts`'s reads,
//! `trials/stepModes.ts`'s `saveTrialPlan`; EO-587, EO-833; W8 C8b).
//!
//! The person plans a test with the assistant, and its reply is a design card: a draft with a
//! trial plan. Approving it makes the trial ([`super::making`]), records the design on it, and
//! starts the first round — the test items filed as trial items and the trial's plan extended to
//! say what each mocked step reports for them and where each must end — in one transaction, any
//! refusal taking all of it back. Nothing is published.
//!
//! The same work, done and taken back, is how the supervisor asks whether a turn's trial could be
//! made while the turn is still open (`proposedTrialProblem`), so the two cannot disagree.
//!
//! The test-fix loop's next step (`continueTrialLoop`) is here for a turn that posted no single
//! draft card or in a chat testing nothing, where it does nothing; a revised draft under test is
//! still the TypeScript's (`classifyDesignChange` and the apply), and is refused loudly here.

use serde_json::{Map, Value, json};

use super::making::{Created, TrialStart, create_trial_from_draft, create_trial_from_read};
use crate::core::repo::trials as trials_repo;
use crate::core::roles::assist_output::ASSIST_OUTPUT;
use crate::core::roles::conversation_thread::{output_of, thread_of};
use crate::core::store::{Outcome, Store, Thrown, comments};
use crate::core::unported::{Deps, Unported};

fn s(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

// ── The design card's reads (`designCard.ts`) ───────────────────────

/// `LiveTrial`: a trial and the design approved for it.
pub struct LiveTrial {
    pub trial: Value,
    pub design: Value,
}

/// `liveTrialOf(db, conversationId)`: the newest trial of the conversation with a design.
pub fn live_trial_of(store: &Store, conversation_id: &str) -> Outcome<Option<LiveTrial>> {
    let trials = store.read(|connection| {
        trials_repo::list_trial_pipelines_for_conversation(connection, conversation_id)
    })?;
    for trial in trials.into_iter().rev() {
        let design = store
            .read(|connection| trials_repo::read_trial_design(connection, &s(&trial["id"])))?;
        if let Some(design) = design {
            return Ok(Some(LiveTrial { trial, design }));
        }
    }
    Ok(None)
}

/// `trialOfDesignCard(db, conversationId, commentId)`.
pub fn trial_of_design_card(
    store: &Store,
    conversation_id: &str,
    comment_id: &str,
) -> Outcome<Option<LiveTrial>> {
    let trials = store.read(|connection| {
        trials_repo::list_trial_pipelines_for_conversation(connection, conversation_id)
    })?;
    for trial in trials {
        let design = store
            .read(|connection| trials_repo::read_trial_design(connection, &s(&trial["id"])))?;
        if let Some(design) = design.filter(|design| design["commentId"] == comment_id) {
            return Ok(Some(LiveTrial { trial, design }));
        }
    }
    Ok(None)
}

/// `designPlanOf(db, conversation, comment, output)`.
fn design_plan_of(
    store: &Store,
    conversation: &Value,
    comment: &Value,
    output: &Value,
) -> Outcome<Option<Value>> {
    if !output["trial"].is_null() {
        return Ok(Some(output["trial"].clone()));
    }
    let conversation_id = s(&conversation["id"]);
    if let Some(own) = trial_of_design_card(store, &conversation_id, &s(&comment["id"]))? {
        return Ok(Some(own.design["plan"].clone()));
    }
    let live = live_trial_of(store, &conversation_id)?;
    Ok(live
        .filter(|live| {
            comment["createdAt"].as_f64().unwrap_or(0.0)
                >= live.trial["trialAt"].as_f64().unwrap_or(f64::MAX)
        })
        .map(|live| live.design["plan"].clone()))
}

/// `copiesOf(design)`: the draft copies a design's trial runs, by the module each copies.
pub fn copies_of(design: &Value) -> Value {
    let copies: Map<String, Value> = design["moduleIds"]
        .as_object()
        .map(|ids| {
            ids.iter()
                .filter(|(named, runs)| runs.as_str() != Some(named.as_str()))
                .map(|(named, runs)| (named.clone(), runs.clone()))
                .collect()
        })
        .unwrap_or_default();
    Value::Object(copies)
}

/// A design card's draft, plan and its turn's output (`designOfCard`).
pub struct Shown {
    pub draft: Value,
    pub plan: Value,
    pub output: Value,
}

/// `designOfCard(db, conversation, comment)`: `None` for a comment that is not a design card.
pub fn design_of_card(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
) -> Outcome<Option<Shown>> {
    let conversation_id = s(&conversation["id"]);
    let thread = thread_of(deps.store, &conversation_id, None)?;
    let slot = crate::core::roles::assist_drafts::assist_draft_slot(
        deps,
        &conversation_id,
        comment,
        Some(&thread),
    )?;
    let Some(slot) = slot else {
        return Ok(None);
    };
    let run_id = comment["runId"].as_str().map(str::to_owned);
    let output = output_of(deps.store, run_id.as_deref(), ASSIST_OUTPUT, Some(&thread))?
        .unwrap_or_else(|| slot["output"].clone());
    let plan = design_plan_of(deps.store, conversation, comment, &output)?;
    Ok(plan.map(|plan| Shown {
        draft: slot["draft"].clone(),
        plan,
        output,
    }))
}

/// `designCardView(db, conversation, comment, read, trialProblem)` (EO-587): what a design card
/// shows of its trial — `assist:draft`'s `trial` — or `None` for a draft card that is not one.
/// `read` is the graph that read answered with; `trial_problem` says why Approve design would be
/// refused now (EO-833).
pub fn design_card_view(
    deps: Deps<'_>,
    conversation: &Value,
    comment: &Value,
    read: &Value,
    trial_problem: &dyn Fn(&DesignToMake) -> Outcome<Option<String>>,
) -> Outcome<Option<Value>> {
    let store = deps.store;
    let Some(Shown { draft, plan, .. }) = design_of_card(deps, conversation, comment)? else {
        return Ok(None);
    };
    let draft_steps = draft["steps"].as_array().cloned().unwrap_or_default();
    let plan_items = plan["items"].as_array().cloned().unwrap_or_default();
    let step_name = |id: &Value| -> Value {
        draft_steps
            .iter()
            .find(|step| step["id"] == *id)
            .map_or_else(|| id.clone(), |step| step["name"].clone())
    };
    let title_of = |key: &Value| -> Value {
        plan_items
            .iter()
            .find(|item| item["key"] == *key)
            .map_or_else(|| key.clone(), |item| item["title"].clone())
    };

    let conversation_id = s(&conversation["id"]);
    let own = trial_of_design_card(store, &conversation_id, &s(&comment["id"]))?;
    let live = live_trial_of(store, &conversation_id)?;
    let approved_here =
        matches!((&own, &live), (Some(own), Some(live)) if own.trial["id"] == live.trial["id"]);
    let under_test = live.filter(|live| {
        !approved_here
            && comment["createdAt"].as_f64().unwrap_or(0.0)
                >= live.trial["trialAt"].as_f64().unwrap_or(f64::MAX)
    });

    let carried = under_test
        .as_ref()
        .map_or_else(|| json!({}), |under_test| copies_of(&under_test.design));
    let granted = |module_id: &Value| -> Outcome<Value> {
        if let Some(own) = &own {
            return Ok(own.design["moduleIds"]
                .get(s(module_id))
                .cloned()
                .unwrap_or_else(|| module_id.clone()));
        }
        let choice = super::modules::trial_module_for(deps, &s(module_id), &carried)?;
        Ok(super::modules::module_shown_for(&choice))
    };
    let mut steps = Vec::new();
    for step in read["steps"].as_array().into_iter().flatten() {
        if step["type"] == "module" && !step["entryAction"].is_null() {
            let mut step = step.clone();
            step["entryAction"] = granted(&step["entryAction"])?;
            steps.push(step);
        } else {
            steps.push(step.clone());
        }
    }
    let reach = if read["problem"].is_null() && !steps.is_empty() {
        outside_reach_of(store, read, &steps)?
    } else {
        json!({})
    };

    let mut modules: Vec<(String, Value)> = Vec::new();
    for step in &steps {
        if step["type"] != "module" || step["entryAction"].is_null() {
            continue;
        }
        let Some(module) =
            crate::core::roles::module_reads::get_module(store, &s(&step["entryAction"]))?
        else {
            continue;
        };
        let slug = s(&module["slug"]);
        let shown = json!({ "slug": module["slug"], "name": module["name"] });
        match modules.iter_mut().find(|(held, _)| *held == slug) {
            Some((_, held)) => *held = shown,
            None => modules.push((slug, shown)),
        }
    }

    let pending = under_test
        .as_ref()
        .map(|under_test| under_test.design["pending"].clone())
        .filter(|pending| !pending.is_null());
    let classified: Vec<Value> = match (&pending, &under_test) {
        (Some(pending), _) if pending["commentId"] == comment["id"] => {
            pending["reasons"].as_array().cloned().unwrap_or_default()
        }
        (_, None) => Vec::new(),
        (_, Some(under_test)) => core_trialdesign_rs::port::classify_design_change(
            under_test.design.clone(),
            json!({ "draft": draft, "plan": plan }),
        )
        .map_err(Thrown)?["design"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
    };
    let changes = if !classified.is_empty() || pending.is_none() {
        classified
    } else {
        vec![json!(
            "nothing you approved, but it follows a change to the design that is waiting for you, so testing waits until you approve a design"
        )]
    };
    let unfit = core_schemas_assisttrial_rs::port::trial_plan_problems(draft.clone(), plan.clone())
        .map_err(Thrown)?;
    let refused = if !unfit.is_empty() || approved_here || !read["problem"].is_null() {
        None
    } else {
        trial_problem(&DesignToMake {
            comment_id: s(&comment["id"]),
            draft: draft.clone(),
            plan: plan.clone(),
        })?
    };

    let items: Vec<Value> = plan_items
        .iter()
        .map(|item| {
            json!({
                "key": item["key"],
                "title": item["title"],
                "body": item["body"],
                "expectedStepId": item["expected"]["stepId"],
                "expectedStepName": step_name(&item["expected"]["stepId"]),
                "criteria": item["expected"]["criteria"],
            })
        })
        .collect();
    let mut ordered = draft_steps.clone();
    ordered.sort_by(|a, b| {
        a["position"]
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&b["position"].as_f64().unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let plan_steps = plan["steps"].as_array().cloned().unwrap_or_default();
    let shown_steps: Vec<Value> = ordered
        .iter()
        .map(|step| {
            let entry = plan_steps
                .iter()
                .find(|candidate| candidate["stepId"] == step["id"]);
            let mode = entry
                .map(|entry| entry["mode"].clone())
                .filter(|mode| !mode.is_null())
                .unwrap_or_else(|| json!("real"));
            let reason = entry
                .map(|entry| entry["reason"].clone())
                .filter(|reason| !reason.is_null())
                .unwrap_or(Value::Null);
            let mocks: Vec<Value> = entry
                .and_then(|entry| entry["mocks"].as_array())
                .into_iter()
                .flatten()
                .map(|mock| {
                    json!({ "item": title_of(&mock["item"]), "resultKey": mock["resultKey"], "output": mock["output"] })
                })
                .collect();
            json!({
                "stepId": step["id"],
                "name": step["name"],
                "mode": mode,
                "reason": reason,
                "reaches": reach.get(s(&step["id"])).cloned().unwrap_or(Value::Null),
                "mocks": mocks,
            })
        })
        .collect();
    let problem = if unfit.is_empty() {
        refused.map_or(Value::Null, Value::String)
    } else {
        json!(format!(
            "The trial plan does not fit this draft, so this design cannot be approved: {} Ask for the draft again with its trial plan.",
            unfit.join(" ")
        ))
    };
    let approved = match (&own, approved_here) {
        (Some(own), true) => {
            let trial_id = s(&own.trial["id"]);
            let round = store
                .read(|connection| trials_repo::newest_trial_round(connection, &trial_id))?
                .map_or(Value::Null, |round| round["number"].clone());
            json!({ "trialPipelineId": own.trial["id"], "round": round })
        }
        _ => Value::Null,
    };
    Ok(Some(json!({
        "items": items,
        "steps": shown_steps,
        "modules": modules.into_iter().map(|(_, module)| module).collect::<Vec<_>>(),
        "changes": changes,
        "problem": problem,
        "approved": approved,
    })))
}

/// `outsideReachOf(db, read)`: per step of the graph read, whether it sends or creates outside
/// EO — `pipeline:validate`'s classification (EO-584).
fn outside_reach_of(store: &Store, read: &Value, steps: &[Value]) -> Outcome<Value> {
    let input = json!({
        "pipelineId": read["pipelineId"].as_str().unwrap_or(""),
        "steps": steps,
        "routes": read["routes"],
        "entryStepId": read["entryStepId"],
    });
    let active = crate::core::channels::commands::active_project_id(store)?;
    let Some(validated) =
        crate::core::channels::pipelines::save::validate_pipeline(store, &active, &input)?
    else {
        return Err(Thrown(
            "designCardView: the draft's validation reaches what is still the backend's".into(),
        ));
    };
    Ok(validated["outsideReach"].clone())
}

// ── The trial's plan (`stepModes.ts`) ───────────────────────────────

/// `saveTrialPlan(db, trialPipelineId, plan)`: the plan written, or why it was refused.
pub fn save_trial_plan(
    store: &Store,
    trial_id: &str,
    input: &Value,
) -> Outcome<Result<Value, String>> {
    let refuse = |problem: String| Ok(Err(format!("The trial plan was not saved: {problem}")));
    if store
        .read(|connection| trials_repo::get_trial_pipeline(connection, trial_id))?
        .is_none()
    {
        return refuse("that pipeline is not a trial.".into());
    }
    let Some(plan) = trials_repo::trial_plan_of(input) else {
        return refuse("plan: Invalid input".into());
    };
    let steps = store.read(|connection| {
        crate::core::repo::pipelines::list_steps_for_pipeline(connection, trial_id)
    })?;
    let routes = store.read(|connection| {
        crate::core::repo::pipelines::list_routes_for_pipeline(connection, trial_id)
    })?;
    let test_items =
        store.read(|connection| trials_repo::list_trial_item_ids(connection, trial_id))?;
    let mut planned: Vec<String> = Vec::new();
    for entry in plan["steps"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let step_id = s(&entry["stepId"]);
        let Some(step) = steps.iter().find(|step| step["id"] == step_id.as_str()) else {
            return refuse(format!("\"{step_id}\" is not a step of this trial."));
        };
        let name = s(&step["name"]);
        if planned.contains(&step_id) {
            return refuse(format!("\"{name}\" is planned twice."));
        }
        planned.push(step_id.clone());
        let mode = s(&entry["mode"]);
        let terminal = step["isTerminal"] == Value::Bool(true);
        if mode != "real" && (step["type"] == "user" || terminal) {
            let what = if terminal {
                "is where work ends"
            } else {
                "is a person's step"
            };
            return refuse(format!(
                "\"{name}\" {what} and runs nothing, so it cannot be {mode}. Plan it as real."
            ));
        }
        let mocks = entry["mocks"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if mode != "mocked" {
            if !mocks.is_empty() {
                return refuse(format!(
                    "\"{name}\" is {mode}, so it reports what it really reports — only a mocked step names a result."
                ));
            }
            continue;
        }
        let mut declared: Vec<&Value> = routes
            .iter()
            .filter(|route| route["fromStepId"] == step_id.as_str())
            .collect();
        declared.sort_by(|a, b| {
            a["position"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b["position"].as_f64().unwrap_or(0.0))
        });
        let declared: Vec<String> = declared
            .iter()
            .map(|route| s(&route["resultKey"]))
            .collect();
        let mut mocked: Vec<String> = Vec::new();
        for mock in mocks {
            let item_id = s(&mock["itemId"]);
            if !test_items.contains(&item_id) {
                return refuse(format!(
                    "\"{name}\" names a result for {item_id}, which is not one of this trial's test items."
                ));
            }
            if mocked.contains(&item_id) {
                return refuse(format!(
                    "\"{name}\" names two results for the same test item."
                ));
            }
            mocked.push(item_id);
            let key = s(&mock["resultKey"]);
            if !declared.contains(&key) {
                let tail = if declared.is_empty() {
                    ", and declares none a mock could report.".to_owned()
                } else {
                    format!(
                        " — it declares {}.",
                        declared
                            .iter()
                            .map(|key| format!("\"{key}\""))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                return refuse(format!(
                    "\"{name}\" does not declare the result \"{key}\"{tail}"
                ));
            }
        }
    }
    let mut expected_items: Vec<String> = Vec::new();
    for expected in plan["expected"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let item_id = s(&expected["itemId"]);
        if !test_items.contains(&item_id) {
            return refuse(format!(
                "an expected outcome names {item_id}, which is not one of this trial's test items."
            ));
        }
        if expected_items.contains(&item_id) {
            return refuse("a test item has two expected outcomes.".into());
        }
        expected_items.push(item_id);
        let step_id = s(&expected["stepId"]);
        if !steps.iter().any(|step| step["id"] == step_id.as_str()) {
            return refuse(format!(
                "an expected outcome ends on \"{step_id}\", which is not a step of this trial."
            ));
        }
    }
    let now = store.now();
    store.write(|connection| trials_repo::write_trial_plan(connection, trial_id, &plan, now))?;
    Ok(Ok(plan))
}

/// `resolvedTrialGraph(db, trialPipelineId)`: its steps, routes and entry as they stand.
pub fn resolved_trial_graph(store: &Store, trial_id: &str) -> Outcome<Value> {
    let views = store.read(|connection| {
        crate::ported::pipelines::pipeline_step_views(connection, trial_id)
            .map_err(crate::core::store::refuse)
    })?;
    Ok(json!({
        "steps": views["steps"],
        "routes": views["routes"],
        "entryStepId": views["entryStepId"],
    }))
}

// ── A round ─────────────────────────────────────────────────────────

/// A round's filed items, as Approve design says them: `{ id, key, title, itemKey }`.
pub struct Round {
    pub round: Value,
    pub items: Vec<Value>,
}

/// `defaultTestItemType(db, projectId)`: the project's first type that is not a container, else
/// the installation's.
fn default_test_item_type(store: &Store, project_id: &Value) -> Outcome<Option<Value>> {
    let mut types = crate::core::roles::item_type_commands::list_item_types(store, project_id)?;
    types.extend(crate::core::roles::item_type_commands::list_item_types(
        store,
        &Value::Null,
    )?);
    Ok(types
        .into_iter()
        .find(|entry| entry["container"] != Value::Bool(true))
        .map(|leaf| json!({ "packSlug": leaf["packSlug"], "slug": leaf["slug"] })))
}

/// `extendedPlan(current, design, filed)`: one round's items added to the trial's plan.
fn extended_plan(current: &Value, design: &Value, filed: &[(String, Value)]) -> Value {
    let trial_step = |draft_step: &Value| match design["stepIds"].get(s(draft_step)) {
        Some(id) => id.clone(),
        None => draft_step.clone(),
    };
    let empty = Vec::new();
    let current_steps = current["steps"].as_array().unwrap_or(&empty);
    let steps: Vec<Value> = design["plan"]["steps"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .map(|entry| {
            let step_id = trial_step(&entry["stepId"]);
            let mocked = entry["mode"] == "mocked";
            let mut mocks: Vec<Value> = current_steps
                .iter()
                .find(|existing| existing["stepId"] == step_id)
                .and_then(|existing| existing["mocks"].as_array().cloned())
                .unwrap_or_default();
            if mocked {
                for (key, item) in filed {
                    let mock = entry["mocks"]
                        .as_array()
                        .unwrap_or(&empty)
                        .iter()
                        .find(|candidate| candidate["item"] == key.as_str());
                    if let Some(mock) = mock {
                        mocks.push(json!({
                            "itemId": item["id"],
                            "resultKey": mock["resultKey"],
                            "output": mock["output"],
                        }));
                    }
                }
            } else {
                mocks.clear();
            }
            json!({ "stepId": step_id, "mode": entry["mode"], "mocks": mocks })
        })
        .collect();
    let mut expected: Vec<Value> = current["expected"].as_array().cloned().unwrap_or_default();
    for (key, item) in filed {
        let test = design["plan"]["items"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .find(|candidate| candidate["key"] == key.as_str());
        if let Some(test) = test {
            expected.push(json!({
                "itemId": item["id"],
                "stepId": trial_step(&test["expected"]["stepId"]),
                "criteria": test["expected"]["criteria"],
            }));
        }
    }
    json!({ "steps": steps, "expected": expected })
}

/// `runDesignRound(db, deps, trialPipelineId, startedBy, place)`.
fn run_design_round(
    deps: Deps<'_>,
    notified: &dyn Fn(),
    trial_id: &str,
    started_by: &str,
    on_the_record: bool,
) -> Outcome<Result<Round, String>> {
    let store = deps.store;
    let Some(design) =
        store.read(|connection| trials_repo::read_trial_design(connection, trial_id))?
    else {
        return Ok(Err("That trial has no approved design to test.".into()));
    };
    if !design["pending"].is_null() {
        return Ok(Err(
            "No round was started: a change to the design is waiting for the person to approve it."
                .into(),
        ));
    }
    let project_id = store
        .read(|connection| crate::core::repo::pipelines::get_pipeline(connection, trial_id))?
        .map_or(Value::Null, |pipeline| pipeline["projectId"].clone());
    // A guardrail refusing the round is answered with its stop comment kept: only a refusal of
    // an item or the plan takes the round back.
    let mut kept: Option<String> = None;
    let answered = super::making::in_transaction(store, || {
        let started = super::trial_loop::start_trial_round(
            deps,
            &json!({ "trialPipelineId": trial_id, "startedBy": started_by }),
            None,
        )?;
        if started["ok"] != Value::Bool(true) {
            kept = Some(s(&started["problem"]));
            return Ok(Ok(None));
        }
        let mut filed: Vec<(String, Value)> = Vec::new();
        let empty = Vec::new();
        for test in design["plan"]["items"].as_array().unwrap_or(&empty) {
            let title = s(&test["title"]);
            let item_type = match &test["type"] {
                Value::Null => default_test_item_type(store, &project_id)?,
                named => Some(named.clone()),
            };
            let Some(item_type) = item_type else {
                return Ok(Err(format!(
                    "the test item \"{title}\" names no type, and the project has none to file it as."
                )));
            };
            let created = super::making::file_trial_item(
                deps,
                notified,
                &json!({
                    "trialPipelineId": trial_id,
                    "type": item_type,
                    "title": test["title"],
                    "body": test["body"],
                    "workspaceId": test["workspaceId"],
                }),
                on_the_record,
                false,
            )?;
            match created {
                Ok(item) => filed.push((s(&test["key"]), item)),
                Err(problem) => {
                    return Ok(Err(format!(
                        "the test item \"{title}\" could not be filed: {problem}"
                    )));
                }
            }
        }
        let current = store
            .read(|connection| trials_repo::read_trial_plan(connection, trial_id))?
            .unwrap_or_else(|| json!({ "steps": [], "expected": [] }));
        if let Err(problem) =
            save_trial_plan(store, trial_id, &extended_plan(&current, &design, &filed))?
        {
            return Ok(Err(problem));
        }
        let mut written = design.clone();
        for (key, item) in &filed {
            written["filed"][s(&item["id"])] = json!(key);
        }
        for (_, item) in &filed {
            written["rounds"][s(&item["id"])] = started["round"]["number"].clone();
        }
        store
            .write(|connection| trials_repo::write_trial_design(connection, trial_id, &written))?;
        for (_, item) in &filed {
            super::trial_loop::wake_on_filing(deps, &s(&item["id"]))?;
        }
        let items = filed
            .iter()
            .map(|(key, item)| {
                json!({ "id": item["id"], "key": key, "title": item["title"], "itemKey": item["key"] })
            })
            .collect();
        Ok(Ok(Some(Round {
            round: started["round"].clone(),
            items,
        })))
    })?;
    Ok(match answered {
        Ok(Some(round)) => Ok(round),
        Ok(None) => Err(kept.unwrap_or_default()),
        Err(problem) => Err(format!("No round was started: {problem}")),
    })
}

// ── Making a design's trial ─────────────────────────────────────────

/// `DesignToMake`: the card, its draft and its plan.
pub struct DesignToMake {
    pub comment_id: String,
    pub draft: Value,
    pub plan: Value,
}

/// `MadeDesign`: the trial and its first round.
pub struct MadeDesign {
    pub trial_pipeline_id: String,
    pub round: Round,
}

/// `makeDesignTrial(db, deps, card, earlier, place, create)`: everything Approve design writes,
/// in the caller's transaction; `Err` is the `DesignRefused` sentence, for the caller to roll back.
fn make_design_trial(
    deps: Deps<'_>,
    notified: &dyn Fn(),
    card: &DesignToMake,
    earlier: Option<&LiveTrial>,
    on_the_record: bool,
    create: &dyn Fn(&TrialStart) -> Outcome<Result<Created, String>>,
) -> Outcome<Result<MadeDesign, String>> {
    let start = TrialStart {
        on_the_record,
        granted_by: "human".into(),
        carried: earlier.map_or_else(|| json!({}), |earlier| copies_of(&earlier.design)),
    };
    let created = match create(&start)? {
        Ok(created) => created,
        Err(problem) => return Ok(Err(problem)),
    };
    let trial_id = s(&created.trial["id"]);
    let mut module_code = Map::new();
    for runs in created.module_ids.values() {
        module_code.insert(
            s(runs),
            json!(super::modules::module_code_digest(deps, &s(runs))?),
        );
    }
    let design = json!({
        "commentId": card.comment_id,
        "draft": card.draft,
        "plan": card.plan,
        "stepIds": created.step_ids,
        "moduleIds": created.module_ids,
        "filed": {},
        "rounds": {},
        "applied": null,
        "moduleCode": module_code,
        "approvedGraph": resolved_trial_graph(deps.store, &trial_id)?,
        "pending": null,
    });
    deps.store
        .write(|connection| trials_repo::write_trial_design(connection, &trial_id, &design))?;
    match run_design_round(deps, notified, &trial_id, "human", on_the_record)? {
        Ok(round) => Ok(Ok(MadeDesign {
            trial_pipeline_id: trial_id,
            round,
        })),
        Err(problem) => Ok(Err(problem)),
    }
}

/// What a dry run asks: everything `deps` answers but the engine, which is not told of rows that
/// are about to be taken back (`makeDesignTrial(db, {}, ...)`).
struct Quiet<'a>(&'a dyn Unported);

impl Unported for Quiet<'_> {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        if function == "engine.notifyStateChange" {
            return Ok(eo_js::undefined_value());
        }
        self.0.call(function, args)
    }
}

/// `designTrialProblem(db, conversation, card, prepare, place)`: why Approve design would be
/// refused, asked by doing it in a transaction always rolled back with every announcement held.
pub fn design_trial_problem(
    deps: Deps<'_>,
    conversation: &Value,
    card: &DesignToMake,
    prepare: &dyn Fn(Deps<'_>) -> Outcome<Option<Value>>,
    on_the_record: bool,
) -> Outcome<Option<String>> {
    let store = deps.store;
    let earlier = live_trial_of(store, &s(&conversation["id"]))?;
    let quiet = Quiet(deps.unported);
    let deps = Deps::new(store, &quiet);
    store.hold(|| {
        store.begin()?;
        let asked = (|| -> Outcome<Option<String>> {
            let Some(read) = prepare(deps)? else {
                return Ok(None);
            };
            let made = make_design_trial(
                deps,
                &|| {},
                card,
                earlier.as_ref(),
                on_the_record,
                &|start| create_trial_from_read(deps, &|| {}, conversation, &read, start),
            )?;
            Ok(made.err())
        })();
        store.end(false)?;
        asked
    })
}

/// `proposedTrialProblem(db, conversation, runId, reply)` (EO-833): the supervisor's question
/// while an `assist` turn is open, in the words the agent is re-prompted with; `None` where the
/// reply plans no trial or its trial could be made.
pub fn proposed_trial_problem(
    deps: Deps<'_>,
    conversation: &Value,
    run_id: &str,
    reply: &Value,
) -> Outcome<Option<String>> {
    let Some(output) = crate::core::roles::assist_output::assist_output(reply) else {
        return Ok(None);
    };
    if output["trial"].is_null() || output.get("draft").is_none() {
        return Ok(None);
    }
    let card = DesignToMake {
        comment_id: deps.store.new_id(),
        draft: output["draft"].clone(),
        plan: output["trial"].clone(),
    };
    let problem = design_trial_problem(
        deps,
        conversation,
        &card,
        &|deps| {
            let graph = crate::core::roles::assist_drafts::assist_turn_draft_as_posted(
                deps,
                conversation,
                run_id,
                &output,
            )?;
            Ok(graph.filter(|graph| graph["ok"] == Value::Bool(true)))
        },
        false,
    )?;
    Ok(problem.map(|problem| {
        format!(
            "This draft's trial could not be made, so the person pressing Approve design on its card would be told: {problem}\n\nChange the draft or its trial plan so that its trial can be made, and return it again — or, where nothing in the draft can fix it, say so to the person without a trial plan. Nothing was posted from this reply."
        )
    }))
}

// ── Approve design ──────────────────────────────────────────────────

/// What Approve design made before the design it replaces is discarded: the answer's fields, and
/// the trial it replaces.
pub struct Approved {
    pub conversation: Value,
    pub made: MadeDesign,
    pub earlier: Option<String>,
}

/// `approveTrialDesign`'s refusal: `{ approved: false, trialPipelineId: null, round: null,
/// items: [], problem }`.
pub fn refused_design(problem: &str) -> Value {
    json!({ "approved": false, "trialPipelineId": null, "round": null, "items": [], "problem": problem })
}

/// The part of `approveTrialDesign(db, deps, input, place)` before the trial it replaces is
/// discarded: the checks, then the one transaction. `Err` is the refusal's sentence.
pub fn approve_trial_design(
    deps: Deps<'_>,
    notified: &dyn Fn(),
    conversation_id: &str,
    message_id: &str,
    on_the_record: bool,
) -> Outcome<Result<Approved, String>> {
    let store = deps.store;
    let conversation = deps.get_item(conversation_id)?;
    let Some(conversation) = conversation
        .filter(|conversation| conversation["stepId"] == crate::core::roles::prompts::ASSIST_STEP)
    else {
        return Ok(Err(
            "That conversation does not exist, so there is no design to approve.".into(),
        ));
    };
    let comment = comments::get_comment(store, message_id)?;
    let Some(comment) = comment.filter(|comment| comment["itemId"] == conversation["id"]) else {
        return Ok(Err("That message is not a design card.".into()));
    };
    let Some(shown) = design_of_card(deps, &conversation, &comment)? else {
        return Ok(Err("That card has no trial plan, so there is no design to approve. A draft that is not tested is published with Approve and publish.".into()));
    };
    let unfit = core_schemas_assisttrial_rs::port::trial_plan_problems(
        shown.draft.clone(),
        shown.plan.clone(),
    )
    .map_err(Thrown)?;
    if !unfit.is_empty() {
        return Ok(Err(format!(
            "The trial plan does not fit this draft, so nothing was made: {}",
            unfit.join(" ")
        )));
    }
    let earlier = live_trial_of(store, conversation_id)?;
    if earlier
        .as_ref()
        .is_some_and(|earlier| earlier.design["commentId"] == comment["id"])
    {
        return Ok(Err(
            "This design is already approved, and its trial is under way.".into(),
        ));
    }
    let card = DesignToMake {
        comment_id: s(&comment["id"]),
        draft: shown.draft,
        plan: shown.plan,
    };
    let made = super::making::in_transaction(store, || {
        make_design_trial(
            deps,
            notified,
            &card,
            earlier.as_ref(),
            on_the_record,
            &|start| create_trial_from_draft(deps, notified, conversation_id, message_id, start),
        )
    })?;
    Ok(made.map(|made| Approved {
        conversation,
        made,
        earlier: earlier.map(|earlier| s(&earlier.trial["id"])),
    }))
}

/// The note Approve design posts once the trial is made, and its answer: `problems` are what
/// could not be done after (the earlier design's discard).
pub fn post_design_approved(
    store: &Store,
    approved: &Approved,
    problems: &[String],
) -> Outcome<Value> {
    let trial_id = &approved.made.trial_pipeline_id;
    let name = store
        .read(|connection| crate::core::repo::pipelines::get_pipeline(connection, trial_id))?
        .map_or_else(|| "the draft".to_owned(), |pipeline| s(&pipeline["name"]));
    let items = &approved.made.round.items;
    let number = &approved.made.round.round["number"];
    let mut body = vec![
        format!(
            "**Design approved** — testing {name} with real runs{}. Nothing is published.",
            if approved.earlier.is_none() {
                ""
            } else {
                ", in place of the design approved before it"
            }
        ),
        String::new(),
        format!(
            "Round {} has started with {}:",
            crate::core::memory::js::to_string(number),
            if items.len() == 1 {
                "1 test item".to_owned()
            } else {
                format!("{} test items", items.len())
            }
        ),
    ];
    for item in items {
        body.push(format!(
            "- {} \"{}\"",
            s(&item["itemKey"]),
            s(&item["title"])
        ));
    }
    body.push(String::new());
    body.push(
        "The draft's modules may run on these test items only, within the needs each declares now."
            .into(),
    );
    for problem in problems {
        body.push(format!("\n{problem}"));
    }
    comments::post_comment(
        store,
        &json!({
            "itemId": approved.conversation["id"],
            "author": { "type": "engine" },
            "kind": "note",
            "body": body.join("\n"),
            "parseBodyMentions": false,
        }),
    )?;
    Ok(json!({
        "approved": true,
        "trialPipelineId": trial_id,
        "round": number,
        "items": items
            .iter()
            .map(|item| json!({ "id": item["id"], "key": item["key"], "title": item["title"] }))
            .collect::<Vec<_>>(),
        "problem": if problems.is_empty() { Value::Null } else { json!(problems.join(" ")) },
    }))
}

// ── The loop's next step ────────────────────────────────────────────

/// `continueTrialLoop(db, conversation, draftCardIds, place)` where it does nothing: a turn that
/// posted no single draft card, a chat testing nothing, a card from before the trial or one that
/// is not a design card. A revised draft under test (`classifyDesignChange`, the card or the
/// apply and the next round) is not ported yet, and throws naming itself.
pub fn continue_trial_loop(
    deps: Deps<'_>,
    conversation: &Value,
    draft_card_ids: &[Value],
) -> Outcome<()> {
    let [card_id] = draft_card_ids else {
        return Ok(());
    };
    let store = deps.store;
    let Some(live) = live_trial_of(store, &s(&conversation["id"]))? else {
        return Ok(());
    };
    let Some(comment) = comments::get_comment(store, &s(card_id))? else {
        return Ok(());
    };
    if comment["createdAt"].as_f64().unwrap_or(0.0) < live.trial["trialAt"].as_f64().unwrap_or(0.0)
    {
        return Ok(());
    }
    if design_of_card(deps, conversation, &comment)?.is_none() {
        return Ok(());
    }
    Err(Thrown(
        "continueTrialLoop: a draft revised while its design is under test is not ported yet (rust/W8.md, C8b)"
            .into(),
    ))
}
