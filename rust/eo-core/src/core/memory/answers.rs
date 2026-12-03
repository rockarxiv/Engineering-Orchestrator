//! The answers memory's side calls are held to (`@eo/core`'s `MemorySelectionSchema` and
//! `MemoryExtractionSchema`, EO-478, EO-479): each as the JSON Schema a backend is handed
//! (`z.toJSONSchema(schema, { io: "output" })`) and as zod 4 parses an answer against it — what
//! it keeps (unknown keys left out, a missing `replaces` defaulted) or every issue it finds, each
//! with its path and zod's words. A backend's claim is not proof (invariant 5), so the answer is
//! checked here again whatever the backend was told.
//!
//! Held to the TypeScript by `apps/shell/tests/ported/side_calls.rs`, replaying `ported-side-calls.json`.

use std::rc::Rc;

use serde_json::{Map, Value, json};

/// One issue zod found: where, and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub path: Vec<String>,
    pub message: String,
}

/// zod's `safeParse`: what it keeps, or every issue it found.
pub type Parse = Rc<dyn Fn(&Value) -> Result<Value, Vec<Issue>>>;

/// How one field is read: its value, its path, and where its issues go.
type Field<'a> = &'a dyn Fn(Option<&Value>, Vec<String>, &mut Vec<Issue>) -> Value;

/// An answer's shape: what the backend is told, and how the answer is read back.
#[derive(Clone)]
pub struct AnswerSchema {
    pub json: Value,
    pub parse: Parse,
}

/// `MAX_SELECTED_MEMORIES`.
const MAX_SELECTED: usize = 8;
/// `MAX_EXTRACTED_NOTES`.
const MAX_NOTES: usize = 5;

/// zod's name for what it was given (`received …`).
fn received(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn at(path: &[String], key: impl Into<String>) -> Vec<String> {
    let mut path = path.to_vec();
    path.push(key.into());
    path
}

fn expected(path: Vec<String>, what: &str, value: Option<&Value>) -> Issue {
    Issue {
        path,
        message: format!(
            "Invalid input: expected {what}, received {}",
            received(value)
        ),
    }
}

/// `z.string()`.
fn string(value: Option<&Value>, path: Vec<String>, issues: &mut Vec<Issue>) -> Value {
    match value {
        Some(Value::String(text)) => Value::String(text.clone()),
        other => {
            issues.push(expected(path, "string", other));
            Value::Null
        }
    }
}

/// `z.array(item)` with `.max(max)` where given: a list too long is that one issue alone, as zod
/// 4 says it, before any element is read.
fn array(
    value: Option<&Value>,
    path: &[String],
    max: Option<usize>,
    issues: &mut Vec<Issue>,
    item: Field<'_>,
) -> Value {
    let Some(Value::Array(elements)) = value else {
        issues.push(expected(path.to_vec(), "array", value));
        return Value::Null;
    };
    if let Some(max) = max
        && elements.len() > max
    {
        issues.push(Issue {
            path: path.to_vec(),
            message: format!("Too big: expected array to have <={max} items"),
        });
        return Value::Null;
    }
    Value::Array(
        elements
            .iter()
            .enumerate()
            .map(|(index, element)| item(Some(element), at(path, index.to_string()), issues))
            .collect(),
    )
}

/// `z.object(shape)`, unknown keys left out: each field in the shape's order.
fn object<'a>(
    value: Option<&'a Value>,
    path: &[String],
    issues: &mut Vec<Issue>,
) -> Option<&'a Map<String, Value>> {
    match value {
        Some(Value::Object(fields)) => Some(fields),
        other => {
            issues.push(expected(path.to_vec(), "object", other));
            None
        }
    }
}

fn parsed(value: Value, issues: Vec<Issue>) -> Result<Value, Vec<Issue>> {
    if issues.is_empty() {
        Ok(value)
    } else {
        Err(issues)
    }
}

/// `MemorySelectionSchema`: `{ ids: string[] }`, at most eight.
pub fn selection() -> AnswerSchema {
    AnswerSchema {
        json: json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "properties": { "ids": { "maxItems": MAX_SELECTED, "type": "array", "items": { "type": "string" } } },
            "required": ["ids"],
            "additionalProperties": false,
        }),
        parse: Rc::new(|answer: &Value| {
            let mut issues = Vec::new();
            let Some(fields) = object(Some(answer), &[], &mut issues) else {
                return Err(issues);
            };
            let ids = array(
                fields.get("ids"),
                &["ids".into()],
                Some(MAX_SELECTED),
                &mut issues,
                &string,
            );
            parsed(json!({ "ids": ids }), issues)
        }),
    }
}

/// One extracted note: `{ scope, text, replaces = [] }`.
fn note(value: Option<&Value>, path: Vec<String>, issues: &mut Vec<Issue>) -> Value {
    let Some(fields) = object(value, &path, issues) else {
        return Value::Null;
    };
    let scope = string(fields.get("scope"), at(&path, "scope"), issues);
    let text = string(fields.get("text"), at(&path, "text"), issues);
    let replaces = match fields.get("replaces") {
        None => json!([]),
        given => array(given, &at(&path, "replaces"), None, issues, &string),
    };
    json!({ "scope": scope, "text": text, "replaces": replaces })
}

/// `MemoryExtractionSchema`: `{ notes: { scope, text, replaces }[] }`, at most five.
pub fn extraction() -> AnswerSchema {
    AnswerSchema {
        json: json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "properties": {
                "notes": {
                    "maxItems": MAX_NOTES,
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "scope": { "type": "string" },
                            "text": { "type": "string" },
                            "replaces": { "default": [], "type": "array", "items": { "type": "string" } },
                        },
                        "required": ["scope", "text", "replaces"],
                        "additionalProperties": false,
                    },
                },
            },
            "required": ["notes"],
            "additionalProperties": false,
        }),
        parse: Rc::new(|answer: &Value| {
            let mut issues = Vec::new();
            let Some(fields) = object(Some(answer), &[], &mut issues) else {
                return Err(issues);
            };
            let notes = array(
                fields.get("notes"),
                &["notes".into()],
                Some(MAX_NOTES),
                &mut issues,
                &note,
            );
            parsed(json!({ "notes": notes }), issues)
        }),
    }
}

/// The schema a request names (`selecting.request.schema`).
pub fn named(name: &str) -> Option<AnswerSchema> {
    match name {
        "MemorySelectionSchema" => Some(selection()),
        "MemoryExtractionSchema" => Some(extraction()),
        _ => None,
    }
}

/// What a side call says of an answer that did not fit: each issue `path: message`, the path
/// dotted, `(answer)` for the answer itself.
pub fn issues_text(issues: &[Issue]) -> String {
    issues
        .iter()
        .map(|issue| {
            let path = issue.path.join(".");
            format!(
                "{}: {}",
                if path.is_empty() { "(answer)" } else { &path },
                issue.message
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}
