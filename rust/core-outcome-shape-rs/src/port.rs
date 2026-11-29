//! The Rust port of `packages/core/src/outcome-shape.ts`: the words inside an `outcome`
//! envelope, with `parseIfFenced` and `unwrapOutcome` from `@eo/core` ported beside it.
//!
//! `trim` and the regex's `\s` strip JS whitespace (`eo_js::is_js_whitespace`); the fence's
//! `/i` without `u` folds ASCII only. `JSON.parse` is `serde_json` with `arbitrary_precision`,
//! so a number past `f64` (`1e400`, which JS reads as `Infinity`) still parses.

#![forbid(unsafe_code)]

use eo_js::is_js_whitespace;
use serde_json::Value;

/// The fields an outcome puts words in, in the order a reader wants them.
const PROSE_FIELDS: [&str; 4] = ["summary", "message", "feedback", "handoff"];

/// Port of `parseIfFenced` (`packages/core/src/schemas/clarification.ts:120`), for a string:
/// the parsed object, or `None` when the original returns its input untouched.
fn parse_if_fenced(raw: &str) -> Option<Value> {
    let mut unfenced = raw.trim_matches(is_js_whitespace);
    // .replace(/^```(?:json)?\s*/i, "")
    if let Some(rest) = unfenced.strip_prefix("```") {
        let rest = match rest.get(..4) {
            Some(tag) if tag.eq_ignore_ascii_case("json") => &rest[4..],
            _ => rest,
        };
        unfenced = rest.trim_start_matches(is_js_whitespace);
    }
    // .replace(/```$/, "").trim()
    let unfenced = unfenced
        .strip_suffix("```")
        .unwrap_or(unfenced)
        .trim_matches(is_js_whitespace);
    if !unfenced.starts_with('{') {
        return None;
    }
    serde_json::from_str(unfenced).ok()
}

/// Port of `outcomeProse` (`packages/core/src/outcome-shape.ts:38`).
pub fn outcome_prose(text: String) -> Result<Value, String> {
    Ok(prose_of(&text).map_or(Value::Null, Value::String))
}

fn prose_of(text: &str) -> Option<String> {
    // A string that is not fenced JSON comes back untouched, and so does an object that is not
    // only an `outcome` (`unwrapOutcome`): the same value back means this was never an outcome.
    let Some(Value::Object(parsed)) = parse_if_fenced(text) else {
        return None;
    };
    if parsed.len() != 1 {
        return None;
    }
    let Some(Value::Object(record)) = parsed.get("outcome") else {
        return None;
    };
    let mut said: Vec<&str> = Vec::new();
    for key in PROSE_FIELDS {
        if let Some(Value::String(value)) = record.get(key)
            && !value.trim_matches(is_js_whitespace).is_empty()
            && !said.contains(&value.as_str())
        {
            said.push(value);
        }
    }
    (!said.is_empty()).then(|| said.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prose(s: &str) -> Option<String> {
        prose_of(s)
    }

    #[test]
    fn envelopes_only() {
        assert_eq!(
            prose(r#"{"outcome":{"summary":"A","handoff":"A"}}"#).as_deref(),
            Some("A")
        );
        assert_eq!(
            prose("```JSON\n{\"outcome\":{\"message\":\"m\",\"summary\":\"s\"}}\n```").as_deref(),
            Some("s\n\nm")
        );
        assert_eq!(
            prose(r#"{"outcome":{"summary":"x","n":1e400}}"#).as_deref(),
            Some("x")
        );
        assert_eq!(prose(r#"{"summary":"x"}"#), None);
        assert_eq!(prose(r#"{"outcome":{"summary":"x"},"b":1}"#), None);
        assert_eq!(prose(r#"{"outcome":["x"]}"#), None);
        assert_eq!(prose(r#"{"outcome":{"summary":" 　"}}"#), None);
        assert_eq!(prose("not json"), None);
    }
}
