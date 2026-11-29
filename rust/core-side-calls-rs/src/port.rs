//! The Rust port of `packages/core/src/side-calls.ts`: which model a consolidation side call
//! runs on, the spend line a purpose is listed under, and micro-cents as whole cents.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. The Zod schemas stay in
//! TypeScript.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::{Value, json};

/// `CONSOLIDATION_OVERRIDE_KEYS.model`.
const OVERRIDE_MODEL_KEY: &str = "consolidationModel";
/// `CONSOLIDATION_OVERRIDE_KEYS.reasoningEffort`.
const OVERRIDE_EFFORT_KEY: &str = "consolidationReasoningEffort";

/// `SIDE_CALL_SPEND_GROUPS`, in its key order: each group and the purposes listed under it.
const SIDE_CALL_SPEND_GROUPS: [(&str, &[&str]); 2] = [
    (
        "memory_upkeep",
        &[
            "memory_select",
            "memory_extract",
            "memory_consolidate",
            "learning_review",
        ],
    ),
    ("suggested_replies", &["prompt_suggestion"]),
];

/// Micro-cents in a cent (EO-510).
const MICROCENTS_PER_CENT: f64 = 1_000_000.0;

/// `s.trim()` over UTF-16 code units (every JS whitespace is in the BMP).
fn trim_units(units: &[u16]) -> &[u16] {
    let ws = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(is_js_whitespace);
    let start = units.iter().position(|u| !ws(u)).unwrap_or(units.len());
    let end = units.iter().rposition(|u| !ws(u)).map_or(start, |i| i + 1);
    &units[start..end]
}

/// One override field from an agent's config: a non-empty string, trimmed, or null.
fn override_field(config: &Js<'_>, key: &str) -> Result<Option<Value>, String> {
    let value = config.get(key)?;
    Ok(match value.kind() {
        Kind::String(u) if !trim_units(&u).is_empty() => {
            Some(crate::js::utf16_string(trim_units(&u)))
        }
        _ => None,
    })
}

/// Port of `sideCallModelOfSystemAgent` (`packages/core/src/side-calls.ts:87`).
pub fn side_call_model_of_system_agent(agent: Value, config: Value) -> Result<Value, String> {
    let (agent, config) = (Js::of(&agent), Js::of(&config));
    let model = match override_field(&config, OVERRIDE_MODEL_KEY)? {
        Some(v) => v,
        None => agent.get("model")?.to_value(),
    };
    let reasoning_effort = match override_field(&config, OVERRIDE_EFFORT_KEY)? {
        Some(v) => v,
        None => agent.get("reasoningEffort")?.to_value(),
    };
    Ok(json!({ "model": model, "reasoningEffort": reasoning_effort }))
}

/// Port of `spendGroupOf` (`packages/core/src/side-calls.ts:137`).
pub fn spend_group_of(purpose: Value) -> Result<Value, String> {
    let purpose = Js::of(&purpose);
    for (group, purposes) in SIDE_CALL_SPEND_GROUPS {
        if purposes.iter().any(|p| purpose.is_str(p)) {
            return Ok(Value::from(group));
        }
    }
    // Unreachable while every purpose is in a group, which the test holds.
    Ok(Value::from("memory_upkeep"))
}

/// Port of `centsOfMicrocents` (`packages/core/src/side-calls.ts:154`).
pub fn cents_of_microcents(microcents: f64) -> Result<f64, String> {
    Ok(crate::js::math_round(microcents / MICROCENTS_PER_CENT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_takes_each_field_it_sets() {
        let agent = json!({ "model": "m", "reasoningEffort": "low" });
        let out = side_call_model_of_system_agent(
            agent.clone(),
            json!({ "consolidationModel": "  big  ", "consolidationReasoningEffort": " " }),
        )
        .unwrap();
        assert_eq!(out, json!({ "model": "big", "reasoningEffort": "low" }));
        assert!(side_call_model_of_system_agent(agent, Value::Null).is_err());
    }

    #[test]
    fn override_set_skips_the_agent() {
        let config = json!({ "consolidationModel": "a", "consolidationReasoningEffort": "b" });
        assert!(side_call_model_of_system_agent(Value::Null, config).is_ok());
    }

    #[test]
    fn spend_groups() {
        assert_eq!(
            spend_group_of(json!("prompt_suggestion")).unwrap(),
            json!("suggested_replies")
        );
        assert_eq!(spend_group_of(json!(7)).unwrap(), json!("memory_upkeep"));
    }

    #[test]
    fn cents_round_half_up() {
        assert_eq!(cents_of_microcents(1_500_000.0).unwrap(), 2.0);
        assert_eq!(cents_of_microcents(-2_500_000.0).unwrap(), -2.0);
        assert!(cents_of_microcents(-1.0).unwrap().is_sign_negative());
    }
}
