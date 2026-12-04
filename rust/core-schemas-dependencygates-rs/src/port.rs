//! The Rust port of `packages/core/src/schemas/dependencyGates.ts`: how a caller names a
//! dependency and the rule it waits by (EO-777, EO-775).
//!
//! The schemas stay in TypeScript; these are the functions the file exports. A faithful
//! translation: values are read with JS semantics (`eo_js`), so an entry the types never
//! promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Value, json};

/// The rule a bare reference means (`FINISHED_GATE`).
fn finished_gate() -> Value {
    json!({ "wait": "finished", "step": null })
}

/// `{ wait: entry.wait, step: entry.step ?? null }`.
fn gate_of(entry: &Js<'_>) -> Result<Value, String> {
    let wait = entry.get("wait")?.to_value();
    let step = entry.get("step")?;
    let step = if step.is_nullish() {
        Value::Null
    } else {
        step.to_value()
    };
    Ok(json!({ "wait": wait, "step": step }))
}

/// Port of `dependencyOnItem` (`packages/core/src/schemas/dependencyGates.ts:59`).
pub fn dependency_on_item(entry: Value) -> Result<Value, String> {
    let entry = Js::of(&entry);
    if matches!(entry.kind(), Kind::String(_)) {
        return Ok(json!({ "reference": entry.to_value(), "gate": finished_gate() }));
    }
    let reference = entry.get("item")?.to_value();
    Ok(json!({ "reference": reference, "gate": gate_of(&entry)? }))
}

/// Port of `dependencyOnStory` (`packages/core/src/schemas/dependencyGates.ts:65`).
pub fn dependency_on_story(entry: Value) -> Result<Value, String> {
    let entry = Js::of(&entry);
    if matches!(entry.kind(), Kind::Number(_)) {
        return Ok(json!({ "story": entry.to_value(), "gate": finished_gate() }));
    }
    let story = entry.get("story")?.to_value();
    Ok(json!({ "story": story, "gate": gate_of(&entry)? }))
}

/// Port of `gateInWords` (`packages/core/src/schemas/dependencyGates.ts:75`).
pub fn gate_in_words(
    dependency_key: String,
    wait: Value,
    step_name: Option<String>,
) -> Result<String, String> {
    let wait = Js::of(&wait);
    if wait.is_str("none") {
        return Ok(format!("links to {dependency_key} without waiting for it"));
    }
    if wait.is_str("reached") {
        let step = step_name
            .as_deref()
            .unwrap_or("a step that no longer exists");
        return Ok(format!("waits for {dependency_key} to reach {step}"));
    }
    Ok(format!("waits for {dependency_key} to finish"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_references_mean_finished() {
        assert_eq!(
            dependency_on_item(json!("EO-1")).unwrap(),
            json!({ "reference": "EO-1", "gate": { "wait": "finished", "step": null } })
        );
        assert_eq!(
            dependency_on_story(json!(2)).unwrap(),
            json!({ "story": 2, "gate": { "wait": "finished", "step": null } })
        );
        let gate = json!({ "item": "EO-2", "wait": "reached", "step": "Merge" });
        assert_eq!(
            dependency_on_item(gate).unwrap()["gate"],
            json!({ "wait": "reached", "step": "Merge" })
        );
        assert!(dependency_on_story(Value::Null).is_err());
    }

    #[test]
    fn gates_in_words() {
        let words = |wait: &str, step: Option<&str>| {
            gate_in_words("EO-1".into(), json!(wait), step.map(String::from)).unwrap()
        };
        assert_eq!(words("none", None), "links to EO-1 without waiting for it");
        assert_eq!(
            words("reached", None),
            "waits for EO-1 to reach a step that no longer exists"
        );
        assert_eq!(words("reached", Some("QA")), "waits for EO-1 to reach QA");
        assert_eq!(words("finished", Some("QA")), "waits for EO-1 to finish");
    }
}
