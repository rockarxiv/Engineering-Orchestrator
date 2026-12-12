//! The Rust port of `packages/core/src/stepBrief.ts`: what a person's decision is about
//! (EO-827).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), `StepBriefSchema` is
//! checked as zod 4 checks it (unknown keys stripped, the shape's key order), and a `Map` of
//! step names arrives as its `{"$map": [[k, v]..]}` marker.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, undefined_value};
use serde_json::{Map, Value};

// recorded-literal: the constant COMMENT_KINDS from @eo/core
const COMMENT_KINDS: [&str; 7] = [
    "note",
    "question",
    "decision",
    "approval",
    "rejection",
    "escalation",
    "output",
];

/// One `StepBriefPartSchema` parse: the part as zod outputs it, or `None` where it fails.
fn parse_part(value: &Value) -> Option<Value> {
    let value = Js::of(value);
    let Kind::Object(input) = value.kind() else {
        return None;
    };
    let show = Js::opt(input.get("show"));
    let (show_name, required, optional): (&str, &[&str], &[&str]) = if show.is_str("output") {
        ("output", &["step"], &[])
    } else if show.is_str("comment") {
        ("comment", &[], &["kind", "role"])
    } else if show.is_str("field") {
        ("field", &["field"], &[])
    } else {
        return None;
    };
    let mut out = Map::new();
    out.insert("show".into(), Value::from(show_name));
    // `z.string().min(1)`, `.optional()` where the key may be missing or undefined.
    for (key, may_be_absent) in required
        .iter()
        .map(|k| (k, false))
        .chain(optional.iter().map(|k| (k, true)))
    {
        let v = Js::opt(input.get(*key));
        if v.is_undefined() && may_be_absent {
            if input.contains_key(*key) {
                out.insert((*key).into(), undefined_value());
            }
            continue;
        }
        if !v.as_string().is_some_and(|s| !s.is_empty()) {
            return None;
        }
        out.insert((*key).into(), v.to_value());
    }
    Some(Value::Object(out))
}

/// Port of `storedBrief` (`packages/core/src/stepBrief.ts:57`).
pub fn stored_brief(value: Value) -> Result<Value, String> {
    let Value::Array(parts) = &value else {
        return Ok(Value::Null);
    };
    let parsed: Option<Vec<Value>> = parts.iter().map(parse_part).collect();
    Ok(parsed
        .filter(|p| !p.is_empty())
        .map_or(Value::Null, Value::Array))
}

/// Port of `isCommentKind` (`packages/core/src/stepBrief.ts:86`).
pub fn is_comment_kind(kind: String) -> Result<bool, String> {
    Ok(COMMENT_KINDS.contains(&kind.as_str()))
}

fn same_value_zero(a: &Js<'_>, b: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    a.strict_eq(b) || (nan(a) && nan(b))
}

/// `stepNames?.get(key)`: `undefined` without a map, and a throw for anything not a `Map`.
fn map_get(step_names: &Js<'_>, key: &Js<'_>) -> Result<Value, String> {
    if step_names.is_nullish() {
        return Ok(undefined_value());
    }
    let pairs = step_names
        .input_json()
        .and_then(Value::as_object)
        .filter(|o| o.len() == 1)
        .and_then(|o| o.get("$map"))
        .and_then(Value::as_array)
        .ok_or("TypeError: stepNames?.get is not a function")?;
    for pair in pairs {
        let pair = Js::of(pair);
        if same_value_zero(&pair.get("0")?, key) {
            return Ok(pair.get("1")?.to_value());
        }
    }
    Ok(undefined_value())
}

fn part_words(part: &Js<'_>, step_names: &Js<'_>) -> Result<String, String> {
    if part.get("show")?.is_str("output") {
        let step = part.get("step")?;
        let name = Js::owned(map_get(step_names, &step)?);
        let name = if name.is_nullish() { step } else { name };
        return Ok(format!("the newest output of {}", name.to_js_string()));
    }
    if part.get("show")?.is_str("field") {
        return Ok(format!(
            "the field \"{}\"",
            part.get("field")?.to_js_string()
        ));
    }
    let kind = part.get("kind")?;
    let what = if kind.is_nullish() {
        "comment".into()
    } else {
        kind.to_js_string()
    };
    let role = part.get("role")?;
    Ok(if role.is_undefined() {
        format!("the newest {what}")
    } else {
        format!("the newest {what} by {}", role.to_js_string())
    })
}

/// Port of `briefPartWords` (`packages/core/src/stepBrief.ts:95`).
pub fn brief_part_words(part: Value, step_names: Option<Value>) -> Result<String, String> {
    part_words(&Js::of(&part), &Js::opt(step_names.as_ref()))
}

/// Port of `briefWords` (`packages/core/src/stepBrief.ts:103`).
pub fn brief_words(brief: Option<Value>, step_names: Option<Value>) -> Result<String, String> {
    let brief = Js::opt(brief.as_ref());
    if brief.is_nullish() || brief.get("length")?.strict_eq(&Js::owned(Value::from(0))) {
        return Ok("the default".into());
    }
    let step_names = Js::opt(step_names.as_ref());
    let words = brief
        .array_for("map", "brief")?
        .iter()
        .map(|part| part_words(&Js::of(part), &step_names))
        .collect::<Result<Vec<_>, String>>()?;
    Ok(words.join(", then "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stored_briefs_parse_as_zod() {
        let stored = json!([
            { "show": "output", "step": "s1", "extra": 1 },
            { "role": "human", "show": "comment" },
            { "show": "field", "field": "Customer" },
        ]);
        let want = json!([
            { "show": "output", "step": "s1" },
            { "show": "comment", "role": "human" },
            { "show": "field", "field": "Customer" },
        ]);
        assert_eq!(stored_brief(stored).unwrap(), want);
        assert_eq!(stored_brief(json!([])).unwrap(), Value::Null);
        assert_eq!(
            stored_brief(json!([{ "show": "comment", "kind": "" }])).unwrap(),
            Value::Null
        );
        assert_eq!(
            stored_brief(json!([{ "show": "output" }])).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn words() {
        let names = Some(json!({ "$map": [["s1", "Implement"]] }));
        let brief = json!([{ "show": "output", "step": "s1" }, { "show": "comment", "kind": "approval", "role": "reviewer" }]);
        assert_eq!(
            brief_words(Some(brief), names.clone()).unwrap(),
            "the newest output of Implement, then the newest approval by reviewer"
        );
        assert_eq!(brief_words(Some(json!("")), None).unwrap(), "the default");
        assert!(brief_words(Some(json!({})), None).is_err());
        let other = json!({ "show": "output", "step": "s2" });
        assert_eq!(
            brief_part_words(other.clone(), names).unwrap(),
            "the newest output of s2"
        );
        assert!(brief_part_words(other, Some(json!({}))).is_err());
        assert!(is_comment_kind("rejection".into()).unwrap());
    }
}
