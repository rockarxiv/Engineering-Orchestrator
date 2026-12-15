//! The Rust port of `packages/engine/src/modulePins.ts`: a module as a pin makes it.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Map, Value, json};

/// `{ ...value }`: the own enumerable keys an object spread copies.
fn spread(value: &Js<'_>) -> Map<String, Value> {
    match value.kind() {
        Kind::Object(o) => o.clone(),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Kind::String(units) => units
            .iter()
            .enumerate()
            .map(|(i, &u)| {
                let ch = match String::from_utf16(&[u]) {
                    Ok(s) => Value::String(s),
                    Err(_) => json!({ "$utf16": [u] }),
                };
                (i.to_string(), ch)
            })
            .collect(),
        _ => Map::new(),
    }
}

/// Port of `moduleAtPin` (`packages/engine/src/modulePins.ts:29`).
pub fn module_at_pin(module: Value, version: Value, versions: Value) -> Result<Value, String> {
    let (module, version, versions) = (Js::of(&module), Js::of(&version), Js::of(&versions));
    let at = |module: Value, missing: bool| json!({ "module": module, "missing": missing });
    if version.is_nullish() || versions.is_undefined() {
        return Ok(at(module.to_value(), false));
    }
    let found = versions.find("versions", |each| {
        Ok(each.get("moduleId")?.strict_eq(&module.get("id")?)
            && each.get("number")?.strict_eq(&version))
    })?;
    let Some(found) = found.map(Js::of) else {
        return Ok(at(module.to_value(), true));
    };
    let mut pinned = spread(&module);
    pinned.insert("manifest".into(), found.get("manifest")?.to_value());
    pinned.insert("approvedAt".into(), found.get("approvedAt")?.to_value());
    Ok(at(Value::Object(pinned), false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module() -> Value {
        json!({ "id": "m", "manifest": { "name": "now" }, "approvedAt": 5, "name": "M" })
    }

    fn versions() -> Value {
        json!([
            { "moduleId": "other", "number": 1, "manifest": { "name": "x" }, "approvedAt": 1 },
            { "moduleId": "m", "number": 1, "manifest": { "name": "v1" }, "approvedAt": null },
        ])
    }

    #[test]
    fn no_pin_is_the_module_as_it_stands() {
        let out = module_at_pin(module(), Value::Null, versions()).unwrap();
        assert_eq!(out, json!({ "module": module(), "missing": false }));
        let out = module_at_pin(module(), json!(1), eo_js::undefined_value()).unwrap();
        assert_eq!(out["missing"], json!(false));
    }

    #[test]
    fn pin_takes_the_versions_manifest_and_approval() {
        let out = module_at_pin(module(), json!(1), versions()).unwrap();
        assert_eq!(
            out,
            json!({
                "module": { "id": "m", "manifest": { "name": "v1" }, "approvedAt": null, "name": "M" },
                "missing": false,
            })
        );
    }

    #[test]
    fn unknown_pin_is_missing() {
        let out = module_at_pin(module(), json!(2), versions()).unwrap();
        assert_eq!(out["missing"], json!(true));
    }

    #[test]
    fn malformed_inputs_throw() {
        assert!(module_at_pin(module(), json!(1), json!("x")).is_err());
        assert!(module_at_pin(Value::Null, json!(1), versions()).is_err());
        assert!(module_at_pin(Value::Null, json!(1), json!([])).is_ok());
    }
}
