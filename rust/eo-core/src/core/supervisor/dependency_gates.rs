//! `supervisor/dependencyGates.ts`: says so on the waiting items when a dependency that released
//! them goes back (EO-776, EO-775).
//!
//! A `reached` edge latches: once the dependency has arrived at the step the edge waits for, the
//! waiting item is released for good. A later move of the dependency back into a step it stood on
//! before first reaching the gate leaves one comment on each released dependent that has not
//! finished — no hold, no needs-attention marker (invariant 6: nothing stored). A dependent this
//! machine only mirrors is left to the record.
//!
//! `watchDependencyRegressions`, the subscription on the transition bus, is the supervisor's
//! wiring (W7d S5): it calls [`note_dependency_regression`] with each `transitionApplied`.

use serde_json::{Value, json};

use super::asked::{JsSet, field, found, same};
use crate::core::memory::js::{get, items, text};
use crate::core::store::{Outcome, comments};
use crate::core::unported::Deps;

/// `noteDependencyRegression(db, transition)`: one move of a dependency, checked against every
/// `reached` edge waiting on it.
pub fn note_dependency_regression(deps: Deps<'_>, transition: &Value) -> Outcome<()> {
    let item_id = field(transition, "itemId");
    let listed = deps.ask("listDependents", vec![item_id.clone()])?;
    let gated: Vec<&Value> = items(Some(&listed))
        .iter()
        .filter(|edge| {
            text(edge, "wait") == Some("reached") && !field(edge, "waitStepId").is_null()
        })
        .collect();
    if gated.is_empty() {
        return Ok(());
    }
    let moves = deps.ask("listTransitionsForItem", vec![item_id.clone()])?;
    let history = items(Some(&moves));
    let Some(now) = history
        .iter()
        .position(|row| same(&field(row, "id"), &field(transition, "id")))
    else {
        return Ok(());
    };
    let key = eo_js::Js::of(&item_id).to_js_string();
    let Some(dependency) = deps.get_item(&key)? else {
        return Ok(());
    };
    let to_step = field(transition, "toStepId");
    for edge in gated {
        let gate = field(edge, "waitStepId");
        if same(&to_step, &gate) {
            continue;
        }
        let mut visited = JsSet::new();
        let first_from = history.first().map(|first| field(first, "fromStepId"));
        if first_from.as_ref().is_some_and(|from| same(from, &gate)) {
            continue;
        }
        if let Some(from) = first_from
            && eo_js::Js::of(&from).truthy()
        {
            visited.add(from);
        }
        let mut reached_at = None;
        for (index, row) in history.iter().enumerate() {
            if same(&field(row, "toStepId"), &gate) {
                reached_at = Some(index);
                break;
            }
            visited.add(field(row, "toStepId"));
        }
        let Some(reached_at) = reached_at else {
            continue;
        };
        if reached_at >= now || !visited.has(&to_step) {
            continue;
        }
        let dependent_id = eo_js::Js::of(&field(edge, "itemId")).to_js_string();
        let Some(dependent) = deps.get_item(&dependent_id)? else {
            continue;
        };
        let finished = deps.ask("isFinishedOnItsVersion", vec![dependent.clone()])?;
        if eo_js::Js::of(&finished).truthy()
            || deps
                .store
                .is_replica(get(&dependent, "id").and_then(Value::as_str))
        {
            continue;
        }
        let gate_name = found(deps.ask("getStep", vec![gate.clone()])?)
            .and_then(|step| get(&step, "name").cloned())
            .filter(|name| !name.is_null())
            .map_or_else(
                || "the step it was waiting for".to_owned(),
                |name| eo_js::Js::of(&name).to_js_string(),
            );
        let step_name = found(deps.ask("getStep", vec![to_step.clone()])?)
            .and_then(|step| get(&step, "name").cloned())
            .filter(|name| !name.is_null())
            .unwrap_or_else(|| to_step.clone());
        let step_name = eo_js::Js::of(&step_name).to_js_string();
        let key = eo_js::Js::of(&field(&dependency, "key")).to_js_string();
        comments::post_comment(
            deps.store,
            &json!({
                "itemId": field(&dependent, "id"),
                "author": { "type": "engine" },
                "body": format!(
                    "{key} has gone back to \"{step_name}\", a step it was on before it first reached \"{gate_name}\". This ticket stopped waiting for {key} when it reached \"{gate_name}\", so it carries on and is not held again — but what it builds on from {key} may still change."
                ),
            }),
        )?;
    }
    Ok(())
}
