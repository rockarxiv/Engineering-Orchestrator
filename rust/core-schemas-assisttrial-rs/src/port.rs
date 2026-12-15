//! The Rust port of `packages/core/src/schemas/assistTrial.ts`: what is wrong with a trial
//! plan as a plan of its draft (EO-587).
//!
//! The schemas stay in TypeScript; `trialPlanProblems` is the one function the file exports.
//! A faithful translation: values are read with JS semantics (`eo_js`), `Map` and `Set` keys
//! compare as JS compares them (SameValueZero, objects by identity), and `for...of` walks an
//! array, a string's code points, or a `Set`/`Map` marker as JS would.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// A `Map`/`Set` key under SameValueZero: NaN is itself, `-0` is `0`, objects by identity.
/// (Copied from `rust/archive-rs`.)
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Undefined,
    Null,
    Bool(bool),
    Num(u64),
    Str(Vec<u16>),
    Ref(usize),
}

fn key(value: &Js<'_>) -> Key {
    match value.kind() {
        Kind::Undefined => Key::Undefined,
        Kind::Null => Key::Null,
        Kind::Bool(b) => Key::Bool(b),
        Kind::Number(n) => Key::Num(if n.is_nan() { f64::NAN } else { n + 0.0 }.to_bits()),
        Kind::String(units) => Key::Str(units),
        Kind::Array(_) | Kind::Object(_) => {
            Key::Ref(value.json().map_or(0, |v| std::ptr::from_ref(v).addr()))
        }
    }
}

/// `for (const each of value)`: arrays, a `Set`'s elements, a `Map`'s pairs, a string's code
/// points. (Copied from `rust/core-itemtypeauthoring-rs`.)
fn iterate<'v>(value: &Js<'v>, name: &str) -> Result<Vec<Js<'v>>, String> {
    let marker = value
        .input_json()
        .and_then(Value::as_object)
        .filter(|o| o.len() == 1)
        .and_then(|o| o.get("$set").or_else(|| o.get("$map")))
        .and_then(Value::as_array);
    if let Some(items) = marker {
        return Ok(items.iter().map(Js::of).collect());
    }
    match (value.input_json(), value.kind()) {
        (Some(Value::Array(a)), _) => Ok(a.iter().map(Js::of).collect()),
        (_, Kind::String(u)) => Ok(char::decode_utf16(u.iter().copied())
            .map(|c| {
                Js::owned(c.map_or_else(
                    |e| json!({ "$utf16": [e.unpaired_surrogate()] }),
                    |c| Value::String(c.to_string()),
                ))
            })
            .collect()),
        _ => Err(format!("TypeError: {name} is not iterable")),
    }
}

/// `list.map(read)`, with the receiver's errors.
fn map_list<'v, T>(
    list: &'v Js<'_>,
    name: &str,
    read: impl FnMut(&'v Value) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    list.array_for("map", name)?.iter().map(read).collect()
}

/// `` `"${key}"` `` for each key, joined with ", ".
fn quoted(keys: &[Js<'_>]) -> String {
    keys.iter()
        .map(|k| format!("\"{}\"", k.to_js_string()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Port of `trialPlanProblems` (`packages/core/src/schemas/assistTrial.ts:146`).
pub fn trial_plan_problems(draft: Value, plan: Value) -> Result<Vec<String>, String> {
    let (draft, plan) = (Js::of(&draft), Js::of(&plan));
    let mut problems = Vec::new();
    let draft_steps = draft.get("steps")?;
    let pairs = map_list(&draft_steps, "draft.steps", |step| {
        Ok((key(&Js::of(step).get("id")?), step))
    })?;
    let steps: HashMap<Key, &Value> = pairs.into_iter().collect();
    for item in iterate(&plan.get("items")?, "plan.items")? {
        let expected = key(&item.get("expected")?.get("stepId")?);
        if !steps.contains_key(&expected) {
            problems.push(format!(
                "The test item \"{}\" is expected to end on \"{}\", which is not a step of the draft.",
                item.get("key")?.to_js_string(),
                item.get("expected")?.get("stepId")?.to_js_string()
            ));
        }
    }
    let plan_steps = plan.get("steps")?;
    let planned: HashSet<Key> = map_list(&plan_steps, "plan.steps", |entry| {
        Ok(key(&Js::of(entry).get("stepId")?))
    })?
    .into_iter()
    .collect();
    for entry in iterate(&plan_steps, "plan.steps")? {
        let Some(step) = steps.get(&key(&entry.get("stepId")?)).map(|s| Js::of(s)) else {
            problems.push(format!(
                "The trial plan gives a mode to \"{}\", which is not a step of the draft.",
                entry.get("stepId")?.to_js_string()
            ));
            continue;
        };
        if !entry.get("mode")?.is_str("real")
            && (step.get("type")?.is_str("user") || step.get("isTerminal")?.truthy())
        {
            let what = if step.get("isTerminal")?.truthy() {
                "is where work ends"
            } else {
                "is a person's step"
            };
            problems.push(format!(
                "\"{}\" {what} and runs nothing, so it cannot be {}; plan it as real.",
                step.get("name")?.to_js_string(),
                entry.get("mode")?.to_js_string()
            ));
        }
        if !entry.get("mode")?.is_str("mocked") {
            continue;
        }
        let step_id = step.get("id")?;
        let declared = draft
            .get("routes")?
            .filter("draft.routes", |route| {
                Ok(route.get("fromStepId")?.strict_eq(&step_id))
            })?
            .into_iter()
            .map(|route| Ok(Js::owned(Js::of(route).get("resultKey")?.to_value())))
            .collect::<Result<Vec<_>, String>>()?;
        for mock in iterate(&entry.get("mocks")?, "entry.mocks")? {
            let result_key = key(&mock.get("resultKey")?);
            if !declared.iter().any(|k| key(k) == result_key) {
                let tail = if declared.is_empty() {
                    " — it has no route out of it.".to_owned()
                } else {
                    format!(" — it declares {}.", quoted(&declared))
                };
                problems.push(format!(
                    "\"{}\" is mocked to report \"{}\" for \"{}\", which it does not declare{tail}",
                    step.get("name")?.to_js_string(),
                    mock.get("resultKey")?.to_js_string(),
                    mock.get("item")?.to_js_string()
                ));
            }
        }
    }
    for step in iterate(&draft_steps, "draft.steps")? {
        if step.get("type")?.is_str("user")
            || step.get("isTerminal")?.truthy()
            || planned.contains(&key(&step.get("id")?))
        {
            continue;
        }
        problems.push(format!(
            "\"{}\" runs something and the trial plan gives it no mode; say whether it runs real, redirected or mocked, and why.",
            step.get("name")?.to_js_string()
        ));
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Value {
        json!({
            "steps": [
                { "id": "fix", "name": "Fix", "type": "agent", "isTerminal": false },
                { "id": "check", "name": "Check", "type": "user", "isTerminal": false },
                { "id": "done", "name": "Done", "type": "user", "isTerminal": true },
            ],
            "routes": [{ "fromStepId": "fix", "resultKey": "done" }],
        })
    }

    #[test]
    fn a_fitting_plan_has_no_problems() {
        let plan = json!({
            "items": [{ "key": "a", "expected": { "stepId": "done" } }],
            "steps": [{ "stepId": "fix", "mode": "mocked", "mocks": [{ "item": "a", "resultKey": "done" }] }],
        });
        assert!(trial_plan_problems(draft(), plan).unwrap().is_empty());
    }

    #[test]
    fn each_misfit_is_named() {
        let plan = json!({
            "items": [{ "key": "a", "expected": { "stepId": "nope" } }],
            "steps": [
                { "stepId": "done", "mode": "redirected", "mocks": [] },
                { "stepId": "ghost", "mode": "real", "mocks": [] },
            ],
        });
        let problems = trial_plan_problems(draft(), plan).unwrap();
        assert_eq!(problems.len(), 4);
        assert!(problems[0].contains("\"nope\", which is not a step"));
        assert!(problems[1].starts_with("\"Done\" is where work ends"));
        assert!(problems[2].contains("\"ghost\""));
        assert!(problems[3].starts_with("\"Fix\" runs something"));
        let mocked = json!({
            "items": [],
            "steps": [{ "stepId": "fix", "mode": "mocked", "mocks": [{ "item": "a", "resultKey": "x" }] }],
        });
        let problems = trial_plan_problems(draft(), mocked).unwrap();
        assert!(problems[0].ends_with("it declares \"done\"."));
    }

    #[test]
    fn malformed_inputs_throw_as_js() {
        let err = trial_plan_problems(json!({}), json!({})).unwrap_err();
        assert_eq!(
            err,
            "TypeError: Cannot read properties of undefined (reading 'map')"
        );
        let err = trial_plan_problems(draft(), json!({})).unwrap_err();
        assert_eq!(err, "TypeError: plan.items is not iterable");
        let sets = json!({ "items": { "$set": [] }, "steps": [] });
        assert!(trial_plan_problems(draft(), sets).is_ok());
    }
}
