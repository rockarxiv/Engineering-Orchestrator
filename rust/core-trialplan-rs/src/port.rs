//! The Rust port of `packages/core/src/trialPlan.ts`: a trial plan's mocked outputs and the
//! answers to a stopped test-fix loop (EO-584, EO-586).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`). The zod schemas stay
//! in TypeScript; only the functions are ported.

#![forbid(unsafe_code)]

use eo_js::{Js, is_js_whitespace};
use serde_json::Value;

// recorded-literal: the constant MOCKED_OUTPUT_MARK from @eo/core
/// The line a mocked step's output comment opens with (EO-584).
const MOCKED_OUTPUT_MARK: &str = "**Mocked on this trial** — this step did not run.";

// recorded-literal: the constant TRIAL_STOP_CHOICES from @eo/core
/// What a person may answer when a guardrail stops a draft's test-fix loop.
const TRIAL_STOP_CHOICES: [&str; 3] = ["Keep going", "Publish anyway", "Discard"];

/// Port of `mockedOutputBody` (`packages/core/src/trialPlan.ts:119`).
pub fn mocked_output_body(
    step_name: String,
    result_key: String,
    output: String,
) -> Result<String, String> {
    let said = if output.trim_matches(is_js_whitespace).is_empty() {
        String::new()
    } else {
        format!("\n\n{output}")
    };
    Ok(format!(
        "{MOCKED_OUTPUT_MARK} The trial plan has \"{step_name}\" report `{result_key}` for this test item.{said}"
    ))
}

/// Port of `isMockedOutput` (`packages/core/src/trialPlan.ts:125`).
pub fn is_mocked_output(comment: Value) -> Result<bool, String> {
    let comment = Js::of(&comment);
    if !comment.get("authorType")?.is_str("engine") || !comment.get("kind")?.is_str("output") {
        return Ok(false);
    }
    let body = comment.get("body")?;
    if body.is_nullish() {
        body.get("startsWith")?;
    }
    match body.as_string() {
        Some(body) => Ok(body.starts_with(MOCKED_OUTPUT_MARK)),
        None => Err("TypeError: comment.body.startsWith is not a function".into()),
    }
}

/// Port of `trialStopChoiceOf` (`packages/core/src/trialPlan.ts:162`): which choice a reply to a
/// stop is, read leniently; null for anything else.
pub fn trial_stop_choice_of(reply: String) -> Result<Value, String> {
    // `reply.trim().replace(/[.!]+$/, "").replace(/\s+/g, " ").toLowerCase()`
    let trimmed = reply
        .trim_matches(is_js_whitespace)
        .trim_end_matches(['.', '!']);
    let mut said = String::with_capacity(trimmed.len());
    let mut in_space = false;
    for c in trimmed.chars() {
        if is_js_whitespace(c) {
            if !in_space {
                said.push(' ');
            }
            in_space = true;
        } else {
            said.push(c);
            in_space = false;
        }
    }
    let said = said.to_lowercase();
    Ok(TRIAL_STOP_CHOICES
        .iter()
        .find(|choice| choice.to_lowercase() == said)
        .map_or(Value::Null, |choice| Value::from(*choice)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mocked_bodies() {
        let body = mocked_output_body("Ship".into(), "done".into(), " \u{FEFF}".into()).unwrap();
        assert!(body.ends_with("report `done` for this test item."));
        let body = mocked_output_body("Ship".into(), "done".into(), "x".into()).unwrap();
        assert!(body.ends_with("item.\n\nx"));
        let engine = json!({ "authorType": "engine", "kind": "output", "body": body });
        assert!(is_mocked_output(engine).unwrap());
        assert!(!is_mocked_output(json!({ "authorType": "agent" })).unwrap());
        let odd = json!({ "authorType": "engine", "kind": "output", "body": 3 });
        assert!(is_mocked_output(odd).is_err());
        assert!(is_mocked_output(json!({ "authorType": "engine", "kind": "output" })).is_err());
    }

    #[test]
    fn stop_choices() {
        assert_eq!(
            trial_stop_choice_of("  keep \t GOING!.".into()).unwrap(),
            json!("Keep going")
        );
        assert_eq!(
            trial_stop_choice_of("discard".into()).unwrap(),
            json!("Discard")
        );
        assert_eq!(trial_stop_choice_of("Publish".into()).unwrap(), Value::Null);
    }
}
