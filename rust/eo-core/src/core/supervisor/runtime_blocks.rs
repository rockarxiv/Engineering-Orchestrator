//! `runtimeBlocks.ts`: a runtime that is not signed in (EO-796), or whose plan window is full
//! (EO-798), blocked on this device — the items only it could take left out of the pick, each
//! told once, and the person sent one message.
//!
//! The words are the gated port's (`desktop-supervisor-rs`, which every one of them already runs
//! as in the TypeScript, CORE.md rule 6). What is new here is the pick: `heldByBlockedRuntimes`
//! and `withoutBlockedRuntimes`, over the scheduler's input as JSON. `dispatchBlockers` is asked
//! through [`Deps`] until the supervisor's tick (S1, S5) hands it eo-engine's.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::core::store::{Outcome, Thrown};
use crate::core::unported::{Deps, is_undefined};

/// Where the one message per blocked runtime comes from; its subject is the runtime id.
pub const RUNTIME_SIGN_IN_SOURCE: &str = "runtime_sign_in";
/// The answer on that message that asks the runtime again.
pub const TRY_AGAIN_OPTION: &str = "Try again";
/// How often a blocked runtime is asked again on its own.
pub const RUNTIME_BLOCK_RECHECK_MS: u64 = 30_000;
/// Where the plan-limit message comes from.
pub const RUNTIME_LIMIT_SOURCE: &str = "runtime_limit";
/// The answer on the plan-limit message that lifts the hold before the reset.
pub const CARRY_ON_NOW_OPTION: &str = "Carry on now";
/// What a run stopped by a plan limit is told when it is carried on after the hold.
pub const LIMIT_RESUME_MESSAGE: &str = "(Your last turn was stopped because the backend's usage window was full. It has refreshed — or a person asked EO to try again — so continue from where you left off.)";

fn port<T>(answer: Result<T, String>) -> Outcome<T> {
    answer.map_err(Thrown)
}

/// `runtimeOf(agent)`: the runtime an agent runs on, or `None` for one in EO's own process.
pub fn runtime_of(agent: &Value) -> Outcome<Option<String>> {
    Ok(
        port(desktop_supervisor_rs::port::runtime_of(agent.clone()))?
            .and_then(|runtime| runtime.as_str().map(str::to_owned)),
    )
}

/// `runtimeLabel(runtime)`.
pub fn runtime_label(runtime: &str) -> Outcome<Value> {
    port(desktop_supervisor_rs::port::runtime_label(json!(runtime)))
}

/// `runtimeHoldNote(runtime)`.
pub fn runtime_hold_note(runtime: &Value) -> Outcome<String> {
    port(desktop_supervisor_rs::port::runtime_hold_note(
        runtime.clone(),
    ))
}

/// `signInStopError(message)`.
pub fn sign_in_stop_error(message: &str) -> Outcome<String> {
    port(desktop_supervisor_rs::port::sign_in_stop_error(
        message.to_owned(),
    ))
}

/// `isSignInStop(error)`.
pub fn is_sign_in_stop(error: &Value) -> Outcome<bool> {
    port(desktop_supervisor_rs::port::is_sign_in_stop(error.clone()))
}

/// `runtimeSignInStopNote(runtime, said)`.
pub fn runtime_sign_in_stop_note(runtime: &Value, said: &str) -> Outcome<String> {
    port(desktop_supervisor_rs::port::runtime_sign_in_stop_note(
        runtime.clone(),
        said.to_owned(),
    ))
}

/// `toldOfRuntimeHold(body, runtime)`.
pub fn told_of_runtime_hold(body: &str, runtime: &Value) -> Outcome<bool> {
    port(desktop_supervisor_rs::port::told_of_runtime_hold(
        body.to_owned(),
        runtime.clone(),
    ))
}

/// `runtimeSignInMessage(facts)`: `{ body, options }`.
pub fn runtime_sign_in_message(facts: &Value) -> Outcome<Value> {
    port(desktop_supervisor_rs::port::runtime_sign_in_message(
        facts.clone(),
    ))
}

/// `runtimeLimitHoldPrefix(runtime)`.
pub fn runtime_limit_hold_prefix(runtime: &Value) -> Outcome<String> {
    port(desktop_supervisor_rs::port::runtime_limit_hold_prefix(
        runtime.clone(),
    ))
}

/// `runtimeLimitHoldNote(runtime, quota, now)`.
pub fn runtime_limit_hold_note(runtime: &Value, quota: &Value, now: f64) -> Outcome<String> {
    port(desktop_supervisor_rs::port::runtime_limit_hold_note(
        runtime.clone(),
        quota.clone(),
        now,
    ))
}

/// `runtimeLimitStopNote(runtime, reason)`.
pub fn runtime_limit_stop_note(runtime: &Value, reason: &str) -> Outcome<String> {
    port(desktop_supervisor_rs::port::runtime_limit_stop_note(
        runtime.clone(),
        reason.to_owned(),
    ))
}

/// `runtimeLimitMessage(facts)`: `{ body, options }`.
pub fn runtime_limit_message(facts: &Value) -> Outcome<Value> {
    port(desktop_supervisor_rs::port::runtime_limit_message(
        facts.clone(),
    ))
}

/// The entries of a `Map` as rust/RULES.md writes one (`{"$map": [[k, v]..]}`).
fn map_entries(value: Option<&Value>) -> &[Value] {
    value
        .and_then(|map| map.get("$map"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Whether a `Set` (`{"$set": [..]}`) holds a value.
fn set_has(value: Option<&Value>, wanted: &Value) -> bool {
    value
        .and_then(|set| set.get("$set"))
        .and_then(Value::as_array)
        .is_some_and(|items| items.contains(wanted))
}

fn present(value: Option<&Value>) -> Option<&Value> {
    value.filter(|found| !found.is_null() && !is_undefined(found))
}

/// The step the scheduler would dispatch this item at: its own version's, else the live one.
fn step_of<'v>(input: &'v Value, item: &Value) -> Option<&'v Value> {
    let pipeline_id = present(item.get("pipelineId"))?;
    let step_id = present(item.get("stepId"))?;
    let bound = map_entries(input.get("stepsByItem"))
        .iter()
        .find(|entry| entry.get(0) == item.get("id"))
        .and_then(|entry| entry.get(1));
    if let Some(bound) = bound
        && bound.get("pipelineId") == Some(pipeline_id)
        && bound.get("id") == Some(step_id)
    {
        return Some(bound);
    }
    input
        .get("steps")
        .and_then(Value::as_array)?
        .iter()
        .find(|step| step.get("pipelineId") == Some(pipeline_id) && step.get("id") == Some(step_id))
}

/// `stepAgentOf(agents, step)`: the agent an `agent` step names, if it is among `agents`.
fn step_agent_of<'v>(agents: &'v [Value], step: &Value) -> Option<&'v Value> {
    if step.get("type").and_then(Value::as_str) != Some("agent") {
        return None;
    }
    let agent_id = present(step.get("agentId"))?;
    agents
        .iter()
        .find(|agent| agent.get("id") == Some(agent_id))
}

/// `heldByBlockedRuntimes(input, blocked)`: the items nothing stands between and a run but a
/// blocked runtime, each as `{ item, runtime, agents: [agent] }`. `input` is the scheduler's
/// input as JSON, the `Map`s and `Set`s as markers.
pub fn held_by_blocked_runtimes(
    deps: Deps<'_>,
    input: &Value,
    blocked: &[String],
) -> Outcome<Vec<Value>> {
    if blocked.is_empty() {
        return Ok(Vec::new());
    }
    let not_eligible: HashSet<String> = deps
        .ask("dispatchBlockers", vec![input.clone()])?
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|blocked| blocked["item"]["id"].as_str().map(str::to_owned))
        .collect();
    let agents = input
        .get("agents")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let paused = input.get("paused") == Some(&Value::Bool(true));
    let mut held = Vec::new();
    for item in input
        .get("items")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        if not_eligible.contains(id) {
            continue;
        }
        let Some(agent) = step_of(input, item).and_then(|step| step_agent_of(agents, step)) else {
            continue;
        };
        if paused && !set_has(input.get("pauseExemptRoles"), &agent["role"]) {
            continue;
        }
        let Some(runtime) = runtime_of(agent)? else {
            continue;
        };
        if !blocked.contains(&runtime) {
            continue;
        }
        held.push(json!({ "item": item, "runtime": runtime, "agents": [agent] }));
    }
    Ok(held)
}

/// `withoutBlockedRuntimes(input, blocked, held)`: the scheduler's input with the held items left
/// out of the pick, dependencies still resolved against every item.
pub fn without_blocked_runtimes(input: &Value, blocked: &[String], held: &[Value]) -> Value {
    if blocked.is_empty() {
        return input.clone();
    }
    let held_ids: HashSet<&str> = held
        .iter()
        .filter_map(|one| one["item"]["id"].as_str())
        .collect();
    let mut out: Map<String, Value> = input.as_object().cloned().unwrap_or_default();
    let items = input.get("items").cloned().unwrap_or(Value::Null);
    let dependency_items = present(input.get("dependencyItems"))
        .cloned()
        .unwrap_or_else(|| items.clone());
    out.insert("dependencyItems".into(), dependency_items);
    out.insert(
        "items".into(),
        Value::Array(
            items
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter(|item| !item["id"].as_str().is_some_and(|id| held_ids.contains(id)))
                .cloned()
                .collect(),
        ),
    );
    Value::Object(out)
}
