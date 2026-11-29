//! The Rust port of `packages/core/src/registry/index.ts`: the qualified spelling of an item
//! type (KAN-164) and action settings as the registry holds them (EO-911).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`). The rest of the file is
//! the registry's fold over packs, which holds functions and stays in TypeScript. A `Map` the
//! port builds crosses as `{"$map": [[k, v], ..]}`, keyed by SameValueZero as JS keys it.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::{Value, json};
use std::borrow::Cow;

/// A template literal's `${value}`: `ToString`, with a `Set` or `Map` as JS writes one.
fn tpl(value: &Js<'_>) -> String {
    if let Some(o) = value.json().and_then(Value::as_object).filter(|o| o.len() == 1) {
        if o.contains_key("$set") {
            return "[object Set]".into();
        }
        if o.contains_key("$map") {
            return "[object Map]".into();
        }
    }
    value.to_js_string()
}

/// Port of `qualifiedItemType` (`packages/core/src/registry/index.ts:368`).
pub fn qualified_item_type(r#ref: Value) -> Result<String, String> {
    let r#ref = Js::of(&r#ref);
    let pack_slug = tpl(&r#ref.get("packSlug")?);
    let slug = tpl(&r#ref.get("slug")?);
    Ok(format!("{pack_slug}:{slug}"))
}

/// Port of `parseQualifiedItemType` (`packages/core/src/registry/index.ts:386`).
pub fn parse_qualified_item_type(qualified: String) -> Result<Option<Value>, String> {
    // `:` is one byte and one UTF-16 unit, so its byte offset answers both of the original's
    // tests: first in the string, and last in it.
    let at = qualified.find(':');
    match at {
        Some(at) if at > 0 && at != qualified.len() - 1 => Ok(Some(json!({
            "packSlug": &qualified[..at],
            "slug": &qualified[at + 1..],
        }))),
        _ => Ok(None),
    }
}

/// A `Map` key: SameValueZero.
#[derive(PartialEq)]
enum Key<'v> {
    Undefined,
    Null,
    Bool(bool),
    Num(u64),
    Text(Cow<'v, str>),
    Str(Vec<u16>),
    Ref(usize),
}

fn key<'v>(v: &Js<'v>) -> Key<'v> {
    if let Some(Value::String(s)) = v.input_json() {
        return Key::Text(Cow::Borrowed(s));
    }
    match v.kind() {
        Kind::Undefined => Key::Undefined,
        Kind::Null => Key::Null,
        Kind::Bool(b) => Key::Bool(b),
        // SameValueZero: -0 is 0, and every NaN is the same key.
        Kind::Number(0.0) => Key::Num(0),
        Kind::Number(n) if n.is_nan() => Key::Num(0x7ff8_0000_0000_0000),
        Kind::Number(n) => Key::Num(n.to_bits()),
        Kind::String(u) => Key::Str(u),
        Kind::Array(_) | Kind::Object(_) => {
            Key::Ref(v.input_json().map_or(0, |j| std::ptr::from_ref(j).addr()))
        }
    }
}

/// An insertion-ordered `Map` under construction.
struct JsMap<'v, T>(Vec<(Key<'v>, Value, T)>);

impl<'v, T> JsMap<'v, T> {
    /// The entry for `k`, made with `fresh` when there is none: `get(k) ?? fresh; set(k, ..)`.
    fn entry(&mut self, k: &Js<'v>, fresh: impl FnOnce() -> T) -> &mut T {
        let wanted = key(k);
        let at = match self.0.iter().position(|(have, _, _)| *have == wanted) {
            Some(at) => at,
            None => {
                self.0.push((wanted, k.to_value(), fresh()));
                self.0.len() - 1
            }
        };
        &mut self.0[at].2
    }

    fn into_value(self, each: impl Fn(T) -> Value) -> Value {
        let entries: Vec<Value> = self.0.into_iter().map(|(_, k, v)| json!([k, each(v)])).collect();
        json!({ "$map": entries })
    }
}

/// `row.key`, borrowed from the input so an object key keeps its identity.
fn field<'v>(row: &'v Value, name: &str) -> Result<Js<'v>, String> {
    Js::of(row).get(name)?;
    Ok(Js::opt(row.as_object().and_then(|o| o.get(name))))
}

/// Port of `actionSettingsOf` (`packages/core/src/registry/index.ts:1452`).
pub fn action_settings_of(rows: Vec<Value>) -> Result<Value, String> {
    let mut by_role: JsMap<'_, JsMap<'_, Value>> = JsMap(Vec::new());
    for row in &rows {
        let role = field(row, "role")?;
        let action = field(row, "action")?;
        let learning_review = field(row, "learningReview")?.to_value();
        let of_role = by_role.entry(&role, || JsMap(Vec::new()));
        *of_role.entry(&action, || Value::Null) = json!({ "learningReview": learning_review });
    }
    Ok(by_role.into_value(|of_role| of_role.into_value(|setting| setting)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qualified_names_round_trip() {
        let r = json!({ "packSlug": "developer", "slug": "story" });
        assert_eq!(qualified_item_type(r.clone()), Ok("developer:story".into()));
        assert_eq!(parse_qualified_item_type("developer:story".into()), Ok(Some(r)));
        assert_eq!(parse_qualified_item_type(":story".into()), Ok(None));
        assert_eq!(parse_qualified_item_type("developer:".into()), Ok(None));
        assert_eq!(parse_qualified_item_type("story".into()), Ok(None));
        assert_eq!(
            parse_qualified_item_type("a:b:c".into()),
            Ok(Some(json!({ "packSlug": "a", "slug": "b:c" })))
        );
        assert!(qualified_item_type(Value::Null).is_err());
        assert_eq!(
            qualified_item_type(json!({ "packSlug": { "$set": [] }, "slug": [1, 2] })),
            Ok("[object Set]:1,2".into())
        );
    }

    #[test]
    fn settings_group_by_role_last_write_wins() {
        let rows = vec![
            json!({ "role": "r", "action": "a", "learningReview": true }),
            json!({ "role": "s", "action": "a", "learningReview": false }),
            json!({ "role": "r", "action": "a", "learningReview": false }),
            json!({ "role": "r", "action": "b", "learningReview": true }),
        ];
        assert_eq!(
            action_settings_of(rows),
            Ok(json!({ "$map": [
                ["r", { "$map": [["a", { "learningReview": false }], ["b", { "learningReview": true }]] }],
                ["s", { "$map": [["a", { "learningReview": false }]] }],
            ] }))
        );
        assert!(action_settings_of(vec![Value::Null]).is_err());
        let missing = action_settings_of(vec![json!({})]);
        assert_eq!(
            missing,
            Ok(json!({ "$map": [[{ "$undefined": true }, { "$map": [[{ "$undefined": true }, { "learningReview": { "$undefined": true } }]] }]] }))
        );
    }
}
