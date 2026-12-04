//! The Rust port of `packages/core/src/schemas/intake.ts`: the one function it exports,
//! `specFromAnswer`, which takes from a flat answer only what the type's spec shape declares.
//!
//! Values are read with JS semantics (`eo_js`): `Object.keys` throws on `null` and `undefined`
//! and lists an array's or a string's indexes, and `answer[name]` throws on a nullish answer and
//! reads a string's code units by index.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Map, Value};

/// `Object.keys(value)`.
fn object_keys(value: &Js<'_>) -> Result<Vec<String>, String> {
    Ok(match value.kind() {
        Kind::Undefined | Kind::Null => {
            return Err("TypeError: Cannot convert undefined or null to object".into());
        }
        Kind::Object(o) => o.keys().cloned().collect(),
        Kind::Array(a) => (0..a.len()).map(|i| i.to_string()).collect(),
        Kind::String(u) => (0..u.len()).map(|i| i.to_string()).collect(),
        Kind::Bool(_) | Kind::Number(_) => Vec::new(),
    })
}

/// `value[key]`, a string's code unit by index included.
fn index(value: &Js<'_>, key: &str) -> Result<Value, String> {
    let at = key.parse::<usize>().ok().filter(|i| i.to_string() == key);
    match (value.kind(), at) {
        (Kind::String(u), Some(i)) if i < u.len() => Ok(crate::js::utf16_string(&u[i..=i])),
        _ => Ok(value.get(key)?.to_value()),
    }
}

/// Port of `specFromAnswer` (`packages/core/src/schemas/intake.ts:237`).
pub fn spec_from_answer(shape: Value, answer: Value) -> Result<Value, String> {
    let shape = Js::of(&shape);
    let properties = shape.get("properties")?;
    let answer = Js::of(&answer);
    let mut spec = Map::new();
    for name in object_keys(&properties)? {
        let value = index(&answer, &name)?;
        if !Js::of(&value).is_undefined() {
            spec.insert(name, value);
        }
    }
    Ok(Value::Object(spec))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn takes_only_what_the_shape_declares() {
        let shape = json!({ "properties": { "a": {}, "b": {}, "c": {} } });
        let answer = json!({ "a": 1, "c": null, "d": 2 });
        assert_eq!(
            spec_from_answer(shape.clone(), answer),
            Ok(json!({ "a": 1, "c": null }))
        );
        let err = spec_from_answer(json!({}), json!({}))
            .err()
            .unwrap_or_default();
        assert!(err.contains("Cannot convert undefined or null to object"));
        assert!(spec_from_answer(json!(null), json!({})).is_err());
        assert!(spec_from_answer(shape, json!(null)).is_err());
        let by_index = json!({ "properties": ["x", "y", "z"] });
        assert_eq!(
            spec_from_answer(by_index.clone(), json!("ab")),
            Ok(json!({ "0": "a", "1": "b" }))
        );
        assert_eq!(
            spec_from_answer(by_index, json!([5])),
            Ok(json!({ "0": 5 }))
        );
        assert_eq!(
            spec_from_answer(json!({ "properties": 3 }), json!(null)),
            Ok(json!({}))
        );
    }
}
