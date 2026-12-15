//! The Rust port of `packages/engine/src/entryRules.ts`: judging a pipeline's entry rules.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. `entryRuleProblems` stays in
//! TypeScript (its input carries functions), so `moduleAtPin` is not needed here.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_value};
use serde_json::{Value, json};

// recorded-literal: the constant MODULE_ENTRY_RULE_KIND from @eo/core
const MODULE_ENTRY_RULE_KIND: &str = "module";
// recorded-literal: the constant DEFAULT_ENTRY_CHECK_TIMEOUT_MS from @eo/core
const DEFAULT_ENTRY_CHECK_TIMEOUT_MS: f64 = 30.0 * 1000.0;
// recorded-literal: the constant MAX_ENTRY_CHECK_TIMEOUT_MS from @eo/core (DEFAULT_MODULE_TIMEOUT_MS)
const MAX_ENTRY_CHECK_TIMEOUT_MS: f64 = 10.0 * 60.0 * 1000.0;

/// SameValueZero, the equality `includes` and `Map` keys use.
fn same_value_zero(a: &Js<'_>, b: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    a.strict_eq(b) || (nan(a) && nan(b))
}

/// A canonical array index (`"3"`, not `"03"` or `"+3"`).
fn array_index(key: &str) -> Option<usize> {
    let i = key.parse::<usize>().ok()?;
    (i.to_string() == key).then_some(i)
}

/// `obj[key]`, the key put through `ToPropertyKey`.
fn prop<'v>(obj: &'v Js<'_>, key: &Js<'_>) -> Result<Js<'v>, String> {
    let k = key.to_js_string();
    match obj.kind() {
        Kind::Array(a) if k != "length" => Ok(array_index(&k)
            .and_then(|i| a.get(i))
            .map_or(Js::UNDEFINED, Js::of)),
        Kind::String(u) => match array_index(&k).and_then(|i| u.get(i)) {
            Some(unit) => Ok(Js::owned(utf16_value(&[*unit]))),
            None => obj.get(&k),
        },
        _ => obj.get(&k),
    }
}

fn utf16_value(units: &[u16]) -> Value {
    match String::from_utf16(units) {
        Ok(s) => Value::String(s),
        Err(_) => json!({ "$utf16": units }),
    }
}

/// `recv.includes(needle)`, for an array or a string receiver.
fn includes(recv: &Js<'_>, name: &str, needle: &Js<'_>) -> Result<bool, String> {
    match recv.kind() {
        Kind::Array(a) => Ok(a.iter().any(|v| same_value_zero(&Js::of(v), needle))),
        Kind::String(u) => {
            let n: Vec<u16> = needle.to_js_string().encode_utf16().collect();
            Ok(n.is_empty() || u.windows(n.len()).any(|w| w == n.as_slice()))
        }
        Kind::Undefined | Kind::Null => recv.get("includes").map(|_| false),
        _ => Err(format!("TypeError: {name}.includes is not a function")),
    }
}

/// `kinds?.get(key)`: a `Map` crosses as `{"$map": [[k, v], ..]}`.
fn kinds_get<'v>(kinds: &'v Js<'_>, key: &Js<'_>) -> Result<Js<'v>, String> {
    if kinds.is_nullish() {
        return Ok(Js::UNDEFINED);
    }
    let entries = match kinds.kind() {
        Kind::Object(o) if o.len() == 1 => o.get("$map").and_then(Value::as_array),
        _ => None,
    };
    let Some(entries) = entries else {
        return Err("TypeError: kinds?.get is not a function".into());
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

/// Port of `hasEntryValue` from @eo/core.
fn has_entry_value(value: &Js<'_>) -> bool {
    match value.kind() {
        Kind::Undefined | Kind::Null => false,
        Kind::String(u) => !trim(&u).is_empty(),
        Kind::Array(a) => !a.is_empty(),
        _ => true,
    }
}

fn applies_to(rule: &Js<'_>, item_type: &Js<'_>) -> Result<bool, String> {
    let types = rule.get("types")?;
    Ok(types.is_undefined() || includes(&types, "rule.types", item_type)?)
}

/// `isMet`, as the truthiness of what it returns.
fn is_met(rule: &Js<'_>, facts: &Js<'_>, kinds: &Js<'_>) -> Result<bool, String> {
    let kind = rule.get("kind")?;
    if kind.is_str("field") {
        let field = rule.get("field")?;
        if field.is_undefined()
            || !includes(
                &facts.get("declaredFields")?,
                "facts.declaredFields",
                &field,
            )?
        {
            return Ok(false);
        }
        let spec = facts.get("spec")?;
        return Ok(!spec.is_nullish() && has_entry_value(&prop(&spec, &field)?));
    }
    if kind.is_str("description") {
        return Ok(has_entry_value(&facts.get("body")?));
    }
    if kind.is_str("workspace") {
        return Ok(facts.get("hasWorkspace")?.truthy());
    }
    let found = kinds_get(kinds, &kind)?;
    if found.is_undefined() {
        return Ok(false);
    }
    // extensionValue(facts.extensions, kind)
    let extensions = facts.get("extensions")?;
    let slot = prop(&extensions, &found.get("extension")?)?;
    Ok(match slot.kind() {
        Kind::Array(_) | Kind::Object(_) => has_entry_value(&prop(&slot, &found.get("property")?)?),
        _ => false,
    })
}

fn unmet<'v>(rules: &'v Js<'_>, facts: &Js<'_>, kinds: &Js<'_>) -> Result<Vec<&'v Value>, String> {
    rules.filter("rules", |rule| {
        Ok(!rule.get("kind")?.is_str(MODULE_ENTRY_RULE_KIND)
            && applies_to(rule, &facts.get("itemType")?)?
            && !is_met(rule, facts, kinds)?)
    })
}

/// Port of `unmetEntryRules` (`packages/engine/src/entryRules.ts:61`).
pub fn unmet_entry_rules(
    rules: Value,
    facts: Value,
    kinds: Option<Value>,
) -> Result<Value, String> {
    let rules = Js::of(&rules);
    let found = unmet(&rules, &Js::of(&facts), &Js::opt(kinds.as_ref()))?;
    Ok(Value::Array(found.into_iter().cloned().collect()))
}

/// `Math.min(a, b)`.
fn math_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() { a } else { b }
    } else {
        a.min(b)
    }
}

/// What `for (const rule of rules)` visits.
fn iterate<'v>(rules: &'v Js<'_>) -> Result<Vec<Js<'v>>, String> {
    match rules.kind() {
        Kind::Array(a) => Ok(a.iter().map(Js::of).collect()),
        // A string yields its characters, a `Map` its entries: none has a `kind`.
        Kind::String(_) => Ok(Vec::new()),
        Kind::Object(o) if o.len() == 1 && o.get("$map").is_some_and(Value::is_array) => {
            Ok(Vec::new())
        }
        Kind::Object(o) if o.len() == 1 && o.get("$set").is_some_and(Value::is_array) => Ok(o
            .get("$set")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |s| s.iter().map(Js::of).collect())),
        _ => Err("TypeError: rules is not iterable".into()),
    }
}

/// Port of `moduleEntryChecks` (`packages/engine/src/entryRules.ts:89`).
pub fn module_entry_checks(rules: Value, item_type: String) -> Result<Value, String> {
    let rules = Js::of(&rules);
    let item_type = Js::owned(Value::String(item_type));
    // (key, module, moduleVersion, rules, timeoutMs), in insertion order.
    let mut checks: Vec<(String, Value, Value, Vec<Value>, f64)> = Vec::new();
    for rule in iterate(&rules)? {
        if !rule.get("kind")?.is_str(MODULE_ENTRY_RULE_KIND) || !applies_to(&rule, &item_type)? {
            continue;
        }
        let module = rule.get("module")?;
        let id = if module.is_nullish() {
            json!("")
        } else {
            module.to_value()
        };
        let version = rule.get("moduleVersion")?;
        let version = if version.is_nullish() {
            Value::Null
        } else {
            version.to_value()
        };
        let pin = if version.is_null() {
            String::new()
        } else {
            Js::of(&version).to_js_string()
        };
        let key = format!("{}\u{0}{pin}", Js::of(&id).to_js_string());
        let timeout = rule.get("timeoutMs")?;
        let timeout = if timeout.is_nullish() {
            DEFAULT_ENTRY_CHECK_TIMEOUT_MS
        } else {
            timeout.to_number()
        };
        let limit = math_min(timeout, MAX_ENTRY_CHECK_TIMEOUT_MS);
        let rule = rule.to_value();
        match checks.iter_mut().find(|check| check.0 == key) {
            None => checks.push((key, id, version, vec![rule], limit)),
            Some(found) => {
                found.3.push(rule);
                found.4 = math_min(found.4, limit);
            }
        }
    }
    Ok(Value::Array(
        checks
            .into_iter()
            .map(|(_, module, version, rules, limit)| {
                json!({ "module": module, "moduleVersion": version, "rules": rules, "timeoutMs": number_value(limit) })
            })
            .collect(),
    ))
}

/// Port of `entryCheckManifestProblems` from @eo/core.
fn entry_check_manifest_problems(manifest: &Js<'_>) -> Result<Vec<String>, String> {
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

/// Port of `entryCheckModuleProblem` (`packages/engine/src/entryRules.ts:118`).
pub fn entry_check_module_problem(module: Value) -> Result<Option<String>, String> {
    let module = Js::of(&module);
    if module.is_undefined() || !module.get("archivedAt")?.is_null() {
        return Ok(Some("is not a module this installation has".into()));
    }
    if module.get("approvedAt")?.is_null() {
        return Ok(Some("has not been approved".into()));
    }
    let manifest = module.get("manifest")?;
    if !matches!(manifest.get("entryCheck")?.kind(), Kind::Bool(true)) {
        return Ok(Some(
            "is not declared an entry check (entryCheck: true in its manifest)".into(),
        ));
    }
    let reaching = entry_check_manifest_problems(&manifest)?;
    if !reaching.is_empty() {
        return Ok(Some(format!(
            "declares more than an entry check may: {}",
            reaching.join(" ")
        )));
    }
    Ok(None)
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

/// Port of `entryRuleWords` from @eo/core, with no module names.
fn entry_rule_words(rule: &Js<'_>, kinds: &Js<'_>) -> Result<String, String> {
    let message = rule.get("message")?;
    if !message.is_nullish() {
        let Kind::String(units) = message.kind() else {
            return Err("TypeError: rule.message?.trim is not a function".into());
        };
        let message = trim(&units);
        if !message.is_empty() {
            return Ok(String::from_utf16_lossy(message));
        }
    }
    let kind = rule.get("kind")?;
    if kind.is_str("field") {
        let field = rule.get("field")?;
        let label = field_label(&if field.is_nullish() {
            Js::owned(json!("field"))
        } else {
            field
        })?;
        let vowel = label
            .first()
            .is_some_and(|u| b"aeiouAEIOU".iter().any(|v| u16::from(*v) == *u));
        return Ok(format!(
            "{} {}",
            if vowel { "an" } else { "a" },
            String::from_utf16_lossy(&label)
        ));
    }
    if kind.is_str("description") {
        return Ok("a description".into());
    }
    if kind.is_str("workspace") {
        return Ok("a workspace".into());
    }
    if kind.is_str(MODULE_ENTRY_RULE_KIND) {
        let module = rule.get("module")?;
        let name = if module.is_nullish() {
            "a module".into()
        } else {
            module.to_js_string()
        };
        return Ok(format!("a pass from \"{name}\""));
    }
    let found = kinds_get(kinds, &kind)?;
    let noun = if found.is_nullish() {
        Js::UNDEFINED
    } else {
        Js::owned(found.get("noun")?.to_value())
    };
    Ok(if noun.is_nullish() {
        format!("\"{}\"", kind.to_js_string())
    } else {
        noun.to_js_string()
    })
}

/// Port of `entryRefusal` (`packages/engine/src/entryRules.ts:128`).
pub fn entry_refusal(
    pipeline_name: String,
    rules: Value,
    facts: Value,
    kinds: Option<Value>,
) -> Result<Value, String> {
    let rules = Js::of(&rules);
    let kinds = Js::opt(kinds.as_ref());
    let found = unmet(&rules, &Js::of(&facts), &kinds)?;
    if found.is_empty() {
        return Ok(Value::Null);
    }
    let words = found
        .into_iter()
        .map(|rule| entry_rule_words(&Js::of(rule), &kinds))
        .collect::<Result<Vec<_>, String>>()?;
    // entryRefusalSentence from @eo/core.
    Ok(Value::String(format!(
        "\"{pipeline_name}\" needs these before work can enter it: {}.",
        words.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Value {
        json!({
            "itemType": "developer:story", "body": "  ", "spec": { "customer": "Acme" },
            "hasWorkspace": false, "declaredFields": ["customer"],
            "extensions": { "jira": { "key": "EO-1" } },
        })
    }

    fn kinds() -> Option<Value> {
        Some(
            json!({ "$map": [["jira_key", { "noun": "a Jira key", "extension": "jira", "property": "key" }]] }),
        )
    }

    #[test]
    fn unmet_rules_keep_their_order() {
        let rules = json!([
            { "kind": "workspace" }, { "kind": "field", "field": "customer" },
            { "kind": "description" }, { "kind": "jira_key" }, { "kind": "module", "module": "m" },
        ]);
        let out = unmet_entry_rules(rules, facts(), kinds()).unwrap();
        assert_eq!(
            out,
            json!([{ "kind": "workspace" }, { "kind": "description" }])
        );
    }

    #[test]
    fn a_missing_pack_kind_stays_shut() {
        let out = unmet_entry_rules(json!([{ "kind": "jira_key" }]), facts(), None).unwrap();
        assert_eq!(out, json!([{ "kind": "jira_key" }]));
        assert!(unmet_entry_rules(json!([{ "kind": "x" }]), facts(), Some(json!({}))).is_err());
    }

    #[test]
    fn module_checks_share_one_run_and_the_tightest_limit() {
        let rules = json!([
            { "kind": "module", "module": "m", "timeoutMs": 5000 },
            { "kind": "module", "module": "m" },
            { "kind": "module", "module": "m", "moduleVersion": 2, "timeoutMs": 9_999_999 },
            { "kind": "module", "types": ["other:type"] },
        ]);
        let out = module_entry_checks(rules, "developer:story".into()).unwrap();
        assert_eq!(out[0]["timeoutMs"], json!(5000));
        assert_eq!(out[0]["rules"].as_array().map(Vec::len), Some(2));
        assert_eq!(out[1]["timeoutMs"], json!(600_000));
        assert_eq!(out.as_array().map(Vec::len), Some(2));
        assert!(module_entry_checks(json!(3), "a".into()).is_err());
    }

    #[test]
    fn module_problems_in_order() {
        let mut module = json!({ "archivedAt": null, "approvedAt": 1,
            "manifest": { "entryCheck": true, "needs": { "create": true, "comment": false, "attach": true } } });
        assert_eq!(
            entry_check_module_problem(module.clone())
                .unwrap()
                .as_deref(),
            Some(
                "declares more than an entry check may: An entry check only reads, so it may not declare needs.create. An entry check only reads, so it may not declare needs.attach."
            )
        );
        module["approvedAt"] = Value::Null;
        assert_eq!(
            entry_check_module_problem(module).unwrap().as_deref(),
            Some("has not been approved")
        );
        assert!(entry_check_module_problem(Value::Null).is_err());
    }

    #[test]
    fn refusal_names_every_rule() {
        let rules = json!([
            { "kind": "description" }, { "kind": "field", "field": "acceptance__criteria", "types": ["developer:story"] },
            { "kind": "workspace", "message": "  a clone  " },
        ]);
        let mut f = facts();
        f["declaredFields"] = json!([]);
        assert_eq!(
            entry_refusal("Delivery".into(), rules, f, kinds()).unwrap(),
            json!(
                "\"Delivery\" needs these before work can enter it: a description, an Acceptance criteria, a clone."
            )
        );
        assert_eq!(
            entry_refusal("D".into(), json!([]), facts(), None).unwrap(),
            Value::Null
        );
    }
}
