//! The agents' answers, read through the schemas `@eo/core` holds them to (invariant 5: what a
//! role posts is what its schema accepted, never the raw claim): `ImplementOutputSchema`,
//! `ClarifyOutputSchema`, `RespondOutputSchema` and `InterpretOutputSchema`, as zod's `safeParse`
//! decides them. Only whether a value passes, and the fields the posters read, matter here: a
//! failure is never shown, it is the fallback the poster takes.
//!
//! zod's `z.object` accepts a plain object (not an array, not `null`) and ignores keys it does not
//! name; `z.string().min(1)` is a non-empty string; `.optional()` accepts an absent key only (a
//! `null` is a failure); `.default(x)` fills an absent key and holds a present one to the schema.

use serde_json::{Map, Value};

/// `z.object(...)`'s first check.
fn object(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

/// `z.string().min(1)`.
fn filled<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// `z.string()`.
fn string(object: &Map<String, Value>, key: &str) -> bool {
    object.get(key).is_some_and(Value::is_string)
}

/// `z.array(z.string())`.
fn strings(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().all(Value::is_string))
}

/// `<schema>.optional()`: absent, or what `check` accepts.
fn optional(object: &Map<String, Value>, key: &str, check: impl Fn(&Value) -> bool) -> bool {
    object.get(key).is_none_or(check)
}

/// `MemoryUsedSchema`: `z.array(z.string()).optional()`.
fn memory_used(object: &Map<String, Value>) -> bool {
    optional(object, "memoryUsed", strings)
}

/// `ImplementOutputSchema.safeParse(value)`: the handoff, where it passes.
pub fn implement_handoff(value: &Value) -> Option<String> {
    let object = object(value)?;
    filled(object, "branch")?;
    if !string(object, "summary") {
        return None;
    }
    // `.default([])` and `.default(false)`: an absent key is filled, a present one is checked.
    if !optional(object, "files_changed", strings)
        || !optional(object, "tests_run", Value::is_boolean)
    {
        return None;
    }
    let handoff = filled(object, "handoff")?;
    if !memory_used(object) {
        return None;
    }
    let replies = |value: &Value| {
        value.as_array().is_some_and(|replies| {
            replies.iter().all(|reply| {
                reply.as_object().is_some_and(|reply| {
                    filled(reply, "comment_id").is_some() && filled(reply, "reply").is_some()
                })
            })
        })
    };
    optional(object, "replies", replies).then(|| handoff.to_owned())
}

/// `ClarifyOutputSchema.safeParse(value)`: the understanding, where it passes.
pub fn clarify_understanding(value: &Value) -> Option<String> {
    let object = object(value)?;
    if object.get("ready") != Some(&Value::Bool(true)) {
        return None;
    }
    filled(object, "understanding").map(str::to_owned)
}

/// `RespondOutputSchema.safeParse(value)`: the message, where it passes.
pub fn respond_message(value: &Value) -> Option<String> {
    filled(object(value)?, "message").map(str::to_owned)
}

/// What `InterpretOutputSchema` accepts: one of three shapes by `status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Interpreted {
    /// The reply answered the question.
    Answered {
        answer: String,
        note: Option<String>,
    },
    /// The system agent did something else with it.
    Acted { summary: String, retry: bool },
    /// It could not be used.
    Unusable { problem: String },
}

impl Interpreted {
    /// `resumesTheStep(outcome)`: whether the parked step runs again on this reading.
    pub fn resumes_the_step(&self) -> bool {
        match self {
            Self::Answered { .. } => true,
            Self::Acted { retry, .. } => *retry,
            Self::Unusable { .. } => false,
        }
    }
}

/// `InterpretOutputSchema.safeParse(value)`.
pub fn interpreted(value: &Value) -> Option<Interpreted> {
    let object = object(value)?;
    match object.get("status").and_then(Value::as_str)? {
        "answered" => {
            let answer = filled(object, "answer")?.to_owned();
            let note = match object.get("note") {
                None => None,
                Some(Value::String(note)) => Some(note.clone()),
                Some(_) => return None,
            };
            Some(Interpreted::Answered { answer, note })
        }
        "acted" => {
            let summary = filled(object, "summary")?.to_owned();
            let retry = object.get("retry").and_then(Value::as_bool)?;
            Some(Interpreted::Acted { summary, retry })
        }
        "unusable" => Some(Interpreted::Unusable {
            problem: filled(object, "problem")?.to_owned(),
        }),
        _ => None,
    }
}
