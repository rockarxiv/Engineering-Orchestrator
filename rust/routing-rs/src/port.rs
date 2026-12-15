//! The Rust port of `packages/engine/src/routing.ts`: where a step's result sends an item.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::{Js, gt, sort_by_number_field};
use serde_json::{Value, json};

const USER_ATTENTION_TARGET: &str = "user_attention";
const TERMINAL_TARGET: &str = "terminal";
// recorded-literal: the constant `UNCHANGED_SINCE_APPROVAL_RESULT` from @eo/core
const UNCHANGED_SINCE_APPROVAL_RESULT: &str = "unchanged_since_approval";

/// Routes leaving `step_id`, by position.
fn leaving<'v>(
    routes: &'v Js<'_>,
    step_id: impl Fn() -> Result<Js<'static>, String>,
) -> Result<Vec<&'v Value>, String> {
    let mut outgoing = routes.filter("routes", |route| {
        let from = route.get("fromStepId")?;
        Ok(from.strict_eq(&step_id()?))
    })?;
    sort_by_number_field(&mut outgoing, "position")?;
    Ok(outgoing)
}

fn first_by_position(mut items: Vec<&Value>) -> Result<Option<&Value>, String> {
    sort_by_number_field(&mut items, "position")?;
    Ok(items.first().copied())
}

/// Both halves of a destination, since the step alone no longer says where it is.
fn arrive_at(step: &Js<'_>) -> Result<Value, String> {
    Ok(json!({
        "kind": "step",
        "stepId": step.get("id")?.to_value(),
        "pipelineId": step.get("pipelineId")?.to_value(),
    }))
}

fn stay(reason: &str) -> Value {
    json!({ "kind": "stay", "reason": reason })
}

fn next_by_position(step: &Js<'_>, steps: &Js<'_>) -> Result<Value, String> {
    let later = steps.filter("steps", |candidate| {
        Ok(gt(&candidate.get("position")?, &step.get("position")?))
    })?;
    match first_by_position(later)? {
        Some(next) => arrive_at(&Js::of(next)),
        None => Ok(stay("no_route")),
    }
}

/// Port of `resolveRoute` (`packages/engine/src/routing.ts:57`).
pub fn resolve_route(input: Value) -> Result<Value, String> {
    let input = Js::of(&input);
    let step = input.destructure("step")?;
    let steps = input.destructure("steps")?;
    let routes = input.destructure("routes")?;
    let result = input.destructure("result")?;
    let elsewhere = input.destructure_or("stepsElsewhere", json!([]))?;

    let outgoing = leaving(&routes, || Ok(Js::owned(step.get("id")?.to_value())))?;
    if outgoing.is_empty() {
        return next_by_position(&step, &steps);
    }

    let matched = match (result.is_null(), outgoing.len()) {
        (true, 1) => Some(outgoing[0]),
        (true, _) => None,
        (false, _) => outgoing
            .iter()
            .map(|route| Ok((*route, Js::of(route).get("resultKey")?.strict_eq(&result))))
            .collect::<Result<Vec<_>, String>>()?
            .into_iter()
            .find_map(|(route, hit)| hit.then_some(route)),
    };
    let Some(matched) = matched.map(Js::of).filter(Js::truthy) else {
        return Ok(stay("no_route"));
    };

    let target = matched.get("target")?;
    if target.is_str(USER_ATTENTION_TARGET) {
        return Ok(json!({ "kind": "user_attention", "label": matched.get("label")?.to_value() }));
    }
    if target.is_str(TERMINAL_TARGET) {
        let terminals = steps.filter("steps", |candidate| {
            Ok(candidate.get("isTerminal")?.truthy())
        })?;
        return match first_by_position(terminals)? {
            Some(terminal) => arrive_at(&Js::of(terminal)),
            None => Ok(stay("no_terminal")),
        };
    }

    let is_target = |candidate: &Js<'_>| Ok(candidate.get("id")?.strict_eq(&target));
    let found = match steps.find("steps", is_target)? {
        Some(here) => Some(here),
        None => elsewhere.find("stepsElsewhere", is_target)?,
    };
    match found.map(Js::of).filter(Js::truthy) {
        Some(step) => arrive_at(&step),
        None => Ok(stay("no_route")),
    }
}

/// Port of `declaredResults` (`packages/engine/src/routing.ts:113`).
pub fn declared_results(step_id: Value, routes: Value) -> Result<Value, String> {
    let routes = Js::of(&routes);
    let outgoing = leaving(&routes, || Ok(Js::owned(step_id.clone())))?;
    Ok(Value::Array(outgoing.into_iter().cloned().collect()))
}

/// Port of `resultUnlessUnchangedSinceApproval` (`packages/engine/src/routing.ts:143`).
pub fn result_unless_unchanged_since_approval(input: Value) -> Result<Value, String> {
    let input = Js::of(&input);
    let reported = input.destructure("reported")?;
    let step_id = input.destructure("stepId")?;
    let routes = input.destructure("routes")?;
    let revision = input.destructure("revision")?;
    let approved = input.destructure("approvedRevision")?;
    if revision.is_null() || approved.is_null() || !revision.strict_eq(&approved) {
        return Ok(reported.to_value());
    }
    let routed = routes.some("routes", |route| {
        Ok(route.get("fromStepId")?.strict_eq(&step_id)
            && route
                .get("resultKey")?
                .is_str(UNCHANGED_SINCE_APPROVAL_RESULT))
    })?;
    Ok(if routed {
        Value::from(UNCHANGED_SINCE_APPROVAL_RESULT)
    } else {
        reported.to_value()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, position: i64, terminal: bool) -> Value {
        json!({ "id": id, "pipelineId": "p", "position": position, "isTerminal": terminal })
    }

    #[test]
    fn no_declared_results_walks_by_position() {
        let out = resolve_route(json!({
            "step": step("a", 1, false),
            "steps": [step("c", 3, false), step("b", 2, false), step("a", 1, false)],
            "routes": [], "result": null,
        }))
        .unwrap();
        assert_eq!(
            out,
            json!({ "kind": "step", "stepId": "b", "pipelineId": "p" })
        );
    }

    #[test]
    fn unmatched_key_stays() {
        let out = resolve_route(json!({
            "step": step("a", 1, false), "steps": [],
            "routes": [{ "fromStepId": "a", "resultKey": "ok", "target": "b", "position": 0 }],
            "result": "nope",
        }))
        .unwrap();
        assert_eq!(out, stay("no_route"));
    }

    #[test]
    fn terminal_resolves_on_this_pipeline() {
        let out = resolve_route(json!({
            "step": step("a", 1, false), "steps": [step("t", 9, true)],
            "routes": [{ "fromStepId": "a", "resultKey": "done", "target": "terminal", "position": 0 }],
            "result": "done", "stepsElsewhere": [step("x", 1, true)],
        }))
        .unwrap();
        assert_eq!(
            out,
            json!({ "kind": "step", "stepId": "t", "pipelineId": "p" })
        );
    }

    #[test]
    fn unchanged_since_approval_needs_a_route() {
        let routes = json!([{ "fromStepId": "s", "resultKey": UNCHANGED_SINCE_APPROVAL_RESULT }]);
        let base = json!({ "reported": "done", "stepId": "s", "routes": routes, "revision": "r1", "approvedRevision": "r1" });
        assert_eq!(
            result_unless_unchanged_since_approval(base).unwrap(),
            json!(UNCHANGED_SINCE_APPROVAL_RESULT)
        );
        let moved = json!({ "reported": "done", "stepId": "s", "routes": [], "revision": "r1", "approvedRevision": "r1" });
        assert_eq!(
            result_unless_unchanged_since_approval(moved).unwrap(),
            json!("done")
        );
    }

    #[test]
    fn null_input_throws() {
        assert!(resolve_route(Value::Null).is_err());
        assert!(declared_results(json!("a"), json!(3)).is_err());
    }
}
