//! The publish card after a draft's trials (EO-588), as `trials/publishCard.ts` reads it (rust/W8.md
//! LC-1): for the card the assistant raises, and for `assist:publishTrial`'s press, which reads it
//! again inside its transaction.
//!
//! Every line on it is EO's reading of the trial, not the assistant's report of it (invariant 5):
//! the graph the trial ran, in the pipeline's own terms; what changed since the design the person
//! approved (`resolvedGraphChanges`, core-trialpublish-rs); how each step ran — a mocked step is
//! never called tested; where each test item of the newest round ended against where it was
//! expected to; and what the assistant did in the person's place.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use super::design::{LiveTrial, design_of_card, live_trial_of, resolved_trial_graph};
use super::making::remap_step_references;
use super::modules::module_code_digest;
use super::on_behalf::{is_stand_in_reply, stand_in_agent_ids, without_on_your_behalf_note};
use crate::core::repo::pipelines::{get_pipeline, get_step};
use crate::core::repo::transitions::list_transitions_for_item;
use crate::core::repo::trials as trials_repo;
use crate::core::repo::versions::bound_graph_for_item;
use crate::core::roles::assist_drafts::assist_draft_for_publish;
use crate::core::store::sql::{all, bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, comments, items, runs};
use crate::core::unported::Deps;

fn s(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// `TrialPublishRead`: the card as drawn and what publishing it would write, or why there is
/// nothing to publish at all.
pub enum TrialPublishRead {
    Read {
        /// `TrialPublishCard`.
        view: Value,
        live: Box<LiveTrial>,
        /// The graph to publish: the draft the trial runs, every module step running what the trial
        /// ran, with the definitions its items were held to.
        graph: Value,
    },
    Problem(String),
}

impl TrialPublishRead {
    /// As the TypeScript's `{ ok: true, view, live, graph } | { ok: false, problem }` reads to a
    /// caller that only says why: the card's `problem`, or the read's.
    pub fn problem(&self) -> Option<String> {
        match self {
            TrialPublishRead::Read { view, .. } => view["problem"].as_str().map(str::to_owned),
            TrialPublishRead::Problem(problem) => Some(problem.clone()),
        }
    }
}

/// `readTrialPublish(db, conversation)`: the publish card of the trial this conversation is
/// testing. A card that reads but cannot be pressed now answers with its `problem` said.
pub fn read_trial_publish(deps: Deps<'_>, conversation: &Value) -> Outcome<TrialPublishRead> {
    let store = deps.store;
    let Some(live) = live_trial_of(store, &s(&conversation["id"]))? else {
        return Ok(TrialPublishRead::Problem(
            "This conversation has no draft under test, so there is nothing to publish from a trial. A draft that was not tested is published from its own card.".into(),
        ));
    };
    let trial_id = s(&live.trial["id"]);
    let design = live.design.clone();

    // The draft the trial runs: the newest one the loop applied to it, else the design approved.
    let source_id = match &design["applied"] {
        Value::Null => s(&design["commentId"]),
        applied => s(applied),
    };
    let read = assist_draft_for_publish(deps, conversation, &source_id)?;
    if read["ok"] != true {
        return Ok(TrialPublishRead::Problem(format!(
            "The draft under test can no longer be read, so nothing can be published from it: {}",
            s(&read["reason"])
        )));
    }
    let mut graph = match read {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    let tested = tested_graph(store, &live, &graph["pipelineId"])?;
    for (key, value) in tested {
        match value {
            // `{ ...read, entryRules: undefined }`: the key there, and nothing a JSON writer keeps.
            None => {
                graph.shift_remove(&key);
            }
            Some(value) => {
                graph.insert(key, value);
            }
        }
    }
    let actions =
        store.read(|connection| trials_repo::read_trial_actions(connection, &trial_id))?;
    graph.insert("actions".into(), Value::Array(actions));
    let graph = Value::Object(graph);

    // What changed since approval, on the graph itself where the design kept the one approved.
    let changes = if design["approvedGraph"].is_null() {
        let source = comments::get_comment(store, &source_id)?;
        match source {
            None => Vec::new(),
            Some(source) => match design_of_card(deps, conversation, &source)? {
                None => Vec::new(),
                Some(current) => {
                    let change = core_trialdesign_rs::port::classify_design_change(
                        design.clone(),
                        json!({ "draft": current.draft, "plan": design["plan"] }),
                    )
                    .map_err(Thrown)?;
                    let mut both = change["design"].as_array().cloned().unwrap_or_default();
                    both.extend(change["within"].as_array().cloned().unwrap_or_default());
                    both
                }
            },
        }
    } else {
        core_trialpublish_rs::port::resolved_graph_changes(
            design["approvedGraph"].clone(),
            resolved_trial_graph(store, &trial_id)?,
            None,
        )
        .map_err(Thrown)?
    };

    let plan = store
        .read(|connection| trials_repo::read_trial_plan(connection, &trial_id))?
        .unwrap_or_else(|| json!({ "steps": [], "expected": [] }));
    let trial_step = |draft_step_id: &str| -> String {
        match &design["stepIds"][draft_step_id] {
            Value::Null => draft_step_id.to_owned(),
            id => s(id),
        }
    };
    let item_ids =
        store.read(|connection| trials_repo::list_trial_item_ids(connection, &trial_id))?;
    let mut trial_items = Vec::new();
    for id in &item_ids {
        if let Some(item) = store.read(|connection| items::get_item(connection, id))? {
            trial_items.push(item);
        }
    }
    let entry = store
        .read(|connection| get_pipeline(connection, &trial_id))?
        .map(|pipeline| pipeline["entryStepId"].clone())
        .unwrap_or(Value::Null);
    let reached = reached_steps(store, &trial_items, &entry)?;
    let ran = ran_steps(store, &trial_items)?;

    let mut ordered: Vec<&Value> = graph["steps"].as_array().into_iter().flatten().collect();
    ordered.sort_by(|a, b| {
        let position = |step: &Value| step["position"].as_f64().unwrap_or(0.0);
        position(a)
            .partial_cmp(&position(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let plan_steps = plan["steps"].as_array().cloned().unwrap_or_default();
    let design_plan_steps = design["plan"]["steps"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let step_outcomes: Vec<Value> = ordered
        .iter()
        .map(|step| {
            let at = trial_step(&s(&step["id"]));
            let mode = plan_steps
                .iter()
                .find(|entry| entry["stepId"] == at.as_str())
                .and_then(|entry| entry["mode"].as_str())
                .unwrap_or("real");
            let did_run = if step["isTerminal"] == true {
                reached.contains(&at)
            } else {
                ran.contains(&at)
            };
            let outcome = if mode == "mocked" {
                "mocked"
            } else if !reached.contains(&at) {
                "not_reached"
            } else if !did_run {
                "not_run"
            } else if mode == "redirected" {
                "redirected"
            } else {
                "tested"
            };
            let reason = design_plan_steps
                .iter()
                .find(|entry| entry["stepId"] == step["id"])
                .map(|entry| entry["reason"].clone())
                .filter(|reason| !reason.is_null())
                .unwrap_or(Value::Null);
            json!({ "stepId": step["id"], "name": step["name"], "outcome": outcome, "reason": reason })
        })
        .collect();

    let round = store.read(|connection| trials_repo::newest_trial_round(connection, &trial_id))?;
    let outcomes = list_trial_outcomes(store, &trial_id)?;
    let round_items: Vec<&Value> = match &round {
        None => Vec::new(),
        Some(round) => trial_items
            .iter()
            .filter(|item| {
                design["rounds"][s(&item["id"]).as_str()].as_f64() == round["number"].as_f64()
                    && !design["rounds"][s(&item["id"]).as_str()].is_null()
            })
            .collect(),
    };
    let plan_expected = plan["expected"].as_array().cloned().unwrap_or_default();
    let design_items = design["plan"]["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut judged = Vec::new();
    for item in &round_items {
        let item_id = s(&item["id"]);
        let filed = &design["filed"][item_id.as_str()];
        let test = design_items
            .iter()
            .find(|candidate| !filed.is_null() && candidate["key"] == *filed);
        let expected = plan_expected
            .iter()
            .find(|entry| entry["itemId"] == item_id.as_str());
        let newest = outcomes
            .iter()
            .rfind(|outcome| outcome["itemId"] == item_id.as_str());
        let expected_step_id = match expected.map(|expected| &expected["stepId"]) {
            Some(Value::String(step)) => Some(step.clone()),
            _ => test.map(|test| trial_step(&s(&test["expected"]["stepId"]))),
        };
        let verdict = match newest {
            None => "unfinished",
            Some(newest) if newest["failed"] == true => "failed",
            Some(newest)
                if newest["event"] == "person_step"
                    && Some(s(&newest["stepId"])) != expected_step_id =>
            {
                "unfinished"
            }
            Some(_) => "passed",
        };
        let criteria = match expected.map(|expected| &expected["criteria"]) {
            Some(criteria) if !criteria.is_null() => criteria.clone(),
            _ => test
                .map(|test| test["expected"]["criteria"].clone())
                .filter(|criteria| !criteria.is_null())
                .unwrap_or(Value::Null),
        };
        let unfinished = newest.is_none() || verdict == "unfinished";
        let ended = match newest {
            Some(newest) if !unfinished => (
                json!(step_name(store, item, &s(&newest["stepId"]))?),
                newest["result"].clone(),
            ),
            _ => (Value::Null, Value::Null),
        };
        judged.push(json!({
            "itemKey": item["key"],
            "title": item["title"],
            "expectedStepName": match &expected_step_id {
                None => "no step was named".to_owned(),
                Some(step) => step_name(store, item, step)?,
            },
            "criteria": criteria,
            "endedStepName": ended.0,
            "result": ended.1,
            "verdict": verdict,
        }));
    }

    let publish_anyway = match &round {
        None => false,
        Some(round) => {
            let number = round["number"].as_f64().unwrap_or(0.0);
            list_trial_stops(store, &trial_id)?.iter().any(|stop| {
                stop["choice"] == "Publish anyway"
                    && stop["answeredAfterRound"].as_f64().unwrap_or(0.0) >= number
            })
        }
    };
    let not_passed: Vec<&Value> = judged
        .iter()
        .filter(|item| item["verdict"] != "passed")
        .collect();

    let problem = if !design["pending"].is_null() {
        json!(
            "A change to the design is waiting for you on a design card, so this draft is not what is under test. Approve that design and test it, or ask the assistant to go back to the one under test."
        )
    } else if open_trial_stop(store, &trial_id)? {
        json!(
            "Testing has stopped and waits for your answer — keep going, publish anyway or discard. Answer it first."
        )
    } else if round.is_none() || judged.is_empty() {
        json!(
            "No round of the test items has run, so nothing about this draft has been shown to work."
        )
    } else if !not_passed.is_empty() && !publish_anyway {
        let named: Vec<String> = not_passed
            .iter()
            .map(|item| format!("{} \"{}\"", s(&item["itemKey"]), s(&item["title"])))
            .collect();
        json!(format!(
            "Not every test item of round {} has ended where it was expected to ({}). A trial is published once every one has, or when you choose Publish anyway at a guardrail stop.",
            number_of(
                &round
                    .as_ref()
                    .map_or(Value::Null, |round| round["number"].clone())
            ),
            named.join(", ")
        ))
    } else {
        Value::Null
    };

    let target = match &graph["pipelineId"] {
        Value::String(id) => store.read(|connection| get_pipeline(connection, id))?,
        _ => None,
    };
    let pipeline_name = [&graph["newPipelineName"], &graph["rename"]]
        .into_iter()
        .find(|name| !name.is_null())
        .cloned()
        .or_else(|| {
            target
                .as_ref()
                .map(|target| target["name"].clone())
                .filter(|name| !name.is_null())
        })
        .unwrap_or_else(|| json!("Pipeline"));
    let modules = modules_of(deps, &live, &graph)?;
    let on_behalf = on_behalf_of(store, &trial_items)?;
    let view = json!({
        "trialPipelineId": live.trial["id"],
        "targetPipelineId": graph["pipelineId"],
        "pipelineName": pipeline_name,
        "round": round.as_ref().map_or(Value::Null, |round| round["number"].clone()),
        "steps": graph["steps"],
        "routes": graph["routes"],
        "entryStepId": graph["entryStepId"],
        "changes": changes,
        "modules": modules,
        "stepOutcomes": step_outcomes,
        "items": judged,
        "onBehalf": on_behalf,
        "publishAnyway": publish_anyway,
        "problem": problem,
    });
    Ok(TrialPublishRead::Read {
        view,
        live: Box::new(live),
        graph,
    })
}

/// A JavaScript number as a template literal writes it.
fn number_of(value: &Value) -> String {
    match value.as_f64() {
        Some(number) if number.fract() == 0.0 && number.abs() < 1e15 => format!("{number:.0}"),
        Some(number) => number.to_string(),
        None => s(value),
    }
}

/// `testedGraph(db, live, pipelineId)`: the trial pipeline's steps and routes as they stand,
/// under the draft's step ids; `entryRules` is the approved design's, `None` where it says none.
fn tested_graph(
    store: &Store,
    live: &LiveTrial,
    pipeline_id: &Value,
) -> Outcome<Vec<(String, Option<Value>)>> {
    let mut draft_id_of: Map<String, Value> = Map::new();
    if let Some(ids) = live.design["stepIds"].as_object() {
        for (draft_id, trial_id) in ids {
            draft_id_of.insert(s(trial_id), json!(draft_id));
        }
    }
    let back = |id: &str| -> String { draft_id_of.get(id).map_or_else(|| id.to_owned(), s) };
    let into = match pipeline_id {
        Value::Null => String::new(),
        id => s(id),
    };
    let trial_graph = resolved_trial_graph(store, &s(&live.trial["id"]))?;
    let steps: Vec<Value> = trial_graph["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|step| {
            let mut step = step.as_object().cloned().unwrap_or_default();
            remap_step_references(&mut step, &back);
            let id = back(&s(&step["id"]));
            step.insert("id".into(), json!(id));
            step.insert("pipelineId".into(), json!(into));
            Value::Object(step)
        })
        .collect();
    let routes: Vec<Value> = trial_graph["routes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|route| {
            let mut route = route.as_object().cloned().unwrap_or_default();
            route.insert("id".into(), json!(store.new_id()));
            route.insert("pipelineId".into(), json!(into));
            let from = back(&s(&route["fromStepId"]));
            route.insert("fromStepId".into(), json!(from));
            let target = back(&s(&route["target"]));
            route.insert("target".into(), json!(target));
            Value::Object(route)
        })
        .collect();
    let entry = back(&s(&trial_graph["entryStepId"]));
    Ok(vec![
        ("steps".into(), Some(Value::Array(steps))),
        ("routes".into(), Some(Value::Array(routes))),
        ("entryStepId".into(), Some(json!(entry))),
        (
            "entryRules".into(),
            live.design["draft"].get("entryRules").cloned(),
        ),
    ])
}

/// `reachedSteps(db, items, entryStepId)`: the trial steps any item arrived on, or was filed on.
fn reached_steps(store: &Store, items: &[Value], entry: &Value) -> Outcome<HashSet<String>> {
    let mut reached = HashSet::new();
    if !items.is_empty()
        && let Value::String(entry) = entry
    {
        reached.insert(entry.clone());
    }
    for item in items {
        let id = s(&item["id"]);
        for transition in store.read(|connection| list_transitions_for_item(connection, &id))? {
            reached.insert(s(&transition["toStepId"]));
        }
    }
    Ok(reached)
}

/// `ranSteps(db, items)`: the trial steps that ran on any item, by evidence that work was done.
fn ran_steps(store: &Store, items: &[Value]) -> Outcome<HashSet<String>> {
    let mut ran = HashSet::new();
    for item in items {
        let id = s(&item["id"]);
        for run in runs::list_runs_for_item(store, &id)? {
            if run["stepId"].is_string() && run["status"] == "succeeded" {
                ran.insert(s(&run["stepId"]));
            }
        }
        for transition in store.read(|connection| list_transitions_for_item(connection, &id))? {
            let Value::String(from_id) = &transition["fromStepId"] else {
                continue;
            };
            let decided = transition["reason"]
                .as_str()
                .is_some_and(|reason| reason.starts_with("decided \""));
            if !transition["runId"].is_null()
                || (decided
                    && step_of(store, item, from_id)?.is_some_and(|from| from["type"] == "user"))
            {
                ran.insert(from_id.clone());
            }
        }
    }
    Ok(ran)
}

/// `stepOf(db, item, stepId)`: as the item's own version has it, else as it stands.
fn step_of(store: &Store, item: &Value, step_id: &str) -> Outcome<Option<Value>> {
    let bound = store.read(|connection| bound_graph_for_item(connection, item))?;
    if let Some(step) = bound
        .as_ref()
        .and_then(|bound| bound["steps"].as_array())
        .and_then(|steps| steps.iter().find(|step| step["id"] == step_id))
    {
        return Ok(Some(step.clone()));
    }
    store.read(|connection| get_step(connection, step_id))
}

/// `stepName(db, item, stepId)`: its name, else its id.
fn step_name(store: &Store, item: &Value, step_id: &str) -> Outcome<String> {
    Ok(step_of(store, item, step_id)?
        .and_then(|step| step["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| step_id.to_owned()))
}

/// `listTrialOutcomes(db, trialPipelineId)`: oldest first, ties by id.
fn list_trial_outcomes(store: &Store, trial_id: &str) -> Outcome<Vec<Value>> {
    Ok(store
        .read(|connection| {
            all(
                connection,
                "SELECT item_id, event, step_id, result, failed FROM trial_outcomes \
                 WHERE trial_outcomes.trial_pipeline_id = ?1 \
                 ORDER BY trial_outcomes.created_at ASC, trial_outcomes.id ASC",
                &[bound(trial_id)],
            )
        })?
        .iter()
        .map(|row| {
            json!({
                "itemId": js(&row[0]),
                "event": js(&row[1]),
                "stepId": js(&row[2]),
                "result": js(&row[3]),
                "failed": js(&row[4]).as_f64().is_some_and(|failed| failed != 0.0),
            })
        })
        .collect())
}

/// `listTrialStops(db, trialPipelineId)`: every stop, answered or not, oldest first.
fn list_trial_stops(store: &Store, trial_id: &str) -> Outcome<Vec<Value>> {
    Ok(store
        .read(|connection| {
            all(
                connection,
                "SELECT choice, answered_after_round FROM trial_stops \
                 WHERE trial_stops.trial_pipeline_id = ?1 \
                 ORDER BY trial_stops.created_at ASC, trial_stops.id ASC",
                &[bound(trial_id)],
            )
        })?
        .iter()
        .map(|row| json!({ "choice": js(&row[0]), "answeredAfterRound": js(&row[1]) }))
        .collect())
}

/// Whether `openTrialStop(db, trialPipelineId)` finds a stop the person has not answered.
fn open_trial_stop(store: &Store, trial_id: &str) -> Outcome<bool> {
    Ok(store
        .read(|connection| {
            first(
                connection,
                "SELECT id FROM trial_stops WHERE (trial_stops.trial_pipeline_id = ?1 \
                 AND trial_stops.answered_at IS NULL) LIMIT 1",
                &[bound(trial_id)],
            )
        })?
        .is_some())
}

/// `trialGrantNeedsOf(manifest)`, as `sameNeeds` compares it: the lists sorted.
fn needs_key(needs: &Value) -> Value {
    let sorted = |key: &str| -> Value {
        let mut names: Vec<String> = needs[key]
            .as_array()
            .into_iter()
            .flatten()
            .map(|name| eo_js::Js::of(name).to_js_string())
            .collect();
        names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        json!(names)
    };
    json!([
        sorted("bin"),
        sorted("env"),
        needs["network"],
        needs["sideEffects"],
        needs["create"]
    ])
}

/// `trialGrantNeedsOf(manifest)`.
fn trial_grant_needs_of(manifest: &Value) -> Value {
    let needs = &manifest["needs"];
    json!({
        "bin": needs.get("bin").cloned().unwrap_or_else(|| json!([])),
        "env": needs.get("env").cloned().unwrap_or_else(|| json!([])),
        "network": needs.get("network").cloned().unwrap_or(Value::Bool(false)),
        "sideEffects": manifest.get("sideEffects") == Some(&Value::Bool(true)),
        "create": needs.get("create").cloned().unwrap_or(Value::Bool(false)),
    })
}

/// `modulesOf(db, live, graph)`: every module the published graph runs, with whether its code or
/// its needs moved since the design was approved, and the live module a draft copy replaces.
fn modules_of(deps: Deps<'_>, live: &LiveTrial, graph: &Value) -> Outcome<Value> {
    let store = deps.store;
    let trial_id = s(&live.trial["id"]);
    let mut ids: Vec<String> = Vec::new();
    for step in graph["steps"].as_array().into_iter().flatten() {
        if step["type"] == "module"
            && let Value::String(id) = &step["entryAction"]
            && !ids.contains(id)
        {
            ids.push(id.clone());
        }
    }
    let mut modules = Vec::new();
    for id in ids {
        let Some(module) = crate::core::roles::module_reads::get_module(store, &id)? else {
            continue;
        };
        let kept = &live.design["moduleCode"][id.as_str()];
        let code_changed = !kept.is_null() && *kept != json!(module_code_digest(deps, &id)?);
        let granted = store.read(|connection| {
            first(
                connection,
                "SELECT needs FROM module_trial_grants WHERE (module_trial_grants.module_id = ?1 \
                 AND module_trial_grants.trial_pipeline_id = ?2) \
                 ORDER BY module_trial_grants.granted_at DESC, module_trial_grants.id DESC LIMIT 1",
                &[bound(&id), bound(&trial_id)],
            )
        })?;
        let needs_changed = match granted {
            None => false,
            Some(row) => {
                let needs = serde_json::from_str::<Value>(&s(&js(&row[0]))).unwrap_or(Value::Null);
                needs_key(&needs) != needs_key(&trial_grant_needs_of(&module["manifest"]))
            }
        };
        let forked_from = store
            .read(|connection| {
                first(
                    connection,
                    "SELECT forked_from_module_id FROM modules WHERE modules.id = ?1",
                    &[bound(&id)],
                )
            })?
            .and_then(|row| js(&row[0]).as_str().map(str::to_owned));
        let original = match forked_from {
            Some(from) if live.design["moduleIds"][from.as_str()] == id.as_str() => {
                crate::core::roles::module_reads::get_module(store, &from)?
            }
            _ => None,
        };
        modules.push(json!({
            "id": module["id"],
            "slug": module["slug"],
            "name": module["name"],
            "codeChanged": code_changed,
            "needsChanged": needs_changed,
            "replaces": original.map_or(Value::Null, |original| json!({ "id": original["id"], "name": original["name"] })),
        }));
    }
    Ok(Value::Array(modules))
}

/// `PRESSED_ON_BEHALF`'s capture: what was pressed, where the reason records a press made in the
/// person's place.
fn pressed_on_behalf(reason: &str) -> Option<&str> {
    let inner = reason
        .strip_prefix("decided \"")?
        .strip_suffix("\" on the person's behalf")?;
    // `.` stops at a line break.
    (!inner.contains(['\n', '\r', '\u{2028}', '\u{2029}'])).then_some(inner)
}

/// `onBehalfOf(db, items)`: what the assistant did in the person's place, in the order it happened.
fn on_behalf_of(store: &Store, items: &[Value]) -> Outcome<Value> {
    let mut acts: Vec<(f64, Value)> = Vec::new();
    for item in items {
        let id = s(&item["id"]);
        let stand_ins = stand_in_agent_ids(store, &id)?;
        for transition in store.read(|connection| list_transitions_for_item(connection, &id))? {
            let Some(pressed) = transition["reason"].as_str().and_then(pressed_on_behalf) else {
                continue;
            };
            let Value::String(from_id) = &transition["fromStepId"] else {
                continue;
            };
            if !stand_ins.contains(&s(&transition["actor"])) {
                continue;
            }
            let step = step_of(store, item, from_id)?;
            let choices: Vec<Value> = step
                .as_ref()
                .and_then(|step| step["results"].as_array())
                .into_iter()
                .flatten()
                .map(|result| result["label"].clone())
                .collect();
            acts.push((
                transition["ts"].as_f64().unwrap_or(0.0),
                json!({
                    "kind": "pressed",
                    "itemKey": item["key"],
                    "stepName": step.as_ref().map_or_else(|| json!(from_id), |step| step["name"].clone()),
                    "asked": null,
                    "answer": pressed,
                    "choices": choices,
                }),
            ));
        }
        for comment in comments::list_comments_for_item(store, &id)? {
            let Value::String(parent_id) = &comment["parentId"] else {
                continue;
            };
            if !is_stand_in_reply(&comment, &stand_ins) {
                continue;
            }
            let Some(question) = comments::get_comment(store, parent_id)? else {
                continue;
            };
            let run = match &question["runId"] {
                Value::String(run_id) => runs::get_run(store, run_id)?,
                _ => None,
            };
            let step_name = match run.as_ref().map(|run| &run["stepId"]) {
                Some(Value::String(step_id)) => step_name(store, item, step_id)?,
                _ => "a step".to_owned(),
            };
            acts.push((
                comment["createdAt"].as_f64().unwrap_or(0.0),
                json!({
                    "kind": "answered",
                    "itemKey": item["key"],
                    "stepName": step_name,
                    "asked": question["body"],
                    "answer": without_on_your_behalf_note(&s(&comment["body"])),
                    "choices": [],
                }),
            ));
        }
    }
    acts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(Value::Array(acts.into_iter().map(|(_, act)| act).collect()))
}
