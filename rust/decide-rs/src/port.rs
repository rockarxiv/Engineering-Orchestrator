//! The Rust port of `packages/engine/src/decide.ts`: a person deciding on a human step,
//! judged before anything is written.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::Value;

/// `value.trim() === ""`: throws as JS does when `value` is not a string.
fn trims_to_empty(value: &Js<'_>, name: &str) -> Result<bool, String> {
    match value.kind() {
        Kind::String(units) => Ok(units
            .iter()
            .all(|&u| char::from_u32(u32::from(u)).is_some_and(is_js_whitespace))),
        Kind::Undefined | Kind::Null => value.get("trim").map(|_| false),
        _ => Err(format!("TypeError: {name}.trim is not a function")),
    }
}

/// `approved (Approve)` — the key a caller has to send, and the words a person reads.
fn describe_result(result: &Js<'_>) -> Result<Js<'static>, String> {
    let (key, label) = (result.get("key")?, result.get("label")?);
    Ok(Js::owned(if label.strict_eq(&key) {
        key.to_value()
    } else {
        Value::String(format!("{} ({})", key.to_js_string(), label.to_js_string()))
    }))
}

/// What acts on this step, named the way the person configuring it named it.
fn describe_actor(step: &Js<'_>) -> Result<&'static str, String> {
    let kind = step.get("type")?;
    Ok(if kind.is_str("agent") {
        "dispatched to an agent"
    } else if kind.is_str("module") {
        "run by a module"
    } else {
        "run by EO itself"
    })
}

/// Port of `decisionRefusal` (`packages/engine/src/decide.ts:36`).
pub fn decision_refusal(input: Value) -> Result<Option<String>, String> {
    let input = Js::of(&input);
    let step = input.destructure("step")?;
    let result_key = input.destructure("resultKey")?;
    let comment = input.destructure("comment")?;

    if step.is_undefined() {
        return Ok(Some(
            "This item is not on a pipeline step, so there is nothing to decide. Nothing has changed."
                .into(),
        ));
    }

    // An agent step reports its own result, and a builtin or a module declares what it can
    // return: a person pressing a button there would answer a question asked of something else.
    if !step.get("type")?.is_str("user") {
        return Ok(Some(format!(
            "\"{}\" is not a step a person decides on — it is {}, which reports its own result. Nothing has changed.",
            step.get("name")?.to_js_string(),
            describe_actor(&step)?
        )));
    }

    let declared = step.get("results")?;
    let found = declared.find("declared", |result| {
        Ok(result.get("key")?.strict_eq(&result_key))
    })?;
    let Some(matched) = found.map(Js::of).filter(Js::truthy) else {
        let name = step.get("name")?.to_js_string();
        if declared
            .get("length")?
            .strict_eq(&Js::owned(Value::from(0)))
        {
            return Ok(Some(format!(
                "\"{name}\" declares no results, so there is nothing to decide there yet. Ask the assistant to give the step its results first. Nothing has changed."
            )));
        }
        let described = declared
            .array_for("map", "declared")?
            .iter()
            .map(|result| {
                let text = describe_result(&Js::of(result))?;
                Ok(if text.is_nullish() {
                    String::new()
                } else {
                    text.to_js_string()
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        return Ok(Some(format!(
            "\"{}\" is not one of the results \"{name}\" declares ({}). Nothing has changed.",
            result_key.to_js_string(),
            described.join(", ")
        )));
    };

    if matched.get("requiresComment")?.truthy() && trims_to_empty(&comment, "comment")? {
        return Ok(Some(format!(
            "\"{}\" needs a comment saying why — it is how the reason reaches the next step. Say what is wrong and decide again. Nothing has changed.",
            matched.get("label")?.to_js_string()
        )));
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user_step(results: Value) -> Value {
        json!({ "type": "user", "name": "Review", "results": results })
    }

    fn refuse(step: Value, key: &str, comment: &str) -> Option<String> {
        decision_refusal(json!({ "step": step, "resultKey": key, "comment": comment })).unwrap()
    }

    #[test]
    fn no_step_and_agent_steps_refuse() {
        let none = decision_refusal(json!({ "resultKey": "a", "comment": "" })).unwrap();
        assert!(
            none.unwrap()
                .starts_with("This item is not on a pipeline step")
        );
        let agent = refuse(json!({ "type": "agent", "name": "Build" }), "a", "");
        assert!(agent.unwrap().contains("it is dispatched to an agent"));
    }

    #[test]
    fn unknown_key_lists_the_declared_results() {
        let results = json!([{ "key": "ok", "label": "ok" }, { "key": "no", "label": "Reject" }]);
        let out = refuse(user_step(results), "maybe", "");
        assert_eq!(
            out.unwrap(),
            "\"maybe\" is not one of the results \"Review\" declares (ok, no (Reject)). Nothing has changed."
        );
        assert!(
            refuse(user_step(json!([])), "x", "")
                .unwrap()
                .contains("declares no results")
        );
    }

    #[test]
    fn a_required_comment_must_not_be_blank() {
        let results = json!([{ "key": "no", "label": "Reject", "requiresComment": true }]);
        assert!(refuse(user_step(results.clone()), "no", " \t").is_some());
        assert_eq!(refuse(user_step(results), "no", "because"), None);
    }

    #[test]
    fn null_step_throws() {
        assert!(
            decision_refusal(json!({ "step": null, "resultKey": "a", "comment": "" })).is_err()
        );
        assert!(decision_refusal(Value::Null).is_err());
    }
}
