//! The Rust port of `packages/core/src/schemas/environmentVariables.ts`: which names may be an
//! environment variable at all (EO-485, EO-487).
//!
//! A faithful translation: `Object.entries` and `Object.fromEntries` are read with JS
//! semantics (`eo_js`), so a string's code units and an array's indexes are entries too, and
//! integer-like keys come first.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Map, Value, json};

/// The names EO sets for a run itself, exactly.
const RESERVED_NAMES: [&str; 2] = ["PATH", "HOME"];

/// The names EO sets when it starts an agent's backend (EO-487).
const BACKEND_NAMES: [&str; 5] = [
    "ANTHROPIC_API_KEY",
    "CODEX_HOME",
    "CLAUDE_CODE_DISABLE_AUTO_MEMORY",
    "CLAUDE_CODE_FORK_SUBAGENT",
    "CLAUDE_CODE_ENABLE_FINE_GRAINED_TOOL_STREAMING",
];

/// The prefix of every variable EO sets for its own use.
const RESERVED_PREFIX: &str = "EO_";

fn problem(name: &str) -> Option<String> {
    let upper = name.to_uppercase();
    if RESERVED_NAMES.contains(&upper.as_str()) {
        return Some(format!(
            "EO sets {name} itself for every run, so it cannot be an environment variable here."
        ));
    }
    if upper.starts_with(RESERVED_PREFIX) {
        return Some(format!(
            "Names starting {RESERVED_PREFIX} are EO's own: EO sets them itself for a run, so {name} cannot be an environment variable here."
        ));
    }
    if BACKEND_NAMES.contains(&upper.as_str()) {
        return Some(format!(
            "EO sets {name} itself when it starts an agent's backend, so it cannot be an environment variable here."
        ));
    }
    None
}

/// Port of `reservedEnvironmentVariableProblem` (`packages/core/src/schemas/environmentVariables.ts:79`).
pub fn reserved_environment_variable_problem(name: String) -> Result<Value, String> {
    Ok(problem(&name).map_or(Value::Null, Value::String))
}

/// A key JS orders before the others: an array index, ascending.
/// (Copied from `rust/core-itemextensions-rs`.)
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// A property defined on an object, in JS property order.
/// (Copied from `rust/core-itemextensions-rs`.)
fn define(object: &mut Map<String, Value>, key: String, value: Value) {
    if let Some(slot) = object.get_mut(&key) {
        *slot = value;
        return;
    }
    let at = array_index(&key).map_or(object.len(), |n| {
        object
            .keys()
            .take_while(|k| array_index(k).is_some_and(|m| m < n))
            .count()
    });
    object.shift_insert(at, key, value);
}

/// `Object.entries(value)`: own enumerable properties, an array's and a string's by index.
fn entries(value: &Js<'_>) -> Result<Vec<(String, Value)>, String> {
    let mut ordered = Map::new();
    match value.kind() {
        Kind::Undefined | Kind::Null => {
            return Err("TypeError: Cannot convert undefined or null to object".into());
        }
        Kind::Object(o) => o
            .iter()
            .for_each(|(k, v)| define(&mut ordered, k.clone(), v.clone())),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, v)| define(&mut ordered, i.to_string(), v.clone())),
        Kind::String(u) => u.iter().enumerate().for_each(|(i, unit)| {
            let s = String::from_utf16(&[*unit])
                .map_or_else(|_| json!({ "$utf16": [unit] }), Value::String);
            define(&mut ordered, i.to_string(), s);
        }),
        Kind::Bool(_) | Kind::Number(_) => {}
    }
    Ok(ordered.into_iter().collect())
}

/// Port of `withoutReservedEnvironmentVariables` (`packages/core/src/schemas/environmentVariables.ts:102`).
pub fn without_reserved_environment_variables(variables: Value) -> Result<Value, String> {
    let mut kept = Map::new();
    for (name, value) in entries(&Js::of(&variables))? {
        if problem(&name).is_none() {
            define(&mut kept, name, value);
        }
    }
    Ok(Value::Object(kept))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_names_are_refused_without_regard_to_case() {
        assert_eq!(
            problem("Path").as_deref(),
            Some(
                "EO sets Path itself for every run, so it cannot be an environment variable here."
            )
        );
        assert!(problem("eo_token").is_some_and(|p| p.starts_with("Names starting EO_")));
        assert!(problem("codex_home").is_some_and(|p| p.contains("agent's backend")));
        assert_eq!(
            reserved_environment_variable_problem("MY_VAR".into()).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn a_run_is_given_only_names_that_are_not_eos() {
        let vars = json!({ "b": "1", "HOME": "/h", "2": "x", "EO_X": "y", "a": "z" });
        let out = without_reserved_environment_variables(vars).unwrap();
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            r#"{"2":"x","b":"1","a":"z"}"#
        );
        assert_eq!(
            without_reserved_environment_variables(json!("ab")).unwrap(),
            json!({ "0": "a", "1": "b" })
        );
        assert_eq!(
            without_reserved_environment_variables(json!(3)).unwrap(),
            json!({})
        );
        assert!(without_reserved_environment_variables(Value::Null).is_err());
    }
}
