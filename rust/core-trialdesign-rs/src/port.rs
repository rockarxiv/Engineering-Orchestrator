//! The Rust port of `packages/core/src/trialDesign.ts`: classifying a later draft against the
//! design a person approved for a trial.
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), the `Map`s keep JS
//! insertion order (a repeated key keeps its first place and takes the last value), and the
//! `JSON.stringify` comparisons are made on the same text JS writes. `shownEntryRules` comes
//! from @eo/core's `pipelineVersions.ts`, and its `entryRuleWords` from the
//! `core-entryrules-rs` port.

#![forbid(unsafe_code)]

#[path = "../../core-entryrules-rs/src/port.rs"]
pub mod entryrules;

use eo_js::{Js, Kind, gt, lt, number_to_string};
use serde_json::{Value, json};
use std::borrow::Cow;

// recorded-literal: the constant MODULE_ENTRY_RULE_KIND from @eo/core
const MODULE_ENTRY_RULE_KIND: &str = "module";

/// `JSON.stringify`: undefined properties dropped, undefined and non-finite numbers as null.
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

fn stringify(v: &Js<'_>) -> String {
    let mut out = String::new();
    write_json(v, &mut out);
    out
}

/// `JSON.stringify(values)` of an array literal.
fn stringify_list(values: Vec<Js<'_>>) -> String {
    stringify(&Js::owned(Value::Array(
        values.iter().map(Js::to_value).collect(),
    )))
}

/// `value ?? null`.
fn or_null(v: Js<'_>) -> Js<'_> {
    if v.is_nullish() {
        Js::owned(Value::Null)
    } else {
        v
    }
}

/// `` `${value ?? fallback}` ``.
fn or_words(v: &Js<'_>, fallback: &str) -> String {
    if v.is_nullish() {
        fallback.to_owned()
    } else {
        v.to_js_string()
    }
}

/// `(a ?? null) !== (b ?? null)`.
fn differ_or_null(a: Js<'_>, b: Js<'_>) -> bool {
    !or_null(a).strict_eq(&or_null(b))
}

/// SameValueZero, the equality `Map` keys use.
fn same_value_zero(a: &Js<'_>, b: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    a.strict_eq(b) || (nan(a) && nan(b))
}

/// A JS `Map` keyed by a property of each element: `new Map(list.map((x) => [x[key], x]))`.
struct ByKey<'v>(Vec<(Js<'v>, &'v Value)>);

impl<'v> ByKey<'v> {
    fn new(list: &'v Js<'_>, name: &str, key: &str) -> Result<Self, String> {
        let mut map = ByKey(Vec::new());
        for item in list.array_for("map", name)? {
            let k = Js::owned(Js::of(item).get(key)?.to_value());
            match map.0.iter_mut().find(|(seen, _)| same_value_zero(seen, &k)) {
                Some(slot) => slot.1 = item,
                None => map.0.push((k, item)),
            }
        }
        Ok(map)
    }

    fn get(&self, key: &Js<'_>) -> Option<&'v Value> {
        self.0
            .iter()
            .find(|(k, _)| same_value_zero(k, key))
            .map(|(_, v)| *v)
    }

    fn has(&self, key: &Js<'_>) -> bool {
        self.get(key).is_some()
    }
}

/// `list` as `for…of` and spread iterate it.
fn iterate<'v>(v: &'v Js<'_>, name: &str) -> Result<Cow<'v, [Value]>, String> {
    match v.kind() {
        Kind::Array(a) => Ok(Cow::Borrowed(a)),
        Kind::String(u) => Ok(Cow::Owned(
            char::decode_utf16(u.iter().copied())
                .map(|c| {
                    c.map_or_else(
                        |e| json!({ "$utf16": [e.unpaired_surrogate()] }),
                        |c| Value::String(c.to_string()),
                    )
                })
                .collect(),
        )),
        _ => Err(format!("TypeError: {name} is not iterable")),
    }
}

/// `list.join(", ")`.
fn join(list: &Js<'_>, name: &str) -> Result<String, String> {
    let items = list.array_for("join", name)?;
    Ok(items
        .iter()
        .map(|item| or_words(&Js::of(item), ""))
        .collect::<Vec<_>>()
        .join(", "))
}

/// `describeDuration` from @eo/core, over any value.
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

/// `shownEntryRule(rule)` from @eo/core, with no module names and no kinds.
fn shown_entry_rule(rule: &Js<'_>) -> Result<String, String> {
    let module = rule.get("kind")?.is_str(MODULE_ENTRY_RULE_KIND);
    let version = if module {
        rule.get("moduleVersion")?
    } else {
        Js::UNDEFINED
    };
    let pinned = if version.is_undefined() {
        String::new()
    } else {
        format!(" v{}", version.to_js_string())
    };
    let message = if module {
        rule.get("message")?
    } else {
        Js::UNDEFINED
    };
    let words = if message.is_undefined() {
        let words = entryrules::entry_rule_words(rule.to_value(), None, None)?;
        format!("{}{pinned}", Js::of(&words).to_js_string())
    } else {
        let named = or_words(&rule.get("module")?, "a module");
        format!(
            "{} (a pass from \"{named}\"{pinned})",
            message.to_js_string()
        )
    };
    let timeout = if module {
        rule.get("timeoutMs")?
    } else {
        Js::UNDEFINED
    };
    let limit = if timeout.is_undefined() {
        String::new()
    } else {
        format!(", within {}", describe_duration(&timeout))
    };
    let types = rule.get("types")?;
    let types = if types.is_undefined() {
        String::new()
    } else {
        format!(" ({})", join(&types, "rule.types")?)
    };
    Ok(format!("{words}{limit}{types}"))
}

/// `shownEntryRules(rules)` from @eo/core.
fn shown_entry_rules(rules: &Js<'_>) -> Result<String, String> {
    if rules.get("length")?.strict_eq(&Js::owned(json!(0))) {
        return Ok("none".into());
    }
    let shown = rules
        .array_for("map", "rules")?
        .iter()
        .map(|rule| shown_entry_rule(&Js::of(rule)))
        .collect::<Result<Vec<_>, String>>()?;
    Ok(shown.join(", "))
}

/// Port of `settingsOf` (`packages/core/src/trialDesign.ts:196`).
fn settings_of(step: &Js<'_>) -> Result<String, String> {
    Ok(stringify_list(vec![
        step.get("planMode")?,
        or_null(step.get("timeoutMs")?),
        or_null(step.get("inputs")?),
        or_null(step.get("watch")?),
        or_null(step.get("workspaceId")?),
        or_null(step.get("workspaceMode")?),
    ]))
}

/// Port of `wordsOf` (`packages/core/src/trialDesign.ts:201`).
fn words_of(route: &Js<'_>) -> Result<String, String> {
    Ok(stringify_list(vec![
        route.get("label")?,
        route.get("tone")?,
        route.get("position")?,
        or_null(route.get("requiresComment")?),
    ]))
}

/// Port of `mocksOf` (`packages/core/src/trialDesign.ts:205`).
fn mocks_of(entry: Option<&Value>) -> Result<String, String> {
    let mocks = match entry {
        Some(entry) => Js::owned(or_words_js(Js::of(entry).get("mocks")?).to_value()),
        None => Js::owned(json!([])),
    };
    let mut mocks = iterate(&mocks, "entry?.mocks ?? []")?.into_owned();
    eo_js::sort(&mut mocks, |a, b| {
        let (a, b) = (Js::of(a), Js::of(b));
        let (a, b) = (a.get("item")?, b.get("item")?);
        Ok(if lt(&a, &b) {
            -1.0
        } else if gt(&a, &b) {
            1.0
        } else {
            0.0
        })
    })?;
    Ok(stringify(&Js::owned(Value::Array(mocks))))
}

/// `value ?? []`.
fn or_words_js(v: Js<'_>) -> Js<'_> {
    if v.is_nullish() {
        Js::owned(json!([]))
    } else {
        v
    }
}

/// A route as `resultsOf` keeps it.
struct RouteResult {
    result_key: String,
    from_step_id: Js<'static>,
    target: Js<'static>,
    words: String,
}

/// `resultsOf(routes)`: keyed by `` `${fromStepId}\u0000${resultKey}` ``.
fn results_of(routes: &Js<'_>) -> Result<Vec<(String, RouteResult)>, String> {
    let mut map: Vec<(String, RouteResult)> = Vec::new();
    for route in routes.array_for("map", "routes")? {
        let route = Js::of(route);
        let key = format!(
            "{}\u{0}{}",
            route.get("fromStepId")?.to_js_string(),
            route.get("resultKey")?.to_js_string()
        );
        let value = RouteResult {
            result_key: route.get("resultKey")?.to_js_string(),
            from_step_id: Js::owned(route.get("fromStepId")?.to_value()),
            target: Js::owned(route.get("target")?.to_value()),
            words: words_of(&route)?,
        };
        match map.iter_mut().find(|(seen, _)| *seen == key) {
            Some(slot) => slot.1 = value,
            None => map.push((key, value)),
        }
    }
    Ok(map)
}

struct Shapes<'v> {
    approved: Js<'v>,
    proposed: Js<'v>,
}

impl Shapes<'_> {
    /// `name(id)`: the step's name on the proposed draft, else on the approved one, else the id.
    fn name(&self, id: &Js<'_>) -> Result<String, String> {
        for shape in [&self.proposed, &self.approved] {
            let draft = shape.get("draft")?;
            let steps = draft.get("steps")?;
            let found = steps.find("draft.steps", |step| Ok(step.get("id")?.strict_eq(id)))?;
            if let Some(step) = found {
                let step = Js::of(step);
                let name = step.get("name")?;
                if !name.is_nullish() {
                    return Ok(name.to_js_string());
                }
            }
        }
        Ok(id.to_js_string())
    }
}

/// `plan.steps.find((entry) => entry.stepId === stepId)`.
fn mode_of(plan: &Js<'_>, step_id: &Js<'_>) -> Result<Option<Value>, String> {
    let steps = plan.get("steps")?;
    let found = steps.find("plan.steps", |entry| {
        Ok(entry.get("stepId")?.strict_eq(step_id))
    })?;
    Ok(found.cloned())
}

/// `entry?.mode ?? "real"`.
fn mode(entry: Option<&Value>) -> Result<String, String> {
    Ok(match entry {
        Some(entry) => or_words(&Js::of(entry).get("mode")?, "real"),
        None => "real".into(),
    })
}

/// `entry?.reason ?? null`.
fn reason(entry: Option<&Value>) -> Result<Js<'_>, String> {
    Ok(match entry {
        Some(entry) => Js::owned(or_null(Js::of(entry).get("reason")?).to_value()),
        None => Js::owned(Value::Null),
    })
}

/// Port of `classifyDesignChange` (`packages/core/src/trialDesign.ts:117`).
pub fn classify_design_change(approved: Value, proposed: Value) -> Result<Value, String> {
    let shapes = Shapes {
        approved: Js::of(&approved),
        proposed: Js::of(&proposed),
    };
    let (a, p) = (&shapes.approved, &shapes.proposed);
    let mut design: Vec<String> = Vec::new();
    let mut within: Vec<String> = Vec::new();

    let target_a = stringify(&or_null(a.get("draft")?.get("target")?));
    let target_p = stringify(&or_null(p.get("draft")?.get("target")?));
    if target_a != target_p {
        design.push("it is for a different pipeline".into());
    }

    // The steps.
    let draft_a = a.get("draft")?;
    let draft_p = p.get("draft")?;
    let steps_a = draft_a.get("steps")?;
    let steps_p = draft_p.get("steps")?;
    let before = ByKey::new(&steps_a, "approved.draft.steps", "id")?;
    let after = ByKey::new(&steps_p, "proposed.draft.steps", "id")?;
    let list_p = iterate(&steps_p, "proposed.draft.steps")?;
    let list_a = iterate(&steps_a, "approved.draft.steps")?;
    for step in list_p.iter().map(Js::of) {
        if !before.has(&step.get("id")?) {
            design.push(format!(
                "it adds the step \"{}\"",
                step.get("name")?.to_js_string()
            ));
        }
    }
    for step in list_a.iter().map(Js::of) {
        if !after.has(&step.get("id")?) {
            design.push(format!(
                "it removes the step \"{}\"",
                step.get("name")?.to_js_string()
            ));
        }
    }
    for step in list_p.iter().map(Js::of) {
        let Some(was) = before.get(&step.get("id")?).map(Js::of) else {
            continue;
        };
        let name = step.get("name")?.to_js_string();
        let field =
            |key: &str| -> Result<(Js<'_>, Js<'_>), String> { Ok((was.get(key)?, step.get(key)?)) };
        let (was_type, now_type) = field("type")?;
        if !was_type.strict_eq(&now_type) {
            design.push(format!(
                "\"{name}\" becomes a {} step instead of a {} step",
                now_type.to_js_string(),
                was_type.to_js_string()
            ));
        } else {
            let (was_action, now_action) = field("entryAction")?;
            if !was_action.strict_eq(&now_action) {
                design.push(format!(
                    "\"{name}\" runs {} instead of {}",
                    or_words(&now_action, "nothing"),
                    or_words(&was_action, "nothing")
                ));
            }
        }
        let (was_agent, now_agent) = field("agent")?;
        if !was_agent.strict_eq(&now_agent) {
            design.push(format!(
                "\"{name}\" is done by {} instead of {}",
                or_words(&now_agent, "nobody"),
                or_words(&was_agent, "nobody")
            ));
        }
        let (was_terminal, now_terminal) = field("isTerminal")?;
        if !was_terminal.strict_eq(&now_terminal) {
            design.push(if now_terminal.truthy() {
                format!("work ends on \"{name}\" now")
            } else {
                format!("work no longer ends on \"{name}\"")
            });
        }
        let (was_summary, now_summary) = field("instructionsSummary")?;
        if differ_or_null(was_summary, now_summary) {
            within.push(format!("the instructions of \"{name}\""));
        }
        let (was_name, now_name) = field("name")?;
        if !was_name.strict_eq(&now_name) {
            within.push(format!(
                "\"{}\" is renamed \"{name}\"",
                was_name.to_js_string()
            ));
        }
        if settings_of(&was)? != settings_of(&step)? {
            within.push(format!("the settings of \"{name}\""));
        }
    }
    let (entry_a, entry_p) = (draft_a.get("entryStepId")?, draft_p.get("entryStepId")?);
    if !entry_a.strict_eq(&entry_p) {
        let now = shapes.name(&Js::owned(p.get("draft")?.get("entryStepId")?.to_value()))?;
        let was = shapes.name(&Js::owned(a.get("draft")?.get("entryStepId")?.to_value()))?;
        design.push(format!("work starts on \"{now}\" instead of \"{was}\""));
    }

    // What work must have to enter (EO-610).
    let rules = |draft: &Js<'_>| -> Result<String, String> {
        let rules = draft.get("entryRules")?;
        if rules.is_undefined() {
            Ok("whatever the pipeline already asks for".into())
        } else {
            shown_entry_rules(&rules)
        }
    };
    let rules_a = stringify(&or_null(draft_a.get("entryRules")?));
    let rules_p = stringify(&or_null(draft_p.get("entryRules")?));
    if rules_a != rules_p {
        let now = rules(&draft_p)?;
        let was = rules(&draft_a)?;
        design.push(format!(
            "what work must have to enter becomes {now} instead of {was}"
        ));
    }

    // The results each step declares, then where each one goes.
    let routes_before = results_of(&draft_a.get("routes")?)?;
    let routes_after = results_of(&draft_p.get("routes")?)?;
    let lookup = |map: &[(String, RouteResult)], key: &str| -> Option<usize> {
        map.iter().position(|(k, _)| k == key)
    };
    for (key, route) in &routes_after {
        let from = shapes.name(&route.from_step_id)?;
        match lookup(&routes_before, key).map(|i| &routes_before[i].1) {
            None => design.push(format!(
                "\"{from}\" declares the result \"{}\"",
                route.result_key
            )),
            Some(was) if !was.target.strict_eq(&route.target) => design.push(format!(
                "\"{from}\" sends \"{}\" to \"{}\" instead of \"{}\"",
                route.result_key,
                shapes.name(&route.target)?,
                shapes.name(&was.target)?
            )),
            Some(was) if was.words != route.words => within.push(format!(
                "the words of \"{}\" on \"{from}\"",
                route.result_key
            )),
            Some(_) => {}
        }
    }
    for (key, route) in &routes_before {
        if lookup(&routes_after, key).is_none() {
            design.push(format!(
                "\"{}\" no longer declares the result \"{}\"",
                shapes.name(&route.from_step_id)?,
                route.result_key
            ));
        }
    }

    // The test items, and what success means for each.
    let (plan_a, plan_p) = (a.get("plan")?, p.get("plan")?);
    let (items_a, items_p) = (plan_a.get("items")?, plan_p.get("items")?);
    let items_before = ByKey::new(&items_a, "approved.plan.items", "key")?;
    let items_after = ByKey::new(&items_p, "proposed.plan.items", "key")?;
    let list_items_p = iterate(&items_p, "proposed.plan.items")?;
    for item in list_items_p.iter().map(Js::of) {
        if !items_before.has(&item.get("key")?) {
            design.push(format!(
                "it adds the test item \"{}\"",
                item.get("title")?.to_js_string()
            ));
        }
    }
    for item in iterate(&items_a, "approved.plan.items")?.iter().map(Js::of) {
        if !items_after.has(&item.get("key")?) {
            design.push(format!(
                "it removes the test item \"{}\"",
                item.get("title")?.to_js_string()
            ));
        }
    }
    for item in list_items_p.iter().map(Js::of) {
        let Some(was) = items_before.get(&item.get("key")?).map(Js::of) else {
            continue;
        };
        let (was_expected, now_expected) = (was.get("expected")?, item.get("expected")?);
        if !was_expected
            .get("stepId")?
            .strict_eq(&now_expected.get("stepId")?)
            || differ_or_null(was_expected.get("criteria")?, now_expected.get("criteria")?)
        {
            design.push(format!(
                "it changes the expected outcome of \"{}\"",
                item.get("title")?.to_js_string()
            ));
        }
        let mut changed = !was.get("title")?.strict_eq(&item.get("title")?);
        for key in ["body", "type", "workspaceId"] {
            changed = changed || differ_or_null(was.get(key)?, item.get(key)?);
        }
        if changed {
            design.push(format!(
                "it changes the test item \"{}\"",
                was.get("title")?.to_js_string()
            ));
        }
    }

    // How each step runs: real, redirected or mocked, and what a mock reports.
    for step in list_p.iter().map(Js::of) {
        let id = step.get("id")?;
        if !before.has(&id) {
            continue;
        }
        let was = mode_of(&plan_a, &step.get("id")?)?;
        let now = mode_of(&plan_p, &step.get("id")?)?;
        let (was, now) = (was.as_ref(), now.as_ref());
        let (was_mode, now_mode) = (mode(was)?, mode(now)?);
        let name = || step.get("name").map(|n| n.to_js_string());
        if was_mode != now_mode {
            design.push(format!(
                "\"{}\" is {now_mode} instead of {was_mode}",
                name()?
            ));
        } else if mocks_of(was)? != mocks_of(now)? {
            design.push(format!("what the mocked \"{}\" reports changes", name()?));
        } else if !reason(was)?.strict_eq(&reason(now)?) {
            within.push(format!("the reason \"{}\" is {now_mode}", name()?));
        }
    }
    Ok(json!({ "design": design, "within": within }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape() -> Value {
        json!({
            "draft": {
                "steps": [
                    { "id": "fix", "name": "Fix", "type": "agent", "entryAction": "implement", "isTerminal": false, "planMode": false, "agent": "Imp" },
                    { "id": "done", "name": "Done", "type": "user", "entryAction": null, "isTerminal": true, "planMode": false, "agent": null },
                ],
                "routes": [{ "fromStepId": "fix", "resultKey": "done", "label": "Done", "tone": "success", "target": "done", "position": 0 }],
                "entryStepId": "fix",
                "target": { "newPipeline": "Hotfix" },
            },
            "plan": {
                "items": [{ "key": "k", "title": "T", "expected": { "stepId": "done" } }],
                "steps": [{ "stepId": "fix", "mode": "mocked", "mocks": [{ "item": "b" }, { "item": "a" }] }],
            },
        })
    }

    #[test]
    fn unchanged_is_empty() {
        assert_eq!(
            classify_design_change(shape(), shape()).unwrap(),
            json!({ "design": [], "within": [] })
        );
    }

    #[test]
    fn changes_are_sorted_into_design_and_within() {
        let mut p = shape();
        p["draft"]["steps"][0]["agent"] = json!("Rev");
        p["draft"]["steps"][1]["name"] = json!("Finished");
        p["draft"]["routes"][0]["label"] = json!("Fixed");
        p["draft"]["entryRules"] = json!([{ "kind": "module", "module": "lint", "moduleVersion": 3, "timeoutMs": 90000, "types": ["a:b", null] }]);
        p["plan"]["steps"][0]["mocks"] = json!([{ "item": "a" }, { "item": "b" }]);
        let out = classify_design_change(shape(), p).unwrap();
        assert_eq!(
            out,
            json!({
                "design": [
                    "\"Fix\" is done by Rev instead of Imp",
                    "what work must have to enter becomes a pass from \"lint\" v3, within 90 seconds (a:b, ) instead of whatever the pipeline already asks for",
                ],
                "within": ["\"Done\" is renamed \"Finished\"", "the words of \"done\" on \"Fix\""],
            })
        );
    }

    #[test]
    fn steps_routes_and_items() {
        let mut p = shape();
        p["draft"]["steps"] = json!([p["draft"]["steps"][0].clone(), { "id": "qa", "name": "QA", "type": "user", "isTerminal": true, "planMode": false }]);
        p["draft"]["routes"][0]["target"] = json!("qa");
        p["plan"]["items"][0]["expected"]["criteria"] = json!("x");
        p["plan"]["steps"] = json!([]);
        p["draft"]["entryRules"] = json!([]);
        let out = classify_design_change(shape(), p).unwrap();
        assert_eq!(
            out["design"],
            json!([
                "it adds the step \"QA\"",
                "it removes the step \"Done\"",
                "what work must have to enter becomes none instead of whatever the pipeline already asks for",
                "\"Fix\" sends \"done\" to \"QA\" instead of \"Done\"",
                "it changes the expected outcome of \"T\"",
                "\"Fix\" is real instead of mocked",
            ])
        );
        assert!(classify_design_change(json!({}), shape()).is_err());
        assert!(classify_design_change(shape(), Value::Null).is_err());
    }
}
