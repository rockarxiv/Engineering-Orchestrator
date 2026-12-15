//! `specIssues(shape, spec)` (`@eo/core`'s `specShape.ts`): what a type's spec shape says is wrong
//! with a spec, in Ajv's words.
//!
//! The TypeScript compiles the shape with Ajv (`allErrors: true, strict: false`) and maps each of
//! its errors to a path and a message (`issueFromAjv`). A spec shape is a narrow document
//! (`SpecShapeSchema`: an object of `string`, `number`, `boolean` and `array` properties, with
//! `items`, `enum`, `required`, and annotations), so this is Ajv for the keywords such a document
//! holds — `type`, `enum`, `const`, `required`, `properties`, `items`, and the lengths the
//! developer pack's story and bug shapes hold, `minLength`, `maxLength`, `minItems`, `maxItems`
//! (W8 LA-1) — in Ajv's order (its
//! untyped keywords, then each type's group, a type error before the keywords where the schema has
//! none for its own type and in that group's `else` where it has some) and with Ajv's messages.
//! Ajv's annotations and keywords it does not know are ignored, as `strict: false` ignores them; a
//! validation keyword Ajv knows and this does not is refused rather than skipped.

use serde_json::{Map, Value, json};

use crate::core::store::{Outcome, Thrown};

use super::thrown;

/// Ajv's validation and applicator keywords this does not implement.
const UNPORTED: [&str; 33] = [
    "$ref",
    "$dynamicRef",
    "$recursiveRef",
    "maximum",
    "minimum",
    "exclusiveMaximum",
    "exclusiveMinimum",
    "multipleOf",
    "pattern",
    "maxProperties",
    "minProperties",
    "dependentRequired",
    "uniqueItems",
    "additionalItems",
    "prefixItems",
    "contains",
    "dependencies",
    "dependentSchemas",
    "propertyNames",
    "additionalProperties",
    "patternProperties",
    "not",
    "anyOf",
    "oneOf",
    "allOf",
    "if",
    "then",
    "else",
    "format",
    "unevaluatedItems",
    "unevaluatedProperties",
    "nullable",
    "discriminator",
];

/// Ajv's `checkDataType` for one JSON type.
fn is_type(kind: &str, data: &Value) -> bool {
    match kind {
        "string" => data.is_string(),
        "number" => data.is_number(),
        "integer" => data.as_f64().is_some_and(|x| x.fract() == 0.0),
        "boolean" => data.is_boolean(),
        "null" => data.is_null(),
        "array" => data.is_array(),
        "object" => data.is_object(),
        _ => false,
    }
}

/// One of Ajv's errors, as `issueFromAjv` reads it.
fn issue(path: &[String], message: impl Into<String>) -> Value {
    json!({ "path": path, "message": message.into() })
}

fn validate(schema: &Value, data: &Value, path: &[String], issues: &mut Vec<Value>) -> Outcome<()> {
    let Some(schema) = schema.as_object() else {
        // `true`/`false` schemas and anything else a shape could hold: a boolean schema is
        // Ajv's, and a shape never holds one.
        return Err(Thrown(
            "specIssues: a schema that is not an object is not ported".into(),
        ));
    };
    if let Some(keyword) = UNPORTED
        .iter()
        .find(|keyword| schema.contains_key(**keyword))
    {
        return Err(Thrown(format!(
            "specIssues: the keyword {keyword} is not ported"
        )));
    }
    let kind = match schema.get("type") {
        None => None,
        Some(Value::String(kind)) => Some(kind.as_str()),
        Some(_) => {
            return Err(Thrown(
                "specIssues: a type that is not one string is not ported".into(),
            ));
        }
    };
    let string_rules = schema.contains_key("maxLength") || schema.contains_key("minLength");
    let array_rules = schema.contains_key("items")
        || schema.contains_key("maxItems")
        || schema.contains_key("minItems");
    let object_rules = schema.contains_key("required") || schema.contains_key("properties");
    let has_rules = |kind: &str| match kind {
        "string" => string_rules,
        "array" => array_rules,
        "object" => object_rules,
        _ => false,
    };
    let type_error = |issues: &mut Vec<Value>| {
        if let Some(kind) = kind {
            issues.push(issue(path, format!("must be {kind}")));
        }
    };
    if let Some(kind) = kind
        && !has_rules(kind)
        && !is_type(kind, data)
    {
        type_error(issues);
    }
    // The untyped group.
    if let Some(constant) = schema.get("const")
        && constant != data
    {
        issues.push(issue(path, "must be equal to constant"));
    }
    if let Some(allowed) = schema.get("enum") {
        let allowed = allowed
            .as_array()
            .ok_or_else(|| thrown("enum must be array".into()))?;
        if !allowed.iter().any(|value| value == data) {
            issues.push(issue(path, "must be equal to one of the allowed values"));
        }
    }
    // The string group: `limitLength`, in code points as Ajv's `ucs2length` counts them.
    if string_rules {
        if let Some(text) = data.as_str() {
            let length = text.chars().count() as f64;
            if let Some(most) = limit(schema, "maxLength")?
                && length > most
            {
                issues.push(issue(
                    path,
                    format!("must NOT have more than {} characters", shown(most)),
                ));
            }
            if let Some(least) = limit(schema, "minLength")?
                && length < least
            {
                issues.push(issue(
                    path,
                    format!("must NOT have fewer than {} characters", shown(least)),
                ));
            }
        } else if kind == Some("string") {
            type_error(issues);
        }
    }
    // The array group: `limitItems` (validation) before `items` (applicator).
    if array_rules {
        if let Some(entries) = data.as_array() {
            let length = entries.len() as f64;
            if let Some(most) = limit(schema, "maxItems")?
                && length > most
            {
                issues.push(issue(
                    path,
                    format!("must NOT have more than {} items", shown(most)),
                ));
            }
            if let Some(least) = limit(schema, "minItems")?
                && length < least
            {
                issues.push(issue(
                    path,
                    format!("must NOT have fewer than {} items", shown(least)),
                ));
            }
            if let (Some(items), Some(entries)) = (schema.get("items"), data.as_array()) {
                if items.is_array() {
                    return Err(Thrown("specIssues: tuple items are not ported".into()));
                }
                for (index, entry) in entries.iter().enumerate() {
                    let mut inner = path.to_vec();
                    inner.push(index.to_string());
                    validate(items, entry, &inner, issues)?;
                }
            }
        } else if kind == Some("array") {
            type_error(issues);
        }
    }
    // The object group: `required` (validation) before `properties` (applicator).
    if object_rules {
        if let Some(object) = data.as_object() {
            object_keywords(schema, object, path, issues)?;
        } else if kind == Some("object") {
            type_error(issues);
        }
    }
    Ok(())
}

/// A length keyword's bound, which Ajv's schema check holds to a non-negative integer.
fn limit(schema: &Map<String, Value>, keyword: &str) -> Outcome<Option<f64>> {
    match schema.get(keyword) {
        None => Ok(None),
        Some(bound) => match bound.as_f64() {
            Some(bound) if bound >= 0.0 && bound.fract() == 0.0 => Ok(Some(bound)),
            _ => Err(Thrown(format!(
                "schema is invalid: data/{keyword} must be integer"
            ))),
        },
    }
}

/// A bound as Ajv writes it into its message.
fn shown(bound: f64) -> String {
    eo_js::number_to_string(bound)
}

fn object_keywords(
    schema: &Map<String, Value>,
    data: &Map<String, Value>,
    path: &[String],
    issues: &mut Vec<Value>,
) -> Outcome<()> {
    if let Some(required) = schema.get("required") {
        for name in required.as_array().into_iter().flatten() {
            let name = super::template(Some(name));
            if !data.contains_key(&name) {
                issues.push(issue(
                    &[path, std::slice::from_ref(&name)].concat(),
                    format!("must have required property '{name}'"),
                ));
            }
        }
    }
    if let Some(Value::Object(properties)) = schema.get("properties") {
        for (name, property) in properties {
            if let Some(value) = data.get(name) {
                validate(
                    property,
                    value,
                    &[path, std::slice::from_ref(name)].concat(),
                    issues,
                )?;
            }
        }
    }
    Ok(())
}

/// `specIssues(shape, spec)`: the issues, `{ path, message }` each, empty where the spec passes.
pub fn spec_issues(shape: &Value, spec: Option<&Value>) -> Outcome<Vec<Value>> {
    let owned = core_schemas_specshape_rs::port::type_owned_spec(shape.clone(), spec.cloned())
        .map_err(thrown)?;
    let mut issues = Vec::new();
    validate(shape, &owned, &[], &mut issues)?;
    Ok(issues)
}

/// `formatIssues(issues)`: one line per issue, its path joined by dots or `(root)`.
pub fn format_issues(issues: &[Value]) -> Outcome<String> {
    core_schemas_outputschema_rs::port::format_issues(Value::Array(issues.to_vec())).map_err(thrown)
}
