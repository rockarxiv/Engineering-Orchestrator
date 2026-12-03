//! The judgements of `roles/itemDependencies.ts` that read and write nothing but the pipeline:
//! whether a request asks for a dependency change, the step a gate waits for by name, the steps an
//! item can be waited on to reach, and `judgeGate`, which holds a requested gate to the
//! dependency's pipeline and says why where it cannot be one.
//!
//! The change itself (`judgeDependencyChange`, `applyDependencyChange`, `changeItemDependencies`,
//! `changeDependenciesOf`, `summariseDependencyChange`) and the gate warnings (`gateWarnings`,
//! `postGateWarnings`, which ask the developer pack's `reachedGateWarning`) are not here yet.

use serde_json::{Value, json};

use crate::core::store::sql::{all, bind};
use crate::core::store::{Outcome, Store};

use super::{field, template, text};

/// `asksForDependencyChange(request)`: whether anything is to be added, removed or changed.
pub fn asks_for_dependency_change(request: &Value) -> bool {
    ["add", "remove", "update"].iter().any(|key| {
        field(request, key)
            .and_then(Value::as_array)
            .is_some_and(|entries| !entries.is_empty())
    })
}

/// A live step, as far as a gate reads one: its id, name and whether the pipeline ends there.
struct Step {
    id: Value,
    name: Value,
    terminal: bool,
}

/// `listStepsForPipeline(db, pipelineId)`: the current version's steps, in position order.
fn steps_of(store: &Store, pipeline_id: &Value) -> Outcome<Vec<Step>> {
    store.read(|connection| {
        Ok(all(
            connection,
            "SELECT id, name, is_terminal FROM pipeline_steps WHERE (pipeline_steps.pipeline_id = ?1 AND pipeline_steps.retired_version IS NULL) ORDER BY pipeline_steps.position ASC",
            &[bind(pipeline_id)],
        )?
        .iter()
        .map(|row| Step {
            id: crate::core::store::sql::js(&row[0]),
            name: crate::core::store::sql::js(&row[1]),
            terminal: crate::core::store::sql::boolean(&row[2]),
        })
        .collect())
    })
}

/// `gateStepName(db, gate)`: the name of the step a `reached` gate waits for, where it still exists.
pub fn gate_step_name(store: &Store, gate: &Value) -> Outcome<Value> {
    let step = field(gate, "waitStepId").filter(|step| !step.is_null());
    match (text(gate, "wait"), step) {
        (Some("reached"), Some(step)) => store.read(|connection| {
            Ok(crate::core::store::sql::first(
                connection,
                "SELECT name FROM pipeline_steps WHERE pipeline_steps.id = ?1",
                &[bind(step)],
            )?
            .map_or(Value::Null, |row| crate::core::store::sql::js(&row[0])))
        }),
        _ => Ok(Value::Null),
    }
}

/// `waitableSteps(db, pipelineId)`: the steps an item on this pipeline can be waited on to reach —
/// every one but where it finishes.
pub fn waitable_steps(store: &Store, pipeline_id: &Value) -> Outcome<Value> {
    if pipeline_id.is_null() {
        return Ok(json!([]));
    }
    Ok(Value::Array(
        steps_of(store, pipeline_id)?
            .into_iter()
            .filter(|step| !step.terminal)
            .map(|step| json!({ "id": step.id, "name": step.name }))
            .collect(),
    ))
}

/// `judgeGate(db, dependency, request)`: `{ ok: true, gate }` or `{ ok: false, reason }`.
pub fn judge_gate(store: &Store, dependency: &Value, request: &Value) -> Outcome<Value> {
    let label = template(field(dependency, "label"));
    let pipeline = field(dependency, "pipelineId")
        .cloned()
        .unwrap_or(Value::Null);
    let asked_step = field(request, "step").filter(|step| !step.is_null());
    let step = asked_step
        .and_then(Value::as_str)
        .map(|step| crate::ported::js_trim(step).to_owned())
        .unwrap_or_default();
    let wait = field(request, "wait");
    if text(request, "wait") != Some("reached") {
        if asked_step.is_some() {
            return Ok(json!({
                "ok": false,
                "reason": format!(
                    "A step goes only with wait: \"reached\", and the rule for {label} is wait: \"{}\". Leave step out, or use wait: \"reached\" to wait for {label} to reach it.",
                    template(wait)
                ),
            }));
        }
        let gate = if text(request, "wait") == Some("none") {
            json!({ "wait": "none" })
        } else {
            json!({ "wait": "finished" })
        };
        return Ok(json!({ "ok": true, "gate": gate }));
    }
    let steps = if pipeline.is_null() {
        Vec::new()
    } else {
        steps_of(store, &pipeline)?
    };
    let usable: Vec<&Step> = steps
        .iter()
        .filter(|candidate| !candidate.terminal)
        .collect();
    let listed = if usable.is_empty() {
        "it has none that are not where it finishes".to_owned()
    } else {
        format!(
            "its steps are {}",
            usable
                .iter()
                .map(|candidate| format!("\"{}\"", template(Some(&candidate.name))))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    if pipeline.is_null() || steps.is_empty() {
        return Ok(json!({
            "ok": false,
            "reason": format!("{label} is on no pipeline, so there is no step for it to reach. Use wait: \"finished\" or wait: \"none\" for it."),
        }));
    }
    if step.is_empty() {
        return Ok(json!({
            "ok": false,
            "reason": format!("wait: \"reached\" needs the step of {label}'s pipeline to wait for, and {listed}."),
        }));
    }
    let wanted = Value::String(step.clone());
    let named = steps
        .iter()
        .find(|candidate| candidate.id == wanted)
        .or_else(|| steps.iter().find(|candidate| candidate.name == wanted))
        .or_else(|| {
            steps.iter().find(|candidate| {
                candidate.name.as_str().map(str::to_lowercase) == Some(step.to_lowercase())
            })
        });
    let Some(named) = named else {
        return Ok(json!({
            "ok": false,
            "reason": format!("{label}'s pipeline has no step \"{step}\": {listed}."),
        }));
    };
    if named.terminal {
        let name = template(Some(&named.name));
        return Ok(json!({
            "ok": false,
            "reason": format!(
                "\"{name}\" is where {label}'s pipeline finishes, so reaching it is finishing — use wait: \"finished\" (or leave wait out) to wait for {label} to finish."
            ),
        }));
    }
    Ok(json!({ "ok": true, "gate": { "wait": "reached", "stepId": named.id } }))
}
