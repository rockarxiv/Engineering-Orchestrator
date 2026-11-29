//! The Rust port of `packages/core/src/pipelineVersions.ts`: the words for a pipeline's
//! versions, and the diff between two of them (EO-327).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), so an input the types
//! never promised answers as the original answers it. The `Map` parameters cross as
//! `{"$map": [[k, v], ..]}` and are read the way `Map.get` reads them; the maps the diff builds
//! itself key by SameValueZero, as JS `Map`s do. `entryRuleWords` and `watchLine` are the
//! ported units' own code, included; `describeDuration` and `briefWords` are ported here.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, number_to_string, number_value, string_to_number};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// `entryRuleWords`, as `rust/core-entryrules-rs` ports it.
#[path = "../../core-entryrules-rs/src/port.rs"]
pub mod entry_rules;

/// `watchLine`, as `rust/core-watch-rs` ports it.
#[path = "../../core-watch-rs/src/port.rs"]
pub mod watch;

// recorded-literal: the constant MODULE_ENTRY_RULE_KIND from @eo/core
const MODULE_ENTRY_RULE_KIND: &str = "module";
const MODULE_UPDATE_AUTHOR_PREFIX: &str = "module:";

/// The fields of a step a diff reports on, in the order it lists them.
const DIFFED_FIELDS: [&str; 12] = [
    "name",
    "type",
    "agentId",
    "entryAction",
    "instructionsSummary",
    "isTerminal",
    "planMode",
    "offBoard",
    "position",
    "results",
    "watch",
    "brief",
];

/// And of a route, in the order it lists them.
const DIFFED_ROUTE_FIELDS: [&str; 5] = ["target", "label", "tone", "position", "traversalLimit"];

// recorded-literal: the constant PipelineStepViewSchema.shape.type's options from @eo/core
const STEP_TYPES: [&str; 4] = ["agent", "user", "builtin", "module"];

/// A `Map` key under SameValueZero: primitives by value. An object or an array read from JSON
/// is never the same object as another, so it has no key and matches nothing.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Key {
    Undefined,
    Null,
    Bool(bool),
    Num(u64),
    Text(String),
    Str(Vec<u16>),
}

fn key(v: &Js<'_>) -> Option<Key> {
    if let Some(Value::String(s)) = v.json() {
        return Some(Key::Text(s.clone()));
    }
    Some(match v.kind() {
        Kind::Undefined => Key::Undefined,
        Kind::Null => Key::Null,
        Kind::Bool(b) => Key::Bool(b),
        // SameValueZero: -0 is 0, and every NaN is the same key.
        Kind::Number(0.0) => Key::Num(0),
        Kind::Number(n) if n.is_nan() => Key::Num(0x7ff8_0000_0000_0000),
        Kind::Number(n) => Key::Num(n.to_bits()),
        Kind::String(u) => Key::Str(u),
        Kind::Array(_) | Kind::Object(_) => return None,
    })
}

/// A JS `Map` built here: insertion order, a later `set` replacing the value in place.
#[derive(Default)]
struct JsMap<'v> {
    index: HashMap<Key, usize>,
    entries: Vec<(Js<'v>, Js<'v>)>,
}

impl<'v> JsMap<'v> {
    fn set(&mut self, k: Js<'v>, v: Js<'v>) {
        let Some(found) = key(&k) else {
            self.entries.push((k, v));
            return;
        };
        match self.index.get(&found) {
            Some(&at) => self.entries[at].1 = v,
            None => {
                self.index.insert(found, self.entries.len());
                self.entries.push((k, v));
            }
        }
    }

    fn get(&self, k: &Js<'_>) -> Js<'v> {
        key(k)
            .and_then(|k| self.index.get(&k))
            .map_or(Js::UNDEFINED, |&at| self.entries[at].1.clone())
    }

    fn has(&self, k: &Js<'_>) -> bool {
        key(k).is_some_and(|k| self.index.contains_key(&k))
    }
}

/// `map.get(key)` (or `map?.get(key)` when `optional`) on a `Map` that crossed as
/// `{"$map": [[k, v], ..]}`.
fn map_get<'v>(map: &'v Js<'_>, name: &str, optional: bool, k: &Js<'_>) -> Result<Js<'v>, String> {
    if map.is_nullish() {
        if optional {
            return Ok(Js::UNDEFINED);
        }
        map.get("get")?;
    }
    let entries = match map.kind() {
        Kind::Object(o) if o.len() == 1 => o.get("$map").and_then(Value::as_array),
        _ => None,
    };
    let Some(entries) = entries else {
        let dot = if optional { "?." } else { "." };
        return Err(format!("TypeError: {name}{dot}get is not a function"));
    };
    let Some(wanted) = key(k) else {
        return Ok(Js::UNDEFINED);
    };
    let hit = entries
        .iter()
        .find_map(|entry| match entry.as_array().map(Vec::as_slice) {
            Some([ek, v]) if key(&Js::of(ek)).as_ref() == Some(&wanted) => Some(v),
            _ => None,
        });
    Ok(hit.map_or(Js::UNDEFINED, Js::of))
}

/// `a ?? b`.
fn or_else<'v>(a: Js<'v>, b: impl FnOnce() -> Js<'v>) -> Js<'v> {
    if a.is_nullish() { b() } else { a }
}

fn text(s: impl Into<String>) -> Js<'static> {
    Js::owned(Value::String(s.into()))
}

/// `versionLabel` on whatever it is handed.
fn label(number: &Js<'_>) -> String {
    format!("v{}", number.to_js_string())
}

/// Port of `versionLabel` (`packages/core/src/pipelineVersions.ts:76`).
pub fn version_label(number: f64) -> Result<String, String> {
    Ok(format!("v{}", number_to_string(number)))
}

/// Port of `moduleUpdateAuthor` (`packages/core/src/pipelineVersions.ts:88`).
pub fn module_update_author(slug: String, number: f64) -> Result<String, String> {
    Ok(format!(
        "{MODULE_UPDATE_AUTHOR_PREFIX}{slug}@{}",
        number_to_string(number)
    ))
}

/// `value.method(...)` on a value that must be a string to have the method.
fn string_for(value: &Js<'_>, path: &str, method: &str) -> Result<String, String> {
    if value.is_nullish() {
        value.get(method)?;
    }
    value
        .as_string()
        .ok_or_else(|| format!("TypeError: {path}.{method} is not a function"))
}

/// Port of `moduleUpdateOfAuthor` (`packages/core/src/pipelineVersions.ts:97`).
pub fn module_update_of_author(created_by: Value) -> Result<Value, String> {
    let created_by = Js::of(&created_by);
    if created_by.is_null() {
        return Ok(Value::Null);
    }
    let created_by = string_for(&created_by, "createdBy", "startsWith")?;
    let Some(named) = created_by.strip_prefix(MODULE_UPDATE_AUTHOR_PREFIX) else {
        return Ok(Value::Null);
    };
    let Some(at) = named.rfind('@').filter(|at| *at > 0) else {
        return Ok(json!({ "slug": named, "version": null }));
    };
    let number = string_to_number(&named[at + 1..]);
    let version = if number.is_finite() && number.fract() == 0.0 && number > 0.0 {
        number_value(number)
    } else {
        Value::Null
    };
    Ok(json!({ "slug": &named[..at], "version": version }))
}

/// Port of `pipelineUpdatedBanner` (`packages/core/src/pipelineVersions.ts:121`).
pub fn pipeline_updated_banner(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    let current = label(&input.get("current")?);
    let by = input.get("by")?;
    let by = if by.is_null() {
        String::new()
    } else {
        format!(" by {}", by.to_js_string())
    };
    let older = input.get("older")?;
    let mut finishing = older.filter("input.older", |older| {
        Ok(eo_js::gt(&older.get("items")?, &Js::owned(json!(0))))
    })?;
    // V8 reads a comparator's NaN as 0 (`SortCompareUserFn`), which `eo_js::sort` does not.
    eo_js::sort(&mut finishing, |a, b| {
        let order = Js::of(b).get("number")?.to_number() - Js::of(a).get("number")?.to_number();
        Ok(if order.is_nan() { 0.0 } else { order })
    })?;
    let mut parts = vec![format!("Pipeline updated to {current}{by}")];
    for older in finishing {
        let older = Js::of(older);
        let items = older.get("items")?;
        let noun = if items.strict_eq(&Js::owned(json!(1))) {
            "item finishes"
        } else {
            "items finish"
        };
        parts.push(format!(
            "{} {noun} on {}",
            items.to_js_string(),
            label(&older.get("number")?)
        ));
    }
    Ok(parts.join(" · "))
}

/// Port of `ghostColumnLabel` (`packages/core/src/pipelineVersions.ts:139`).
pub fn ghost_column_label(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    Ok(format!(
        "{} ({}) · {} finishing",
        input.get("stepName")?.to_js_string(),
        label(&input.get("number")?),
        input.get("holding")?.to_js_string()
    ))
}

/// Port of `stepNotInVersionMessage` (`packages/core/src/pipelineVersions.ts:165`).
pub fn step_not_in_version_message(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    let name = input.get("stepName")?.to_js_string();
    let version = label(&input.get("number")?);
    Ok(format!(
        "\"{name}\" is not part of {version}, and this item finishes on {version}. \
         Move it to a step {version} has — the board draws those, including any it is the last to hold — or leave it where it is."
    ))
}

/// Port of `shown`: null for nothing, yes or no for a boolean, else `String(value)`.
fn shown(value: &Js<'_>) -> Value {
    match value.kind() {
        Kind::Undefined | Kind::Null => Value::Null,
        Kind::Bool(b) => json!(if b { "yes" } else { "no" }),
        _ => Value::String(value.to_js_string()),
    }
}

/// `list.length === 0`.
fn is_empty_list(list: &Js<'_>) -> Result<bool, String> {
    Ok(list.get("length")?.strict_eq(&Js::owned(json!(0))))
}

/// Port of `shownResults`.
fn shown_results(results: &Js<'_>) -> Result<String, String> {
    if is_empty_list(results)? {
        return Ok("none".into());
    }
    let mut lines = Vec::new();
    for result in results.array_for("map", "results")? {
        let result = Js::of(result);
        let reason = if result.get("requiresComment")?.truthy() {
            ", reason required"
        } else {
            ""
        };
        lines.push(format!(
            "{} \"{}\" ({}{reason})",
            result.get("key")?.to_js_string(),
            result.get("label")?.to_js_string(),
            result.get("tone")?.to_js_string()
        ));
    }
    Ok(lines.join(", "))
}

/// Port of `shownEntryRules` (`packages/core/src/pipelineVersions.ts:407`).
pub fn shown_entry_rules(rules: Value, module_names: Option<Value>) -> Result<String, String> {
    let rules = Js::of(&rules);
    let module_names = Js::opt(module_names.as_ref());
    entry_rules_line(&rules, &module_names)
}

fn entry_rules_line(rules: &Js<'_>, module_names: &Js<'_>) -> Result<String, String> {
    if is_empty_list(rules)? {
        return Ok("none".into());
    }
    let lines = rules
        .array_for("map", "rules")?
        .iter()
        .map(|rule| entry_rule_line(&Js::of(rule), module_names, &Js::UNDEFINED))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(lines.join(", "))
}

/// `Value` of an optional argument, `undefined` as `None`.
fn arg(value: &Js<'_>) -> Option<Value> {
    value.json().cloned()
}

/// `describeDuration` over any value: `%` and `/` read it as a number, the last line prints it.
fn describe_duration(ms: &Js<'_>) -> String {
    let n = ms.to_number();
    let plural = |n: f64| if n == 1.0 { "" } else { "s" };
    if n % 60_000.0 == 0.0 {
        let minutes = n / 60_000.0;
        return format!("{} minute{}", number_to_string(minutes), plural(minutes));
    }
    if n % 1000.0 == 0.0 {
        let seconds = n / 1000.0;
        return format!("{} second{}", number_to_string(seconds), plural(seconds));
    }
    format!("{}ms", ms.to_js_string())
}

fn entry_rule_line(rule: &Js<'_>, module_names: &Js<'_>, kinds: &Js<'_>) -> Result<String, String> {
    let is_module =
        |rule: &Js<'_>| Ok::<bool, String>(rule.get("kind")?.is_str(MODULE_ENTRY_RULE_KIND));
    let pinned = if is_module(rule)? && !rule.get("moduleVersion")?.is_undefined() {
        format!(" {}", label(&rule.get("moduleVersion")?))
    } else {
        String::new()
    };
    let words = if is_module(rule)? && !rule.get("message")?.is_undefined() {
        let message = rule.get("message")?.to_js_string();
        let module = rule.get("module")?;
        let id = or_else(module.clone(), || text(""));
        let named = map_get(module_names, "moduleNames", true, &id)?;
        let name = or_else(or_else(named, || module), || text("a module"));
        format!(
            "{message} (a pass from \"{}\"{pinned})",
            name.to_js_string()
        )
    } else {
        let words = entry_rules::entry_rule_words(rule.to_value(), arg(kinds), arg(module_names))?;
        format!("{}{pinned}", Js::of(&words).to_js_string())
    };
    let limit = if is_module(rule)? && !rule.get("timeoutMs")?.is_undefined() {
        format!(", within {}", describe_duration(&rule.get("timeoutMs")?))
    } else {
        String::new()
    };
    let types = rule.get("types")?;
    let types = if types.is_undefined() {
        String::new()
    } else {
        format!(" ({})", join(&types, "rule.types", ", ")?)
    };
    Ok(format!("{words}{limit}{types}"))
}

/// `list.join(separator)`: nullish elements as empty strings.
fn join(list: &Js<'_>, name: &str, separator: &str) -> Result<String, String> {
    let parts: Vec<String> = list
        .array_for("join", name)?
        .iter()
        .map(|v| {
            let v = Js::of(v);
            if v.is_nullish() {
                String::new()
            } else {
                v.to_js_string()
            }
        })
        .collect();
    Ok(parts.join(separator))
}

/// Port of `shownEntryRule` (`packages/core/src/pipelineVersions.ts:418`).
pub fn shown_entry_rule(
    rule: Value,
    module_names: Option<Value>,
    kinds: Option<Value>,
) -> Result<String, String> {
    entry_rule_line(
        &Js::of(&rule),
        &Js::opt(module_names.as_ref()),
        &Js::opt(kinds.as_ref()),
    )
}

/// `briefPartWords`, with the diff's own map of step names.
fn brief_part_words(part: &Js<'_>, names: &JsMap<'_>) -> Result<String, String> {
    let show = part.get("show")?;
    if show.is_str("output") {
        let step = part.get("step")?;
        let name = or_else(names.get(&step), || step);
        return Ok(format!("the newest output of {}", name.to_js_string()));
    }
    if show.is_str("field") {
        return Ok(format!(
            "the field \"{}\"",
            part.get("field")?.to_js_string()
        ));
    }
    let what = or_else(part.get("kind")?, || text("comment")).to_js_string();
    let role = part.get("role")?;
    Ok(if role.is_undefined() {
        format!("the newest {what}")
    } else {
        format!("the newest {what} by {}", role.to_js_string())
    })
}

/// `briefWords`: a whole brief in words, or "the default".
fn brief_words(brief: &Js<'_>, names: &JsMap<'_>) -> Result<String, String> {
    if brief.is_nullish() || is_empty_list(brief)? {
        return Ok("the default".into());
    }
    let parts = brief
        .array_for("map", "brief")?
        .iter()
        .map(|part| brief_part_words(&Js::of(part), names))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(parts.join(", then "))
}

/// What the diff is read against: the step names, the module names and the agent names.
struct Names<'a, 'v> {
    steps: JsMap<'v>,
    modules: &'a Js<'a>,
    agents: &'a Js<'a>,
}

impl Names<'_, '_> {
    /// `agentNames.get(id) ?? id`.
    fn agent(&self, id: Js<'_>) -> Result<Value, String> {
        let named = map_get(self.agents, "agentNames", false, &id)?;
        Ok(or_else(named, || id).to_value())
    }

    /// Port of `shownStepField`: one field of a step, as the diff prints it.
    fn step_field(&self, field: &str, step: &Js<'_>) -> Result<Value, String> {
        Ok(match field {
            "results" => Value::String(shown_results(&step.get("results")?)?),
            "agentId" => {
                let id = step.get("agentId")?;
                if id.is_null() {
                    Value::Null
                } else {
                    self.agent(id)?
                }
            }
            "brief" => Value::String(brief_words(&step.get("brief")?, &self.steps)?),
            "watch" => {
                let line = watch::watch_line(step.to_value())?;
                if Js::of(&line).is_nullish() {
                    json!("runs once")
                } else {
                    line
                }
            }
            _ => shown(&step.get(field)?),
        })
    }

    /// Port of `stepKind`: null for a terminal step and for a type this build does not know.
    fn kind(step: &Js<'_>) -> Result<Value, String> {
        if step.get("isTerminal")?.truthy() {
            return Ok(Value::Null);
        }
        let step_type = step.get("type")?;
        Ok(if STEP_TYPES.iter().any(|t| step_type.is_str(t)) {
            json!({
                "type": step_type.to_value(),
                "agentId": step.get("agentId")?.to_value(),
                "entryAction": step.get("entryAction")?.to_value(),
            })
        } else {
            Value::Null
        })
    }

    /// Port of `stepAgentName`.
    fn agent_name(&self, step: &Js<'_>) -> Result<Value, String> {
        if !step.get("type")?.is_str("agent") || step.get("agentId")?.is_null() {
            return Ok(Value::Null);
        }
        self.agent(step.get("agentId")?)
    }

    fn row(
        &self,
        id: &Js<'_>,
        step: &Js<'_>,
        change: &str,
        fields: Vec<Value>,
    ) -> Result<Value, String> {
        Ok(json!({
            "stepId": id.to_value(),
            "name": step.get("name")?.to_value(),
            "change": change,
            "kind": Self::kind(step)?,
            "agent": self.agent_name(step)?,
            "fields": fields,
        }))
    }

    /// `names.get(id) ?? id`, for a route's ends.
    fn step_name(&self, id: Js<'_>) -> Value {
        or_else(self.steps.get(&id), || id).to_value()
    }

    /// Port of `moduleVersionChange`.
    fn module_version_change(&self, was: &Js<'_>, step: &Js<'_>) -> Result<Option<Value>, String> {
        let (was_pin, pin) = (was.get("moduleVersion")?, step.get("moduleVersion")?);
        if was_pin.is_null() || pin.is_null() {
            return Ok(None);
        }
        let same_action = was.get("entryAction")?.strict_eq(&step.get("entryAction")?);
        if same_action && was_pin.strict_eq(&pin) {
            return Ok(None);
        }
        let name = |id: Js<'_>| -> Result<String, String> {
            let key = or_else(id.clone(), || text(""));
            let named = map_get(self.modules, "moduleNames", true, &key)?;
            Ok(or_else(or_else(named, || id), || text("module")).to_js_string())
        };
        let before = format!("{} {}", name(was.get("entryAction")?)?, label(&was_pin));
        let after = if was.get("entryAction")?.strict_eq(&step.get("entryAction")?) {
            label(&pin)
        } else {
            format!("{} {}", name(step.get("entryAction")?)?, label(&pin))
        };
        Ok(Some(
            json!({ "field": "module", "before": before, "after": after }),
        ))
    }

    /// Port of the diff's `shownFor`: one field of a route.
    fn route_field(&self, field: &str, route: &Js<'_>) -> Result<Value, String> {
        Ok(match field {
            "target" => self.step_name(route.get("target")?),
            "traversalLimit" => {
                let limit = route.get("traversalLimit")?;
                if limit.is_nullish() {
                    json!("no limit")
                } else {
                    Value::String(limit.to_js_string())
                }
            }
            _ => shown(&route.get(field)?),
        })
    }

    /// Port of `listedFields`, each with one side null.
    fn listed(&self, route: &Js<'_>, after: bool) -> Result<Vec<Value>, String> {
        let mut fields = Vec::new();
        for field in DIFFED_ROUTE_FIELDS {
            if field == "traversalLimit" && route.get("traversalLimit")?.is_nullish() {
                continue;
            }
            let value = self.route_field(field, route)?;
            fields.push(if after {
                json!({ "field": field, "before": null, "after": value })
            } else {
                json!({ "field": field, "before": value, "after": null })
            });
        }
        Ok(fields)
    }
}

/// `new Map(list.map((x) => [keyOf(x), x]))`.
fn keyed<'v>(
    list: &'v Js<'_>,
    name: &str,
    mut key_of: impl FnMut(&Js<'_>) -> Result<Value, String>,
) -> Result<JsMap<'v>, String> {
    let mut map = JsMap::default();
    let pairs = list
        .array_for("map", name)?
        .iter()
        .map(|v| {
            let v = Js::of(v);
            Ok((Js::owned(key_of(&v)?), v))
        })
        .collect::<Result<Vec<_>, String>>()?;
    for (k, v) in pairs {
        map.set(k, v);
    }
    Ok(map)
}

/// Port of `diffVersions` (`packages/core/src/pipelineVersions.ts:492`).
pub fn diff_versions(
    from: Value,
    to: Value,
    module_names: Option<Value>,
    agent_names: Option<Value>,
) -> Result<Value, String> {
    let (from, to) = (Js::of(&from), Js::of(&to));
    let modules = Js::opt(module_names.as_ref());
    let empty_map = json!({ "$map": [] });
    let agents = match Js::opt(agent_names.as_ref()) {
        a if a.is_undefined() => Js::of(&empty_map),
        a => a,
    };
    let (from_steps, to_steps) = (from.get("steps")?, to.get("steps")?);
    let step_id = |step: &Js<'_>| -> Result<Value, String> { Ok(step.get("id")?.to_value()) };
    let before = keyed(&from_steps, "from.steps", step_id)?;
    let after = keyed(&to_steps, "to.steps", step_id)?;
    let mut steps_named = JsMap::default();
    for list in [&from_steps, &to_steps] {
        for step in list.array_for("map", "steps")? {
            let step = Js::of(step);
            let (id, name) = (step.get("id")?.to_value(), step.get("name")?.to_value());
            steps_named.set(Js::owned(id), Js::owned(name));
        }
    }
    let names = Names {
        steps: steps_named,
        modules: &modules,
        agents: &agents,
    };

    let mut steps = Vec::new();
    for (id, step) in &after.entries {
        let was = before.get(id);
        if !was.truthy() {
            steps.push(names.row(id, step, "added", Vec::new())?);
            continue;
        }
        let mut fields = Vec::new();
        for field in DIFFED_FIELDS {
            let same = if field == "agentId" {
                was.get("agentId")?.strict_eq(&step.get("agentId")?)
            } else {
                let (b, a) = (
                    names.step_field(field, &was)?,
                    names.step_field(field, step)?,
                );
                Js::of(&b).strict_eq(&Js::of(&a))
            };
            if !same {
                let label = if field == "agentId" { "agent" } else { field };
                fields.push(json!({
                    "field": label,
                    "before": names.step_field(field, &was)?,
                    "after": names.step_field(field, step)?,
                }));
            }
        }
        if let Some(pin) = names.module_version_change(&was, step)? {
            fields.push(pin);
        }
        if !fields.is_empty() {
            steps.push(names.row(id, step, "changed", fields)?);
        }
    }
    for (id, step) in &before.entries {
        if !after.has(id) {
            steps.push(names.row(id, step, "removed", Vec::new())?);
        }
    }

    let route_key = |route: &Js<'_>| -> Result<Value, String> {
        Ok(Value::String(format!(
            "{}\u{0}{}",
            route.get("fromStepId")?.to_js_string(),
            route.get("resultKey")?.to_js_string()
        )))
    };
    let (from_routes, to_routes) = (from.get("routes")?, to.get("routes")?);
    let before_routes = keyed(&from_routes, "from.routes", route_key)?;
    let after_routes = keyed(&to_routes, "to.routes", route_key)?;
    let mut routes = Vec::new();
    for (k, route) in &after_routes.entries {
        let was = before_routes.get(k);
        let from_step_name = names.step_name(route.get("fromStepId")?);
        let result_key = route.get("resultKey")?.to_value();
        let head = |change: &str, fields: Vec<Value>| json!({ "fromStepName": from_step_name, "resultKey": result_key, "change": change, "fields": fields });
        if !was.truthy() {
            routes.push(head("added", names.listed(route, true)?));
            continue;
        }
        let mut fields = Vec::new();
        for field in DIFFED_ROUTE_FIELDS {
            let (b, a) = (
                names.route_field(field, &was)?,
                names.route_field(field, route)?,
            );
            if !Js::of(&b).strict_eq(&Js::of(&a)) {
                fields.push(json!({
                    "field": field,
                    "before": names.route_field(field, &was)?,
                    "after": names.route_field(field, route)?,
                }));
            }
        }
        if !fields.is_empty() {
            routes.push(head("changed", fields));
        }
    }
    for (k, route) in &before_routes.entries {
        if after_routes.has(k) {
            continue;
        }
        let mut row = Map::new();
        row.insert(
            "fromStepName".into(),
            names.step_name(route.get("fromStepId")?),
        );
        row.insert("resultKey".into(), route.get("resultKey")?.to_value());
        row.insert("change".into(), json!("removed"));
        row.insert("fields".into(), Value::Array(names.listed(route, false)?));
        routes.push(Value::Object(row));
    }

    let empty = json!([]);
    let rules_before = or_else(from.get("entryRules")?, || Js::of(&empty));
    let rules_after = or_else(to.get("entryRules")?, || Js::of(&empty));
    let (mut b, mut a) = (String::new(), String::new());
    write_json(&rules_before, &mut b);
    write_json(&rules_after, &mut a);
    let entry_rules = if b == a {
        Value::Null
    } else {
        json!({
            "before": entry_rules_line(&rules_before, &modules)?,
            "after": entry_rules_line(&rules_after, &modules)?,
        })
    };

    Ok(json!({
        "from": from.get("number")?.to_value(),
        "to": to.get("number")?.to_value(),
        "steps": steps,
        "routes": routes,
        "entryRules": entry_rules,
    }))
}

/// `JSON.stringify`: undefined properties dropped, undefined and non-finite numbers as null.
/// (Copied from `rust/core-webhook-rs`.)
fn write_json(v: &Js<'_>, out: &mut String) {
    match v.kind() {
        Kind::Undefined | Kind::Null => out.push_str("null"),
        Kind::Bool(b) => out.push_str(if b { "true" } else { "false" }),
        Kind::Number(n) if n.is_finite() => out.push_str(&number_to_string(n)),
        Kind::Number(_) => out.push_str("null"),
        Kind::String(u) => write_string(&u, out),
        Kind::Array(a) => {
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(&Js::of(item), out);
            }
            out.push(']');
        }
        Kind::Object(o) => {
            out.push('{');
            let entries = o.iter().map(|(k, inner)| (k, Js::of(inner)));
            for (i, (k, inner)) in entries.filter(|(_, x)| !x.is_undefined()).enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(&k.encode_utf16().collect::<Vec<_>>(), out);
                out.push(':');
                write_json(&inner, out);
            }
            out.push('}');
        }
    }
}

/// A JSON string as `JSON.stringify` writes it, lone surrogates escaped.
fn write_string(units: &[u16], out: &mut String) {
    out.push('"');
    for c in char::decode_utf16(units.iter().copied()) {
        match c {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\u{8}') => out.push_str("\\b"),
            Ok('\u{c}') => out.push_str("\\f"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok(c) if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            Ok(c) => out.push(c),
            Err(e) => out.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, name: &str) -> Value {
        json!({
            "id": id, "position": 1, "name": name, "type": "agent", "agentId": "a1",
            "entryAction": null, "instructionsSummary": "do it", "isTerminal": false,
            "planMode": false, "offBoard": false, "results": [], "watch": null,
            "moduleVersion": null, "brief": null,
        })
    }

    #[test]
    fn labels_and_authors() {
        assert_eq!(version_label(6.0).unwrap(), "v6");
        assert_eq!(
            module_update_author("notify".into(), 3.0).unwrap(),
            "module:notify@3"
        );
        assert_eq!(
            module_update_of_author(json!("module:a@b@4")).unwrap(),
            json!({ "slug": "a@b", "version": 4 })
        );
        assert_eq!(
            module_update_of_author(json!("module:@4")).unwrap(),
            json!({ "slug": "@4", "version": null })
        );
        assert_eq!(module_update_of_author(Value::Null).unwrap(), Value::Null);
        assert!(module_update_of_author(eo_js::undefined_value()).is_err());
        let banner = pipeline_updated_banner(json!({
            "current": 7, "by": "Dana",
            "older": [{ "number": 5, "items": 1 }, { "number": 6, "items": 3 }, { "number": 4, "items": 0 }],
        }))
        .unwrap();
        assert_eq!(
            banner,
            "Pipeline updated to v7 by Dana · 3 items finish on v6 · 1 item finishes on v5"
        );
    }

    #[test]
    fn diff_lists_fields_by_name() {
        let mut renamed = step("s1", "Review");
        renamed["agentId"] = json!("a2");
        renamed["brief"] =
            json!([{ "show": "output", "step": "s0" }, { "show": "comment", "role": "human" }]);
        let from = json!({ "number": 1, "steps": [step("s0", "Build"), step("s1", "Check")], "routes": [
            { "fromStepId": "s0", "resultKey": "ok", "label": "OK", "target": "s1", "tone": "good", "position": 0 },
        ] });
        let to = json!({ "number": 2, "steps": [step("s0", "Build"), renamed], "routes": [
            { "fromStepId": "s0", "resultKey": "ok", "label": "Done", "target": "terminal", "tone": "good", "position": 0, "traversalLimit": 2 },
        ], "entryRules": [{ "kind": "module", "module": "m", "message": "Passes", "timeoutMs": 90_000, "types": ["bug"] }] });
        let agents = json!({ "$map": [["a1", "Ada"], ["a2", "Bob"]] });
        let modules = json!({ "$map": [["m", "Lint"]] });
        let diff = diff_versions(from, to, Some(modules), Some(agents)).unwrap();
        let fields = &diff["steps"][0]["fields"];
        assert_eq!(
            fields[0],
            json!({ "field": "name", "before": "Check", "after": "Review" })
        );
        assert_eq!(
            fields[1],
            json!({ "field": "agent", "before": "Ada", "after": "Bob" })
        );
        assert_eq!(
            fields[2]["after"],
            json!("the newest output of Build, then the newest comment by human")
        );
        assert_eq!(diff["steps"][0]["agent"], json!("Bob"));
        let route = &diff["routes"][0];
        assert_eq!(route["fromStepName"], json!("Build"));
        assert_eq!(
            route["fields"][0],
            json!({ "field": "target", "before": "Review", "after": "terminal" })
        );
        assert_eq!(
            route["fields"][2],
            json!({ "field": "traversalLimit", "before": "no limit", "after": "2" })
        );
        assert_eq!(
            diff["entryRules"],
            json!({ "before": "none", "after": "Passes (a pass from \"Lint\"), within 90 seconds (bug)" })
        );
        assert!(diff_versions(json!({ "steps": 3 }), json!({}), None, None).is_err());
        let agent_step = json!({ "number": 1, "steps": [step("s", "S")], "routes": [] });
        let none = json!({ "number": 2, "steps": [], "routes": [] });
        assert!(diff_versions(agent_step, none, None, Some(Value::Null)).is_err());
    }
}
