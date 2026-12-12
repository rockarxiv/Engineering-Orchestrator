//! `supervisor/routeResult.ts`: where a result key sends its item, and what is said when it sends
//! it nowhere (KAN-144).
//!
//! Generic: a lookup in the step's routes on the item's own version (EO-327), the engine's
//! `resolveRoute` (`routing-rs`), and an escalation that parks the item when a result has no
//! route, a route asks for a person, or the destination's entry rules refuse it (invariant 8:
//! the item stops rather than being asked again every tick). Nothing here moves the item
//! (invariant 1): the answer is the move for the supervisor to make through `transitionItem`.
//!
//! `handOffModuleRefusal`, which runs the destination's module entry rules, is asynchronous and
//! stays a seam for the supervisor (W7d S5/S8).

use serde_json::{Value, json};

use super::asked::{field, found, object, same};
use crate::core::memory::js::{get, items, text, thrown};
use crate::core::store::{Outcome, comments};
use crate::core::unported::Deps;

/// `askTheHuman(db, item, body)`: the engine's own escalation, mentioning the person.
fn ask_the_human(deps: Deps<'_>, item: &Value, body: &str) -> Outcome<()> {
    comments::post_comment(
        deps.store,
        &json!({
            "itemId": field(item, "id"),
            "author": { "type": "engine" },
            "kind": "escalation",
            "body": body,
            "mentions": [{ "type": "human" }],
        }),
    )?;
    Ok(())
}

/// `routeResult(db, currentStep, steps, result, item)`: `NextStep` — `{ stepId, pipelineId,
/// resultKey? }` to move to, `{ park }` with the reason it parks on, or `null` to stay and let
/// the run finish.
pub fn route_result(
    deps: Deps<'_>,
    current_step: &Value,
    steps: &[Value],
    result: &Value,
    item: &Value,
) -> Outcome<Value> {
    let bound = found(deps.ask("boundGraphForItem", vec![item.clone()])?);
    let pipeline_id = field(current_step, "pipelineId");
    let own: Vec<Value> = match bound.as_ref().and_then(|bound| get(bound, "steps")) {
        Some(bound_steps) => items(Some(bound_steps)).to_vec(),
        None => steps.to_vec(),
    }
    .into_iter()
    .filter(|step| same(&field(step, "pipelineId"), &pipeline_id))
    .collect();
    let elsewhere: Vec<Value> = steps
        .iter()
        .filter(|step| !same(&field(step, "pipelineId"), &pipeline_id))
        .cloned()
        .collect();
    let routes = match bound.as_ref().and_then(|bound| get(bound, "routes")) {
        Some(routes) => routes.clone(),
        None => deps.ask("listRoutesForPipeline", vec![pipeline_id.clone()])?,
    };
    let outcome = routing_rs::port::resolve_route(json!({
        "step": current_step,
        "steps": own,
        "routes": routes,
        "result": result,
        "stepsElsewhere": elsewhere,
    }))
    .map_err(thrown)?;

    match text(&outcome, "kind") {
        Some("step") => {
            if let Some(refused) = hand_off_refusal(deps, item, &outcome)? {
                return Ok(json!({ "park": refused }));
            }
            let named = !result.is_null()
                && items(Some(&routes)).iter().any(|route| {
                    same(&field(route, "fromStepId"), &field(current_step, "id"))
                        && same(&field(route, "resultKey"), result)
                });
            Ok(object([
                ("stepId", field(&outcome, "stepId")),
                ("pipelineId", field(&outcome, "pipelineId")),
                (
                    "resultKey",
                    if named {
                        result.clone()
                    } else {
                        eo_js::undefined_value()
                    },
                ),
            ]))
        }
        Some("user_attention") => {
            let label = match get(&outcome, "label") {
                None | Some(Value::Null) => "This step".to_owned(),
                Some(label) => eo_js::Js::of(label).to_js_string(),
            };
            let reason = format!("{label} — the pipeline routes this result to you.");
            ask_the_human(deps, item, &reason)?;
            Ok(json!({ "park": reason }))
        }
        Some("stay") if text(&outcome, "reason") == Some("no_route") && !result.is_null() => {
            let reason = format!(
                "\"{}\" returned the result \"{}\", which has no route configured, so the ticket has not moved. Ask the assistant to add a route for it, or move the ticket yourself.",
                eo_js::Js::of(&field(current_step, "name")).to_js_string(),
                eo_js::Js::of(result).to_js_string()
            );
            ask_the_human(deps, item, &reason)?;
            Ok(json!({ "park": reason }))
        }
        _ => Ok(Value::Null),
    }
}

/// `handOffRefusal(db, item, destination)`: a route into another pipeline whose data entry rules
/// this item fails, asked with the person told; the reason to park on, or none.
pub fn hand_off_refusal(
    deps: Deps<'_>,
    item: &Value,
    destination: &Value,
) -> Outcome<Option<String>> {
    let refused = deps.ask(
        "itemEntryRefusal",
        vec![
            item.clone(),
            field(destination, "pipelineId"),
            field(destination, "stepId"),
            json!(false),
        ],
    )?;
    match found(refused) {
        None => Ok(None),
        Some(refused) => {
            park_refused_hand_off(deps, item, &eo_js::Js::of(&refused).to_js_string()).map(Some)
        }
    }
}

/// `parkRefusedHandOff(db, item, refused)`.
pub(crate) fn park_refused_hand_off(
    deps: Deps<'_>,
    item: &Value,
    refused: &str,
) -> Outcome<String> {
    let reason = format!(
        "{refused} The item has stayed where it is. Add what is missing, then move it across."
    );
    ask_the_human(deps, item, &reason)?;
    Ok(reason)
}

/// `reportedResultKey(parsedResult)`: the result a run reported, `done` where it reported none.
pub fn reported_result_key(parsed_result: &Value) -> String {
    match get(parsed_result, "result") {
        Some(Value::String(reported)) => reported.clone(),
        _ => "done".to_owned(),
    }
}
