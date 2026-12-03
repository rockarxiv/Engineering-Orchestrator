//! How one step runs for one item of a trial (EO-584), as `trials/stepModes.ts` resolves it: real,
//! redirected (its writes go to the trial's own scope), or mocked (it reports what the plan says
//! without running); and whose values a run on it reads.

use serde_json::{Value, json};

use crate::core::memory::js::{get, items, strict_eq, to_string};
use crate::core::store::Outcome;
use crate::core::unported::Deps;

/// `trialScopeOf(stepId)` (`modules/secrets.ts`): a redirected step's own scope.
fn trial_scope_of(step_id: &str) -> String {
    format!("trial:{step_id}")
}

fn nullish(value: Option<&Value>) -> bool {
    matches!(value, None | Some(Value::Null))
}

/// `trialStepMode(db, item, stepId)`.
pub fn trial_step_mode(deps: Deps<'_>, item: &Value, step_id: Option<&Value>) -> Outcome<Value> {
    let real = || json!({ "mode": "real" });
    if matches!(get(item, "trialAt"), Some(Value::Null))
        || matches!(get(item, "pipelineId"), Some(Value::Null))
        || nullish(step_id)
    {
        return Ok(real());
    }
    let plan = deps.find(
        "readTrialPlan",
        vec![get(item, "pipelineId").cloned().unwrap_or(Value::Null)],
    )?;
    let planned = plan.as_ref().and_then(|plan| {
        items(get(plan, "steps"))
            .iter()
            .find(|entry| strict_eq(get(entry, "stepId"), step_id))
    });
    let Some(planned) = planned else {
        return Ok(real());
    };
    match get(planned, "mode").and_then(Value::as_str) {
        Some("real") => Ok(real()),
        Some("redirected") => Ok(json!({ "mode": "redirected" })),
        _ => Ok(json!({
            "mode": "mocked",
            "stepId": step_id,
            "mock": items(get(planned, "mocks"))
                .iter()
                .find(|mock| strict_eq(get(mock, "itemId"), get(item, "id")))
                .cloned()
                .unwrap_or(Value::Null),
        })),
    }
}

/// `stepScopeFor(db, item, stepId)`: whose values a run on this step reads — the trial step's
/// own source's, and a redirected step's trial scope besides.
pub fn step_scope_for(deps: Deps<'_>, item: &Value, step_id: Option<&Value>) -> Outcome<Value> {
    let Some(step) = step_id.filter(|step| !step.is_null()) else {
        return Ok(json!({ "stepId": null }));
    };
    let own = if matches!(get(item, "pipelineId"), Some(Value::Null)) {
        step.clone()
    } else {
        let sources = deps.ask(
            "readTrialStepSources",
            vec![get(item, "pipelineId").cloned().unwrap_or(Value::Null)],
        )?;
        get(&sources, &to_string(step))
            .filter(|source| !source.is_null())
            .cloned()
            .unwrap_or_else(|| step.clone())
    };
    let mode = trial_step_mode(deps, item, Some(step))?;
    Ok(if mode["mode"] == "redirected" {
        json!({ "stepId": own, "trialScope": trial_scope_of(&to_string(step)) })
    } else {
        json!({ "stepId": own })
    })
}
