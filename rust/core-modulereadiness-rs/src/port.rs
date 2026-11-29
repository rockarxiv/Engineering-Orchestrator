//! The Rust port of `packages/core/src/moduleReadiness.ts`: what a module that is not ready on
//! this machine is missing, said once for everything.
//!
//! The schemas stay in TypeScript. The values are read with JS semantics (`eo_js`): a name
//! that is not a string joins as JS's `join` and template literals print it, and the `Set` of
//! variables dedupes by SameValueZero in insertion order.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::Value;
use std::collections::HashSet;

/// A `Set` key under SameValueZero: NaN is itself, `-0` is `0`, objects by identity.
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

/// `list.map((entry) => entry[field])`.
fn map_field(list: &[&Value], field: &str) -> Result<Vec<Value>, String> {
    list.iter()
        .map(|v| Ok(Js::of(v).get(field)?.to_value()))
        .collect()
}

/// `Array.prototype.join`: `null` and `undefined` as empty, the rest by `ToString`.
fn join(list: &[Value], sep: &str) -> String {
    let text = |v: &Value| {
        let v = Js::of(v);
        if v.is_nullish() {
            String::new()
        } else {
            v.to_js_string()
        }
    };
    list.iter().map(text).collect::<Vec<_>>().join(sep)
}

fn names(list: &[Value]) -> String {
    match list.split_last() {
        Some((last, init)) if !init.is_empty() => {
            format!("{} and {}", join(init, ", "), Js::of(last).to_js_string())
        }
        _ => join(list, ""),
    }
}

/// `n === 1 ? one : many`.
fn pick<'s>(n: usize, one: &'s str, many: &'s str) -> &'s str {
    if n == 1 { one } else { many }
}

fn problems(readiness: &Js<'_>) -> Result<Vec<String>, String> {
    let mut problems = Vec::new();
    let bin = readiness.get("bin")?;
    let missing = bin.filter("readiness.bin", |b| Ok(b.get("status")?.is_str("missing")))?;
    let bins = map_field(&missing, "name")?;
    if !bins.is_empty() {
        let n = bins.len();
        problems.push(format!(
            "{} {} not installed here, or not on any PATH EO searches — install {}; EO never installs software itself",
            names(&bins),
            pick(n, "is", "are"),
            pick(n, "it", "them"),
        ));
    }
    let env = readiness.get("env")?;
    let of = |status: &str| {
        env.filter("readiness.env", |entry| {
            Ok(entry.get("status")?.is_str(status))
        })
    };
    let unset = map_field(&of("unset")?, "name")?;
    if !unset.is_empty() {
        let n = unset.len();
        problems.push(format!(
            "{} {} not set — add {} under Settings → Modules, or set {} on this step",
            names(&unset),
            pick(n, "is", "are"),
            pick(n, "it", "them"),
            pick(n, "a value", "values"),
        ));
    }
    let unreadable = map_field(&of("unreadable")?, "name")?;
    if !unreadable.is_empty() {
        let n = unreadable.len();
        problems.push(format!(
            "EO cannot read {} — {} stored by another machine or before this one's keychain was reset; set {} again",
            names(&unreadable),
            pick(n, "it was", "they were"),
            pick(n, "it", "them"),
        ));
    }
    // `flatMap` keeping the dangling entries, which is the same filter.
    let dangling = of("dangling")?;
    if !dangling.is_empty() {
        let all = map_field(&dangling, "variable")?;
        let mut seen = HashSet::new();
        let variables: Vec<Value> = all
            .iter()
            .filter(|v| seen.insert(key(&Js::of(v))))
            .cloned()
            .collect();
        let reads = dangling
            .iter()
            .map(|entry| {
                let entry = Js::of(entry);
                Ok(format!(
                    "{} from its environment variable {}",
                    entry.get("name")?.to_js_string(),
                    entry.get("variable")?.to_js_string()
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let n = variables.len();
        problems.push(format!(
            "EO is set to read {}, and {} {} missing or empty there — EO reads its environment when it starts, so set {} where EO is launched from and restart EO, or store {} instead under Settings → Modules",
            reads.join(", and "),
            names(&variables),
            pick(n, "is", "are"),
            pick(n, "it", "them"),
            pick(dangling.len(), "a value", "values"),
        ));
    }
    let withheld = map_field(&of("withheld")?, "name")?;
    if !withheld.is_empty() {
        let n = withheld.len();
        problems.push(format!(
            "this step is redirected on this trial, and {} {} set on the step but not for its trial — a redirected step is never given the step's own values or the shared ones they replace, so set {} or run the step for real",
            names(&withheld),
            pick(n, "is", "are"),
            pick(n, "a trial-only value", "trial-only values"),
        ));
    }
    Ok(problems)
}

/// Port of `moduleReadinessProblems` (`packages/core/src/moduleReadiness.ts:57`).
pub fn module_readiness_problems(readiness: Value) -> Result<Value, String> {
    Ok(Value::from(problems(&Js::of(&readiness))?))
}

/// Port of `moduleReadinessRefusal` (`packages/core/src/moduleReadiness.ts:94`).
pub fn module_readiness_refusal(module_name: String, readiness: Value) -> Result<Value, String> {
    let problems = problems(&Js::of(&readiness))?;
    if problems.is_empty() {
        return Ok(Value::Null);
    }
    Ok(Value::String(format!(
        "\"{module_name}\" was not run, because it is not ready on this machine: {}.",
        problems.join("; ")
    )))
}

/// Port of `unsetModuleEnvironment` (`packages/core/src/moduleReadiness.ts:147`).
pub fn unset_module_environment(readiness: Value) -> Result<Value, String> {
    let readiness = Js::of(&readiness);
    let env = readiness.get("env")?;
    let unset = env.filter("readiness.env", |entry| {
        Ok(!entry.get("status")?.is_str("set"))
    })?;
    Ok(Value::Array(map_field(&unset, "name")?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_kind_is_named_once() {
        let readiness = json!({
            "bin": [{ "name": "gh", "status": "missing" }, { "name": "jq", "status": "missing" }, { "name": "rg", "status": "missing" }],
            "env": [
                { "name": "A", "status": "dangling", "variable": "V" },
                { "name": "B", "status": "dangling", "variable": "V" },
                { "name": "C", "status": "set" },
            ],
        });
        let out = module_readiness_problems(readiness.clone()).unwrap();
        assert!(
            out[0]
                .as_str()
                .unwrap()
                .starts_with("gh, jq and rg are not installed")
        );
        assert!(out[1].as_str().unwrap().starts_with(
            "EO is set to read A from its environment variable V, and B from its environment variable V, and V is missing"
        ));
        assert!(
            out[1]
                .as_str()
                .unwrap()
                .ends_with("store values instead under Settings → Modules")
        );
        assert_eq!(
            unset_module_environment(readiness).unwrap(),
            json!(["A", "B"])
        );
    }

    #[test]
    fn ready_is_null_and_malformed_throws() {
        let ready = json!({ "bin": [], "env": [{ "name": "X", "status": "set" }] });
        assert_eq!(
            module_readiness_refusal("m".into(), ready).unwrap(),
            Value::Null
        );
        assert!(module_readiness_problems(Value::Null).is_err());
        assert!(module_readiness_problems(json!({ "bin": [null] })).is_err());
        assert!(unset_module_environment(json!({ "env": 3 })).is_err());
    }
}
