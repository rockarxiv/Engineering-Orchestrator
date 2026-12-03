//! A JSON Schema document read as ajv 8 reads it (`ajv@8.20.0`, `Ajv2020` with `allErrors: true,
//! strict: false`, `jsonSchemaOutputSchema`), for the documents whose every keyword is one of
//! those [`vouches`] knows: the errors ajv reports, in ajv's order and words.
//!
//! ajv compiles a document into code that checks its keywords by group, not in the order the
//! document writes them: a type it cannot leave to a group is checked first; then the keywords
//! that hold for any value (`const`, `enum`, `anyOf`); then a number's (`maximum`, `minimum`), a
//! string's (`maxLength`, `minLength`, `pattern`), an array's (`maxItems`, `minItems`, `items`)
//! and an object's (`required`, `additionalProperties`, `properties`), each only on a value of
//! that type. A single `type` whose group the document uses is reported in that group's place,
//! where the value is not of it. Object keys are read in JavaScript's order, array indices first,
//! which is the order the document and the value have once parsed.
//!
//! A string's length is its code points, as ajv's default `unicode` counts it (`ucs2length`); so
//! is zod's (`zod.rs`). `pattern` is read only for `^\S+$` (the one the composed decomposition
//! writes, with JavaScript's whitespace), and a document with any other is Node's.

use serde_json::{Map, Value};

use super::{Issue, js_equal, js_keys, js_number};

/// The dialect a document may declare and still be read here: 2020-12, as `Ajv2020` reads it.
const DIALECTS: [&str; 2] = [
    "https://json-schema.org/draft/2020-12/schema",
    "https://json-schema.org/draft/2020-12/schema#",
];

const TYPES: [&str; 7] = [
    "string", "number", "integer", "boolean", "array", "object", "null",
];

/// The one `pattern` read here: the decomposition's `touches` (`refine.ts`).
const NO_SPACES: &str = "^\\S+$";

/// The names every plain object inherits: ajv reads `data[name] !== undefined`, which is true
/// of them on any object, so a document naming one is Node's.
const OBJECT_PROTOTYPE: [&str; 12] = [
    "constructor",
    "__proto__",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
];

/// Whether this document is one ajv certainly compiles (its keywords valid against 2020-12's
/// meta-schema) and every keyword it uses is read here. Annotations (`title`, `description`,
/// `default`, `examples`, `$comment`, `deprecated`, `readOnly`, `writeOnly`) and `x-` keywords
/// are let through, as ajv ignores them; any other keyword is not.
pub fn vouches(document: &Value) -> bool {
    match document.get("$schema") {
        None => schema(document),
        Some(Value::String(dialect)) if DIALECTS.contains(&dialect.as_str()) => schema(document),
        Some(_) => false,
    }
}

fn non_negative_integer(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|number| number >= 0.0 && number.fract() == 0.0)
}

fn inherited(name: &str) -> bool {
    OBJECT_PROTOTYPE.contains(&name)
}

fn schema(document: &Value) -> bool {
    let Some(keywords) = document.as_object() else {
        return document.is_boolean();
    };
    keywords
        .iter()
        .all(|(keyword, value)| match keyword.as_str() {
            "$schema" => true,
            "type" => match value {
                Value::String(kind) => TYPES.contains(&kind.as_str()),
                Value::Array(kinds) => {
                    !kinds.is_empty()
                        && kinds.iter().enumerate().all(|(at, kind)| {
                            kind.as_str().is_some_and(|kind| TYPES.contains(&kind))
                                && !kinds[..at].contains(kind)
                        })
                }
                _ => false,
            },
            "enum" => value.as_array().is_some_and(|values| !values.is_empty()),
            "const" | "default" => true,
            "properties" => value.as_object().is_some_and(|properties| {
                properties
                    .iter()
                    .all(|(name, property)| !inherited(name) && schema(property))
            }),
            "required" => value.as_array().is_some_and(|names| {
                names.iter().enumerate().all(|(at, name)| {
                    name.as_str().is_some_and(|name| !inherited(name))
                        && !names[..at].contains(name)
                })
            }),
            "additionalProperties" | "items" => schema(value),
            "anyOf" => value
                .as_array()
                .is_some_and(|branches| !branches.is_empty() && branches.iter().all(schema)),
            "minLength" | "maxLength" | "minItems" | "maxItems" => non_negative_integer(value),
            "minimum" | "maximum" => value.is_number(),
            "pattern" => value.as_str() == Some(NO_SPACES),
            "title" | "description" | "$comment" => value.is_string(),
            "examples" => value.is_array(),
            "deprecated" | "readOnly" | "writeOnly" => value.is_boolean(),
            other => other.starts_with("x-"),
        })
}

/// `validate(data)` with `allErrors`: every error, as `issueFromAjv` reads it (a missing
/// property at the property). The document is one [`vouches`] for.
pub fn validate(document: &Value, data: &Value) -> Vec<Issue> {
    let mut issues = Vec::new();
    check(document, data, &[], &mut issues);
    issues
}

/// The groups ajv's rules fall in (`RULES.rules`), by the type each checks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Number,
    String,
    Array,
    Object,
}

impl Group {
    fn of(kind: &str) -> Option<Self> {
        match kind {
            "number" => Some(Self::Number),
            "string" => Some(Self::String),
            "array" => Some(Self::Array),
            "object" => Some(Self::Object),
            _ => None,
        }
    }

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Number => &["maximum", "minimum"],
            Self::String => &["maxLength", "minLength", "pattern"],
            Self::Array => &["maxItems", "minItems", "items"],
            Self::Object => &["required", "additionalProperties", "properties"],
        }
    }

    fn holds(self, data: &Value) -> bool {
        match self {
            Self::Number => data.is_number(),
            Self::String => data.is_string(),
            Self::Array => data.is_array(),
            Self::Object => data.is_object(),
        }
    }
}

fn is_type(kind: &str, data: &Value) -> bool {
    match kind {
        "string" => data.is_string(),
        "number" => data.is_number(),
        "integer" => data.as_f64().is_some_and(|number| number.fract() == 0.0),
        "boolean" => data.is_boolean(),
        "array" => data.is_array(),
        "object" => data.is_object(),
        "null" => data.is_null(),
        _ => false,
    }
}

fn at(path: &[String], issues: &mut Vec<Issue>, message: String) {
    issues.push(Issue {
        path: path.iter().map(|part| Value::from(part.as_str())).collect(),
        message,
    });
}

fn child(path: &[String], part: &str) -> Vec<String> {
    let mut next = path.to_vec();
    next.push(part.to_owned());
    next
}

fn limit(value: &Value) -> String {
    js_number(value)
}

fn check(document: &Value, data: &Value, path: &[String], issues: &mut Vec<Issue>) {
    let Some(keywords) = document.as_object() else {
        if document == &Value::Bool(false) {
            at(path, issues, "boolean schema is false".into());
        }
        return;
    };
    let types: Vec<&str> = match keywords.get("type") {
        Some(Value::String(kind)) => vec![kind.as_str()],
        Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let type_error = || format!("must be {}", types.join(","));
    let uses = |group: Group| group.keywords().iter().any(|k| keywords.contains_key(*k));
    // `coerceAndCheckDataType`: the type is checked first unless one group of the document's
    // own takes it (a single type with rules of its own), in which case it is that group's.
    let grouped = match types.as_slice() {
        [kind] => Group::of(kind).filter(|group| uses(*group)),
        _ => None,
    };
    if !types.is_empty() && grouped.is_none() && !types.iter().any(|kind| is_type(kind, data)) {
        at(path, issues, type_error());
    }

    // The keywords for any value.
    if let Some(constant) = keywords.get("const")
        && !js_equal(constant, data)
    {
        at(path, issues, "must be equal to constant".into());
    }
    if let Some(Value::Array(allowed)) = keywords.get("enum")
        && !allowed.iter().any(|value| js_equal(value, data))
    {
        at(
            path,
            issues,
            "must be equal to one of the allowed values".into(),
        );
    }
    if let Some(Value::Array(branches)) = keywords.get("anyOf") {
        let mut failed = Vec::new();
        let mut matched = false;
        for branch in branches {
            let mut own = Vec::new();
            check(branch, data, path, &mut own);
            if own.is_empty() {
                matched = true;
                break;
            }
            failed.extend(own);
        }
        if !matched {
            issues.extend(failed);
            at(path, issues, "must match a schema in anyOf".into());
        }
    }

    for group in [Group::Number, Group::String, Group::Array, Group::Object] {
        if !uses(group) {
            continue;
        }
        if !group.holds(data) {
            if grouped == Some(group) {
                at(path, issues, type_error());
            }
            continue;
        }
        match group {
            Group::Number => number(keywords, data, path, issues),
            Group::String => string(keywords, data, path, issues),
            Group::Array => array(keywords, data, path, issues),
            Group::Object => object(keywords, data, path, issues),
        }
    }
}

fn number(keywords: &Map<String, Value>, data: &Value, path: &[String], issues: &mut Vec<Issue>) {
    let value = data.as_f64().unwrap_or(f64::NAN);
    if let Some(maximum) = keywords.get("maximum")
        && maximum.as_f64().is_some_and(|maximum| value > maximum)
    {
        at(path, issues, format!("must be <= {}", limit(maximum)));
    }
    if let Some(minimum) = keywords.get("minimum")
        && minimum.as_f64().is_some_and(|minimum| value < minimum)
    {
        at(path, issues, format!("must be >= {}", limit(minimum)));
    }
}

fn string(keywords: &Map<String, Value>, data: &Value, path: &[String], issues: &mut Vec<Issue>) {
    let text = data.as_str().unwrap_or_default();
    let length = text.chars().count() as f64;
    if let Some(maximum) = keywords.get("maxLength")
        && maximum.as_f64().is_some_and(|maximum| length > maximum)
    {
        at(
            path,
            issues,
            format!("must NOT have more than {} characters", limit(maximum)),
        );
    }
    if let Some(minimum) = keywords.get("minLength")
        && minimum.as_f64().is_some_and(|minimum| length < minimum)
    {
        at(
            path,
            issues,
            format!("must NOT have fewer than {} characters", limit(minimum)),
        );
    }
    if keywords.get("pattern").and_then(Value::as_str) == Some(NO_SPACES)
        && (text.is_empty() || text.chars().any(eo_js::is_js_whitespace))
    {
        at(path, issues, format!("must match pattern \"{NO_SPACES}\""));
    }
}

fn array(keywords: &Map<String, Value>, data: &Value, path: &[String], issues: &mut Vec<Issue>) {
    let items = data.as_array().map(Vec::as_slice).unwrap_or_default();
    let count = items.len() as f64;
    if let Some(maximum) = keywords.get("maxItems")
        && maximum.as_f64().is_some_and(|maximum| count > maximum)
    {
        at(
            path,
            issues,
            format!("must NOT have more than {} items", limit(maximum)),
        );
    }
    if let Some(minimum) = keywords.get("minItems")
        && minimum.as_f64().is_some_and(|minimum| count < minimum)
    {
        at(
            path,
            issues,
            format!("must NOT have fewer than {} items", limit(minimum)),
        );
    }
    if let Some(each) = keywords.get("items") {
        for (index, item) in items.iter().enumerate() {
            check(each, item, &child(path, &index.to_string()), issues);
        }
    }
}

fn object(keywords: &Map<String, Value>, data: &Value, path: &[String], issues: &mut Vec<Issue>) {
    let Some(fields) = data.as_object() else {
        return;
    };
    if let Some(Value::Array(required)) = keywords.get("required") {
        for name in required.iter().filter_map(Value::as_str) {
            if !fields.contains_key(name) {
                at(
                    &child(path, name),
                    issues,
                    format!("must have required property '{name}'"),
                );
            }
        }
    }
    let properties = keywords.get("properties").and_then(Value::as_object);
    if let Some(additional) = keywords.get("additionalProperties") {
        for key in js_keys(fields) {
            if properties.is_some_and(|properties| properties.contains_key(key)) {
                continue;
            }
            match additional {
                Value::Bool(true) => {}
                Value::Bool(false) => {
                    at(path, issues, "must NOT have additional properties".into());
                }
                each => check(each, &fields[key], &child(path, key), issues),
            }
        }
    }
    if let Some(properties) = properties {
        for name in js_keys(properties) {
            if let Some(value) = fields.get(name) {
                check(&properties[name], value, &child(path, name), issues);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn errors(document: Value, data: Value) -> Vec<(String, String)> {
        assert!(vouches(&document), "{document}");
        validate(&document, &data)
            .into_iter()
            .map(|issue| {
                (
                    issue
                        .path
                        .iter()
                        .map(|part| part.as_str().unwrap_or_default().to_owned())
                        .collect::<Vec<_>>()
                        .join("."),
                    issue.message,
                )
            })
            .collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(path, message)| ((*path).to_owned(), (*message).to_owned()))
            .collect()
    }

    #[test]
    fn keywords_are_checked_by_group_as_ajv_compiles_them() {
        assert_eq!(
            errors(json!({ "type": "string", "enum": ["a"] }), json!(3)),
            pairs(&[
                ("", "must be string"),
                ("", "must be equal to one of the allowed values")
            ])
        );
        assert_eq!(
            errors(json!({ "type": "string", "minLength": 1 }), json!(3)),
            pairs(&[("", "must be string")])
        );
        assert_eq!(
            errors(
                json!({ "type": "object", "properties": { "a": { "type": "string" }, "b": { "type": "integer", "minimum": 0 } }, "required": ["a", "b", "c"], "additionalProperties": false }),
                json!({ "a": 1, "b": -1.5, "d": 2 })
            ),
            pairs(&[
                ("c", "must have required property 'c'"),
                ("", "must NOT have additional properties"),
                ("a", "must be string"),
                ("b", "must be integer"),
                ("b", "must be >= 0"),
            ])
        );
        assert_eq!(
            errors(
                json!({ "anyOf": [{ "type": "object", "properties": { "t": { "type": "string", "const": "x" } }, "required": ["t"] }, { "type": "object", "properties": { "t": { "type": "string", "const": "y" } }, "required": ["t"] }] }),
                json!({ "t": "z" })
            ),
            pairs(&[
                ("t", "must be equal to constant"),
                ("t", "must be equal to constant"),
                ("", "must match a schema in anyOf"),
            ])
        );
        assert_eq!(
            errors(
                json!({ "type": ["string", "null"], "minLength": 2 }),
                json!(3)
            ),
            pairs(&[("", "must be string,null")])
        );
        assert_eq!(
            errors(
                json!({ "type": "array", "minItems": 1, "items": { "type": "string", "pattern": "^\\S+$" } }),
                json!(["a b", 3])
            ),
            pairs(&[
                ("0", "must match pattern \"^\\S+$\""),
                ("1", "must be string")
            ])
        );
    }

    #[test]
    fn strings_are_measured_in_code_points() {
        assert!(errors(json!({ "type": "string", "maxLength": 1 }), json!("😀")).is_empty());
        assert_eq!(
            errors(json!({ "type": "string", "minLength": 2 }), json!("😀")),
            pairs(&[("", "must NOT have fewer than 2 characters")])
        );
    }

    #[test]
    fn a_document_outside_what_is_read_here_is_not_vouched_for() {
        assert!(!vouches(&json!({ "type": "string", "format": "email" })));
        assert!(!vouches(&json!({ "type": "string", "pattern": "[" })));
        assert!(!vouches(&json!({ "required": ["a", "a"] })));
        assert!(!vouches(&json!({ "required": ["toString"] })));
        assert!(!vouches(
            &json!({ "$schema": "http://json-schema.org/draft-07/schema#" })
        ));
        assert!(!vouches(&json!({ "minLength": -1 })));
        assert!(vouches(
            &json!({ "type": "object", "x-eo-criteria": true, "default": {} })
        ));
    }
}
