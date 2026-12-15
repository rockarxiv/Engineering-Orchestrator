//! The Rust port of `packages/core/src/schemas/modules.ts`: a module's test shortfalls and
//! the values a step configures for it (EO-78, EO-354).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), so `Object.entries`
//! reads a string's code units and an array's indexes, `name in object` sees what the
//! prototype has, and a template literal prints a value as `String(value)` would.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, lt, number_to_string};
use serde_json::{Map, Value, json};

// recorded-literal: the constant MODULE_COVERAGE_BAR from @eo/core
const MODULE_COVERAGE_BAR: f64 = 80.0;

/// What every object inherits from `Object.prototype`, as `in` finds it.
const OBJECT_PROTOTYPE: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

/// What every array inherits from `Array.prototype`, as `in` finds it.
const ARRAY_PROTOTYPE: [&str; 40] = [
    "length",
    "at",
    "concat",
    "copyWithin",
    "fill",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "lastIndexOf",
    "pop",
    "push",
    "reverse",
    "shift",
    "unshift",
    "slice",
    "sort",
    "splice",
    "includes",
    "indexOf",
    "join",
    "keys",
    "entries",
    "values",
    "forEach",
    "filter",
    "flat",
    "flatMap",
    "map",
    "every",
    "some",
    "reduce",
    "reduceRight",
    "toLocaleString",
    "toString",
    "toReversed",
    "toSorted",
    "toSpliced",
    "with",
    "constructor",
];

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

fn unit_value(unit: u16) -> Value {
    String::from_utf16(&[unit]).map_or_else(|_| json!({ "$utf16": [unit] }), Value::String)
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
        Kind::String(u) => u
            .iter()
            .enumerate()
            .for_each(|(i, unit)| define(&mut ordered, i.to_string(), unit_value(*unit))),
        Kind::Bool(_) | Kind::Number(_) => {}
    }
    Ok(ordered.into_iter().collect())
}

/// `obj[key]` for a string key: a string's code unit by index as well.
fn prop<'v>(obj: &'v Js<'_>, key: &str) -> Result<Js<'v>, String> {
    if let Kind::String(u) = obj.kind()
        && let Some(unit) = array_index(key).and_then(|i| u.get(i as usize))
    {
        return Ok(Js::owned(unit_value(*unit)));
    }
    obj.get(key)
}

/// `key in object`, throwing as V8 does for a primitive.
fn has_in(object: &Js<'_>, key: &str) -> Result<bool, String> {
    match object.kind() {
        Kind::Object(o) => Ok(o.contains_key(key) || OBJECT_PROTOTYPE.contains(&key)),
        Kind::Array(a) => Ok(array_index(key).is_some_and(|i| (i as usize) < a.len())
            || ARRAY_PROTOTYPE.contains(&key)
            || OBJECT_PROTOTYPE.contains(&key)),
        _ => Err(format!(
            "TypeError: Cannot use 'in' operator to search for '{key}' in {}",
            object.to_js_string()
        )),
    }
}

fn reason(name: &str) -> Value {
    json!({ "reason": name })
}

/// Port of `moduleTestShortfalls` (`packages/core/src/schemas/modules.ts:502`).
pub fn module_test_shortfalls(module: Value) -> Result<Value, String> {
    let module = Js::of(&module);
    let count = module.get("testCount")?;
    let count = if count.is_nullish() {
        Js::owned(json!(0))
    } else {
        count
    };
    if count.strict_eq(&Js::owned(json!(0))) {
        return Ok(json!([reason("no_tests")]));
    }
    let run = module.get("testRun")?;
    if run.is_null() {
        return Ok(json!([{ "reason": "coverage", "lineCoverage": null }]));
    }
    let mut shortfalls = Vec::new();
    let failing = run
        .get("cases")?
        .filter("run.cases", |each| Ok(!each.get("passed")?.truthy()))?
        .into_iter()
        .map(|each| Ok(Js::of(each).get("description")?.to_value()))
        .collect::<Result<Vec<_>, String>>()?;
    if !failing.is_empty() {
        shortfalls.push(json!({ "reason": "failing", "failing": failing }));
    }
    let coverage = run.get("coverage")?;
    let lines = coverage.get("lines")?;
    let percent = lines.get("percent")?;
    if lt(&percent, &Js::owned(json!(MODULE_COVERAGE_BAR))) {
        shortfalls.push(json!({ "reason": "coverage", "lineCoverage": percent.to_value() }));
    }
    Ok(Value::Array(shortfalls))
}

/// Port of `describeModuleTestShortfall` (`packages/core/src/schemas/modules.ts:514`): no
/// case matching is `undefined`.
pub fn describe_module_test_shortfall(shortfall: Value) -> Result<Value, String> {
    let shortfall = Js::of(&shortfall);
    let why = shortfall.get("reason")?;
    let words = if why.is_str("no_tests") {
        "no tests".to_owned()
    } else if why.is_str("failing") {
        let failing = shortfall.get("failing")?;
        let length = failing.get("length")?;
        if length.strict_eq(&Js::owned(json!(1))) {
            "1 failing case".to_owned()
        } else {
            format!("{} failing cases", length.to_js_string())
        }
    } else if why.is_str("coverage") {
        let coverage = shortfall.get("lineCoverage")?;
        if coverage.is_null() {
            "coverage not measured yet".to_owned()
        } else {
            format!(
                "{}% line coverage, under {}%",
                coverage.to_js_string(),
                number_to_string(MODULE_COVERAGE_BAR)
            )
        }
    } else {
        return Ok(eo_js::undefined_value());
    };
    Ok(Value::String(words))
}

/// `typeOf`: the declared type a value would satisfy, or null.
fn type_of(value: &Js<'_>) -> Js<'static> {
    Js::owned(match value.kind() {
        Kind::String(_) => json!("string"),
        Kind::Number(_) => json!("number"),
        Kind::Bool(_) => json!("boolean"),
        _ => Value::Null,
    })
}

/// A JSON string as `JSON.stringify` writes it, lone surrogates escaped.
/// (Copied from `rust/core-pipelineversions-rs`.)
fn write_string(units: &[u16], out: &mut String) {
    out.push('"');
    for c in char::decode_utf16(units.iter().copied()) {
        match c {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\u{8}') => out.push_str("\\b"),
            Ok('\u{c}') => out.push_str("\\f"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok(c) if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            Ok(c) => out.push(c),
            Err(e) => out.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
        }
    }
    out.push('"');
}

/// `shown`: the value as a person would read it back.
fn shown(value: &Js<'_>) -> String {
    match value.kind() {
        Kind::String(u) => {
            let mut out = "the text ".to_owned();
            write_string(&u, &mut out);
            out
        }
        Kind::Number(n) => format!("the number {}", number_to_string(n)),
        Kind::Bool(b) => format!("the boolean {b}"),
        _ => "a value of none of those kinds".to_owned(),
    }
}

/// Port of `moduleInputProblems` (`packages/core/src/schemas/modules.ts:656`).
pub fn module_input_problems(manifest: Value, configured: Value) -> Result<Value, String> {
    let manifest = Js::of(&manifest);
    let configured = Js::of(&configured);
    let mut problems = Vec::new();
    for (name, declared) in entries(&manifest.get("inputs")?)? {
        let declared = Js::of(&declared);
        let value = prop(&configured, &name)?;
        if value.is_nullish() {
            continue;
        }
        let wanted = declared.get("type")?;
        if type_of(&value).strict_eq(&wanted) {
            continue;
        }
        problems.push(Value::String(format!(
            "\"{name}\" expects a {}, and this step sets {}.",
            wanted.to_js_string(),
            shown(&value)
        )));
    }
    Ok(Value::Array(problems))
}

/// Port of `declaredStepInputs` (`packages/core/src/schemas/modules.ts:677`).
pub fn declared_step_inputs(manifest: Value, configured: Value) -> Result<Value, String> {
    let manifest = Js::of(&manifest);
    let mut kept = Map::new();
    for (name, value) in entries(&Js::of(&configured))? {
        // `kept.__proto__ = value` sets the prototype rather than a property.
        if has_in(&manifest.get("inputs")?, &name)? && name != "__proto__" {
            define(&mut kept, name, value);
        }
    }
    Ok(Value::Object(kept))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortfalls_name_what_is_missing() {
        assert_eq!(
            module_test_shortfalls(json!({})).unwrap(),
            json!([{ "reason": "no_tests" }])
        );
        let module = json!({ "testCount": 2, "testRun": { "cases": [
            { "passed": true, "description": "a" }, { "passed": false, "description": "b" }
        ], "coverage": { "lines": { "percent": 64 } } } });
        let out = module_test_shortfalls(module).unwrap();
        assert_eq!(
            out,
            json!([{ "reason": "failing", "failing": ["b"] }, { "reason": "coverage", "lineCoverage": 64 }])
        );
        let words: Vec<Value> = out
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| describe_module_test_shortfall(s.clone()).unwrap())
            .collect();
        assert_eq!(
            words,
            vec![
                json!("1 failing case"),
                json!("64% line coverage, under 80%")
            ]
        );
        assert!(module_test_shortfalls(json!({ "testCount": 1, "testRun": {} })).is_err());
        assert_eq!(
            describe_module_test_shortfall(json!({ "reason": "x" })).unwrap(),
            eo_js::undefined_value()
        );
    }

    #[test]
    fn inputs_are_held_to_their_declared_types() {
        let manifest = json!({ "inputs": { "n": { "type": "number" }, "s": { "type": "string" }, "b": { "type": "boolean" } } });
        let configured = json!({ "n": "9\n", "s": 8, "b": [1], "x": 1 });
        assert_eq!(
            module_input_problems(manifest.clone(), configured.clone()).unwrap(),
            json!([
                "\"n\" expects a number, and this step sets the text \"9\\n\".",
                "\"s\" expects a string, and this step sets the number 8.",
                "\"b\" expects a boolean, and this step sets a value of none of those kinds."
            ])
        );
        assert_eq!(
            declared_step_inputs(manifest, configured).unwrap(),
            json!({ "n": "9\n", "s": 8, "b": [1] })
        );
        let kept = declared_step_inputs(json!({ "inputs": {} }), json!({ "toString": 1, "y": 2 }))
            .unwrap();
        assert_eq!(kept, json!({ "toString": 1 }));
        assert!(declared_step_inputs(json!({}), json!({ "a": 1 })).is_err());
        assert_eq!(
            declared_step_inputs(json!(null), json!({})).unwrap(),
            json!({})
        );
    }
}
