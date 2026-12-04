//! The Rust port of `packages/core/src/entryRules.ts`: what a pipeline asks of an item before
//! it may enter, in words.
//!
//! A faithful translation: values are read with JS semantics (`eo_js`). The two `Map`
//! parameters cross as `{"$map": [[k, v], ..]}`, and are read the way `Map.get` reads them.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::{Value, json};

// recorded-literal: the constant MODULE_ENTRY_RULE_KIND from @eo/core
const MODULE_ENTRY_RULE_KIND: &str = "module";

/// SameValueZero, the equality `Map` keys use.
fn same_value_zero(a: &Js<'_>, b: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    a.strict_eq(b) || (nan(a) && nan(b))
}

/// A string of code units as a JSON value: one holding a lone surrogate as its marker.
fn utf16_value(units: &[u16]) -> Value {
    match String::from_utf16(units) {
        Ok(s) => Value::String(s),
        Err(_) => json!({ "$utf16": units }),
    }
}

/// `map?.get(key)`: a `Map` crosses as `{"$map": [[k, v], ..]}`.
fn map_get<'v>(map: &'v Js<'_>, name: &str, key: &Js<'_>) -> Result<Js<'v>, String> {
    if map.is_nullish() {
        return Ok(Js::UNDEFINED);
    }
    let entries = match map.kind() {
        Kind::Object(o) if o.len() == 1 => o.get("$map").and_then(Value::as_array),
        _ => None,
    };
    let Some(entries) = entries else {
        return Err(format!("TypeError: {name}?.get is not a function"));
    };
    let hit = entries
        .iter()
        .find_map(|entry| match entry.as_array().map(Vec::as_slice) {
            Some([k, v]) if same_value_zero(&Js::of(k), key) => Some(v),
            _ => None,
        });
    Ok(hit.map_or(Js::UNDEFINED, Js::of))
}

/// `String.prototype.trim`, on code units.
fn trim(units: &[u16]) -> &[u16] {
    let ws = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(is_js_whitespace);
    let start = units.iter().position(|u| !ws(u)).unwrap_or(units.len());
    let end = units.iter().rposition(|u| !ws(u)).map_or(start, |e| e + 1);
    &units[start..end.max(start)]
}

/// Port of `hasEntryValue` (`packages/core/src/entryRules.ts:95`).
pub fn has_entry_value(value: Value) -> Result<bool, String> {
    Ok(match Js::of(&value).kind() {
        Kind::Undefined | Kind::Null => false,
        Kind::String(u) => !trim(&u).is_empty(),
        Kind::Array(a) => !a.is_empty(),
        _ => true,
    })
}

/// Port of `fieldLabel` from @eo/core: `_`/`-` runs to spaces, trimmed, first unit upper-cased.
fn field_label(name: &Js<'_>) -> Result<Vec<u16>, String> {
    let Kind::String(units) = name.kind() else {
        return Err("TypeError: name.replace is not a function".into());
    };
    let mut words: Vec<u16> = Vec::with_capacity(units.len());
    let mut in_run = false;
    for &u in &units {
        let dash = u == u16::from(b'_') || u == u16::from(b'-');
        if !dash {
            words.push(u);
        } else if !in_run {
            words.push(u16::from(b' '));
        }
        in_run = dash;
    }
    let words = trim(&words);
    let Some((&first, rest)) = words.split_first() else {
        return Ok(Vec::new());
    };
    let mut label: Vec<u16> = match char::from_u32(u32::from(first)) {
        Some(c) => c
            .to_uppercase()
            .collect::<String>()
            .encode_utf16()
            .collect(),
        None => vec![first],
    };
    label.extend_from_slice(rest);
    Ok(label)
}

/// Port of `withArticle` (`packages/core/src/entryRules.ts:102`): `/^[aeiou]/i`, ASCII only.
fn with_article(label: &[u16]) -> Vec<u16> {
    let vowel = label
        .first()
        .is_some_and(|u| b"aeiouAEIOU".iter().any(|v| u16::from(*v) == *u));
    let mut out: Vec<u16> = if vowel { "an " } else { "a " }.encode_utf16().collect();
    out.extend_from_slice(label);
    out
}

/// `` `"${value}"` ``.
fn quoted(value: &Js<'_>) -> Value {
    Value::String(format!("\"{}\"", value.to_js_string()))
}

/// `a ?? b`.
fn or_else<'v>(a: Js<'v>, b: impl FnOnce() -> Js<'v>) -> Js<'v> {
    if a.is_nullish() { b() } else { a }
}

/// Port of `entryRuleWords` (`packages/core/src/entryRules.ts:111`).
pub fn entry_rule_words(
    rule: Value,
    kinds: Option<Value>,
    module_names: Option<Value>,
) -> Result<Value, String> {
    let rule = Js::of(&rule);
    let kinds = Js::opt(kinds.as_ref());
    let module_names = Js::opt(module_names.as_ref());
    let message = rule.get("message")?;
    if !message.is_nullish() {
        let Kind::String(units) = message.kind() else {
            return Err("TypeError: rule.message?.trim is not a function".into());
        };
        let message = trim(&units);
        if !message.is_empty() {
            return Ok(utf16_value(message));
        }
    }
    let kind = rule.get("kind")?;
    if kind.is_str("field") {
        let field = or_else(rule.get("field")?, || Js::owned(json!("field")));
        return Ok(utf16_value(&with_article(&field_label(&field)?)));
    }
    if kind.is_str("description") {
        return Ok(json!("a description"));
    }
    if kind.is_str("workspace") {
        return Ok(json!("a workspace"));
    }
    if kind.is_str(MODULE_ENTRY_RULE_KIND) {
        let module = rule.get("module")?;
        let key = or_else(module.clone(), || Js::owned(json!("")));
        let named = map_get(&module_names, "moduleNames", &key)?;
        let name = or_else(or_else(named, || module), || Js::owned(json!("a module")));
        return Ok(Value::String(format!(
            "a pass from \"{}\"",
            name.to_js_string()
        )));
    }
    let found = map_get(&kinds, "kinds", &kind)?;
    let noun = if found.is_nullish() {
        Js::UNDEFINED
    } else {
        found.get("noun")?
    };
    Ok(if noun.is_nullish() {
        quoted(&kind)
    } else {
        noun.to_value()
    })
}

/// Port of `entryRefusalSentence` (`packages/core/src/entryRules.ts:129`).
pub fn entry_refusal_sentence(pipeline_name: String, words: Vec<String>) -> Result<String, String> {
    Ok(format!(
        "\"{pipeline_name}\" needs these before work can enter it: {}.",
        words.join(", ")
    ))
}

/// Port of `entryCheckManifestProblems` (`packages/core/src/entryRules.ts:143`).
pub fn entry_check_manifest_problems(manifest: Value) -> Result<Vec<String>, String> {
    let manifest = Js::of(&manifest);
    if !matches!(manifest.get("entryCheck")?.kind(), Kind::Bool(true)) {
        return Ok(Vec::new());
    }
    let needs = manifest.get("needs")?;
    let declared = [
        needs.get("create")?.truthy().then_some("needs.create"),
        needs.get("comment")?.truthy().then_some("needs.comment"),
        needs.get("attach")?.truthy().then_some("needs.attach"),
        matches!(manifest.get("sideEffects")?.kind(), Kind::Bool(true)).then_some("sideEffects"),
    ];
    Ok(declared
        .into_iter()
        .flatten()
        .map(|name| format!("An entry check only reads, so it may not declare {name}."))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(rule: Value, kinds: Option<Value>, names: Option<Value>) -> Result<Value, String> {
        entry_rule_words(rule, kinds, names)
    }

    #[test]
    fn rule_words() {
        assert_eq!(
            words(
                json!({ "kind": "field", "field": "acceptance_criteria" }),
                None,
                None
            )
            .unwrap(),
            json!("an Acceptance criteria")
        );
        assert_eq!(
            words(json!({ "kind": "field" }), None, None).unwrap(),
            json!("a Field")
        );
        assert_eq!(
            words(json!({ "kind": "x", "message": "  mine " }), None, None).unwrap(),
            json!("mine")
        );
        assert_eq!(
            words(json!({ "kind": "jira" }), None, None).unwrap(),
            json!("\"jira\"")
        );
        let kinds = json!({ "$map": [["jira", { "noun": "a Jira key" }]] });
        assert_eq!(
            words(json!({ "kind": "jira" }), Some(kinds), None).unwrap(),
            json!("a Jira key")
        );
        let names = json!({ "$map": [["m1", "Lint"]] });
        assert_eq!(
            words(
                json!({ "kind": "module", "module": "m1" }),
                None,
                Some(names.clone())
            )
            .unwrap(),
            json!("a pass from \"Lint\"")
        );
        assert_eq!(
            words(
                json!({ "kind": "module", "module": "m2" }),
                None,
                Some(names)
            )
            .unwrap(),
            json!("a pass from \"m2\"")
        );
        assert_eq!(
            words(json!({ "kind": "module" }), None, None).unwrap(),
            json!("a pass from \"a module\"")
        );
        assert!(words(json!({ "kind": "module" }), None, Some(json!(true))).is_err());
        assert!(words(json!({ "kind": "jira" }), Some(json!({})), None).is_err());
        assert!(words(json!({ "message": 3 }), None, None).is_err());
    }

    #[test]
    fn values_and_manifests() {
        assert!(!has_entry_value(json!(" \u{a0}")).unwrap());
        assert!(has_entry_value(json!(0)).unwrap());
        assert!(!has_entry_value(json!([])).unwrap());
        let m = json!({ "entryCheck": true, "sideEffects": true, "needs": { "create": false, "comment": 1, "attach": false } });
        assert_eq!(entry_check_manifest_problems(m).unwrap().len(), 2);
        assert_eq!(
            entry_refusal_sentence("D".into(), vec!["a".into(), "b".into()]).unwrap(),
            "\"D\" needs these before work can enter it: a, b."
        );
    }
}
