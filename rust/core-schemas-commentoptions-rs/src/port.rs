//! The Rust port of `packages/core/src/schemas/commentOptions.ts`: what a comment offers the
//! person reading it (EO-533).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), and
//! `CommentOptionSchema.safeParse` is checked as zod 4 (`zod@4.6.7`) checks it: the union's
//! first member that succeeds, objects output in their shape's key order, unknown keys
//! stripped.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Map, Value};

/// `RuntimeIdSchema`'s values.
const RUNTIME_IDS: [&str; 2] = ["claude", "codex"];

/// `typeof value === "string"`.
fn is_string(value: &Js<'_>) -> bool {
    matches!(value.kind(), Kind::String(_))
}

/// `z.string().min(1)`.
fn non_empty_string(value: &Js<'_>) -> bool {
    matches!(value.kind(), Kind::String(u) if !u.is_empty())
}

/// What one field of an object schema is.
enum Field {
    Literal(&'static str),
    NonEmpty,
    Runtime,
}

/// `z.object(shape).safeParse(value)`: the output in shape order, or `None`.
fn parse_object(value: &Js<'_>, shape: &[(&str, Field)]) -> Option<Value> {
    let Kind::Object(input) = value.kind() else {
        return None;
    };
    let mut out = Map::new();
    for (key, field) in shape {
        let v = Js::opt(input.get(*key));
        let ok = match field {
            Field::Literal(literal) => v.is_str(literal),
            Field::NonEmpty => non_empty_string(&v),
            Field::Runtime => RUNTIME_IDS.iter().any(|id| v.is_str(id)),
        };
        if !ok {
            return None;
        }
        out.insert((*key).to_owned(), v.to_value());
    }
    Some(Value::Object(out))
}

/// `CommentOpenTargetSchema.safeParse(value)`: picked by `type`.
fn parse_target(value: &Js<'_>) -> Option<Value> {
    let Kind::Object(input) = value.kind() else {
        return None;
    };
    let kind = Js::opt(input.get("type"));
    if kind.is_str("updateConflictChat") {
        parse_object(
            value,
            &[
                ("type", Field::Literal("updateConflictChat")),
                ("conflictId", Field::NonEmpty),
            ],
        )
    } else if kind.is_str("runtimeSignIn") {
        parse_object(
            value,
            &[
                ("type", Field::Literal("runtimeSignIn")),
                ("runtime", Field::Runtime),
            ],
        )
    } else {
        None
    }
}

/// `CommentOptionSchema.safeParse(value)`: the data, or `None` where it fails.
fn parse_option(value: &Js<'_>) -> Option<Value> {
    if is_string(value) {
        return Some(value.to_value());
    }
    let mut out = parse_object(
        value,
        &[("kind", Field::Literal("open")), ("label", Field::NonEmpty)],
    )?;
    let opens = parse_target(&value.get("opens").ok()?)?;
    if let Value::Object(o) = &mut out {
        o.insert("opens".into(), opens);
    }
    Some(out)
}

/// Port of `isCommentAction` (`packages/core/src/schemas/commentOptions.ts:52`).
pub fn is_comment_action(option: Value) -> Result<bool, String> {
    Ok(!is_string(&Js::of(&option)))
}

/// `(options ?? []).filter(pred)`.
fn options_where(options: Option<&Value>, keep: impl Fn(&Js<'_>) -> bool) -> Result<Value, String> {
    let options = Js::opt(options);
    let empty = Value::Array(Vec::new());
    let list = if options.is_nullish() {
        Js::of(&empty)
    } else {
        options
    };
    let kept = list.filter("(options ?? [])", |option| Ok(keep(option)))?;
    Ok(Value::Array(kept.into_iter().cloned().collect()))
}

/// Port of `answerOptions` (`packages/core/src/schemas/commentOptions.ts:57`).
pub fn answer_options(options: Option<Value>) -> Result<Value, String> {
    options_where(options.as_ref(), is_string)
}

/// Port of `actionOptions` (`packages/core/src/schemas/commentOptions.ts:62`).
pub fn action_options(options: Option<Value>) -> Result<Value, String> {
    options_where(options.as_ref(), |option| !is_string(option))
}

/// Port of `parseStoredCommentOptions` (`packages/core/src/schemas/commentOptions.ts:73`).
pub fn parse_stored_comment_options(stored: Value) -> Result<Value, String> {
    let Value::Array(entries) = &stored else {
        return Ok(Value::Null);
    };
    Ok(Value::Array(
        entries
            .iter()
            .filter_map(|entry| parse_option(&Js::of(entry)))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_and_actions_split() {
        let options = json!(["Yes", { "kind": "open" }, 3]);
        assert_eq!(
            answer_options(Some(options.clone())).unwrap(),
            json!(["Yes"])
        );
        assert_eq!(
            action_options(Some(options)).unwrap(),
            json!([{ "kind": "open" }, 3])
        );
        assert_eq!(answer_options(None).unwrap(), json!([]));
        assert_eq!(
            answer_options(Some(json!("x"))).unwrap_err(),
            "TypeError: (options ?? []).filter is not a function"
        );
        assert!(!is_comment_action(json!("x")).unwrap());
        assert!(is_comment_action(json!(null)).unwrap());
    }

    #[test]
    fn stored_options_parse_as_zod() {
        let stored = json!([
            "Yes",
            { "opens": { "conflictId": "c", "type": "updateConflictChat", "x": 1 }, "label": "Fix", "kind": "open", "y": 2 },
            { "kind": "open", "label": "Sign in", "opens": { "type": "runtimeSignIn", "runtime": "fake" } },
            { "kind": "open", "label": "", "opens": { "type": "runtimeSignIn", "runtime": "claude" } },
            7
        ]);
        assert_eq!(
            parse_stored_comment_options(stored).unwrap(),
            json!(["Yes", { "kind": "open", "label": "Fix", "opens": { "type": "updateConflictChat", "conflictId": "c" } }])
        );
        assert_eq!(
            parse_stored_comment_options(json!({})).unwrap(),
            Value::Null
        );
    }
}
