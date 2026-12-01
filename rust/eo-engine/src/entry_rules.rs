//! `entryRuleProblems` (`packages/engine/src/entryRules.ts`), native: the sentences a set of
//! entry rules is refused with, for `validatePipeline` and an import (EO-610, EO-736, EO-770).
//!
//! The rest of `entryRules.ts` is `rust/entryrules-rs`'s, and the words a rule is called by are
//! `rust/core-entryrules-rs`'s: both are reused. This one stayed in TypeScript because the item
//! types it reads are a `Map`; natively that is data like the rest.

use crate::js::{JsResult, defined, field, map_get, map_has, map_pairs};
use eo_js::Js;
use serde_json::{Value, json};

// recorded-literal: the constant CORE_ENTRY_RULE_KINDS from @eo/core
const CORE_ENTRY_RULE_KINDS: [&str; 4] = ["field", "description", "workspace", "module"];
// recorded-literal: the constant MODULE_ENTRY_RULE_KIND from @eo/core
const MODULE_ENTRY_RULE_KIND: &str = "module";
// recorded-literal: the constant MAX_ENTRY_CHECK_TIMEOUT_MS from @eo/core
const MAX_ENTRY_CHECK_TIMEOUT_MS: f64 = 600_000.0;

/// The names `Object.prototype` gives every object, which `in` finds on any of them.
const PROTOTYPE_NAMES: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

/// `name in object`, for a plain object read from JSON.
fn has_in(object: &Js<'_>, name: &str) -> JsResult<bool> {
    match object.kind() {
        eo_js::Kind::Object(o) => Ok(o.contains_key(name) || PROTOTYPE_NAMES.contains(&name)),
        eo_js::Kind::Array(a) => Ok(name.parse::<usize>().is_ok_and(|i| i < a.len())
            || name == "length"
            || PROTOTYPE_NAMES.contains(&name)),
        _ => Err(format!(
            "TypeError: Cannot use 'in' operator to search for '{name}' in {}",
            object.to_js_string()
        )),
    }
}

/// `describeDuration`, as `rust/core-limits-rs` ports it.
fn describe_duration(ms: f64) -> JsResult<String> {
    core_limits_rs::port::describe_duration(ms)
}

/// Port of `entryRuleProblems`. Every argument is the TypeScript's value as JSON; `modules` and
/// `module_versions` may be `undefined` (the marker), as the TypeScript's are optional.
pub fn entry_rule_problems(
    rules: &Value,
    item_types: &Value,
    kinds: &Value,
    modules: &Value,
    module_versions: &Value,
) -> JsResult<Vec<String>> {
    let modules_list = defined(modules.clone())
        .map(|m| {
            Js::of(&m)
                .array_for("map", "modules")
                .map(<[Value]>::to_vec)
        })
        .transpose()?;
    let mut names = Vec::new();
    for module in modules_list.as_deref().unwrap_or_default() {
        names.push(json!([field(module, "id")?, field(module, "name")?]));
    }
    let module_names = json!({ "$map": names });
    let kinds_option = defined(kinds.clone());
    let mut problems = Vec::new();

    for rule in Js::of(rules).array_for("flatMap", "rules")? {
        let rule_js = Js::of(rule);
        let words = core_entryrules_rs::port::entry_rule_words(
            rule.clone(),
            kinds_option.clone(),
            Some(module_names.clone()),
        )?;
        let named = format!(
            "The entry rule asking for {}",
            Js::of(&words).to_js_string()
        );
        let kind = rule_js.get("kind")?.to_value();
        let kind_js = Js::of(&kind);
        let known = CORE_ENTRY_RULE_KINDS
            .iter()
            .any(|core| kind_js.is_str(core))
            || kinds_option
                .as_ref()
                .is_some_and(|kinds| map_has(kinds, &kind_js));
        if !known {
            problems.push(format!(
                "The entry rule \"{}\" is a kind nothing installed here can answer.",
                kind_js.to_js_string()
            ));
            continue;
        }

        let mut own = Vec::new();
        let types = rule_js.get("types")?.to_value();
        let types_list = if Js::of(&types).is_nullish() {
            Vec::new()
        } else {
            Js::of(&types).array_for("filter", "rule.types")?.to_vec()
        };
        for each in &types_list {
            if !map_has(item_types, &Js::of(each)) {
                own.push(format!(
                    "{named} names the item type \"{}\", which this project does not have.",
                    Js::of(each).to_js_string()
                ));
            }
        }

        if kind_js.is_str(MODULE_ENTRY_RULE_KIND) {
            let timeout = rule_js.get("timeoutMs")?;
            if !timeout.is_undefined()
                && eo_js::gt(&timeout, &Js::owned(json!(MAX_ENTRY_CHECK_TIMEOUT_MS)))
            {
                own.push(format!(
                    "{named} may take {}, more than the {} any module may.",
                    describe_duration(timeout.to_number())?,
                    describe_duration(MAX_ENTRY_CHECK_TIMEOUT_MS)?
                ));
            }
            let module_id = rule_js.get("module")?.to_value();
            if Js::of(&module_id).is_undefined() {
                own.push("An entry rule that runs a module does not say which module.".into());
            } else if let Some(catalogue) = &modules_list {
                let mut catalogued = None;
                for each in catalogue {
                    if Js::of(each).get("id")?.strict_eq(&Js::of(&module_id)) {
                        catalogued = Some(each);
                        break;
                    }
                }
                let version = rule_js.get("moduleVersion")?.to_value();
                let pinned = match catalogued {
                    Some(catalogued) => Some(modulepins_rs::port::module_at_pin(
                        catalogued.clone(),
                        version.clone(),
                        module_versions.clone(),
                    )?),
                    None => None,
                };
                let shown_name = match catalogued {
                    Some(catalogued) => {
                        let name = Js::of(catalogued).get("name")?.to_value();
                        if Js::of(&name).is_nullish() {
                            module_id.clone()
                        } else {
                            name
                        }
                    }
                    None => module_id.clone(),
                };
                let shown_name = Js::of(&shown_name).to_js_string();
                let runs = if Js::of(&version).is_undefined() || catalogued.is_none() {
                    format!("\"{shown_name}\"")
                } else {
                    format!("\"{shown_name}\" v{}", Js::of(&version).to_js_string())
                };
                let missing = match &pinned {
                    Some(pinned) => Js::of(pinned)
                        .get("missing")?
                        .strict_eq(&Js::owned(json!(true))),
                    None => false,
                };
                let problem = if missing {
                    Some(format!(
                        "\"{shown_name}\" does not have — it was never filed, or is no longer kept"
                    ))
                } else {
                    let module = match &pinned {
                        Some(pinned) => field(pinned, "module")?,
                        None => crate::js::undefined(),
                    };
                    entryrules_rs::port::entry_check_module_problem(module)?
                };
                if let Some(problem) = problem {
                    own.push(format!("The entry rule runs {runs}, which {problem}."));
                }
            }
        }

        if kind_js.is_str("field") {
            let field_name = rule_js.get("field")?.to_value();
            if Js::of(&field_name).is_undefined() {
                own.push(format!("{named} does not say which field."));
                problems.extend(own);
                continue;
            }
            let field_name = Js::of(&field_name).to_js_string();
            let applicable: Vec<Value> = if Js::of(&types).is_undefined() {
                map_pairs(item_types).into_iter().map(|(_, v)| v).collect()
            } else {
                Js::of(&types)
                    .array_for("flatMap", "rule.types")?
                    .iter()
                    .filter_map(|each| map_get(item_types, &Js::of(each)).cloned())
                    .filter(|each| !Js::of(each).is_nullish())
                    .collect()
            };
            let mut declared = false;
            for each in &applicable {
                let properties = Js::of(each).get("specShape")?.to_value();
                let properties = Js::of(&properties).get("properties")?.to_value();
                if has_in(&Js::of(&properties), &field_name)? {
                    declared = true;
                    break;
                }
            }
            if !declared {
                own.push(format!(
                    "{named} needs the field \"{field_name}\", which no item type it applies to on this project declares."
                ));
            }
        }
        problems.extend(own);
    }
    Ok(problems)
}
