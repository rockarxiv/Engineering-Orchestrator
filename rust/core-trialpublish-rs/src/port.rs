//! The Rust port of `packages/core/src/trialPublish.ts`: what changed between the graph a
//! trial's design was approved with and the graph the publish card would publish.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. `Map` keys compare as JS
//! compares them (SameValueZero, objects by identity), a `Map` iterates in insertion order,
//! and `JSON.stringify` is written out by hand.

#![forbid(unsafe_code)]

use crate::js::utf16_string;
use eo_js::{Js, Kind, number_to_string};
use serde_json::Value;
use std::collections::HashMap;

/// Every setting of a step the publish card compares, with how a change to it is said.
// recorded-literal: the constant STEP_SETTINGS from @eo/core
const STEP_SETTINGS: [(&str, &str); 7] = [
    ("planMode", "plan mode"),
    ("workspaceMode", "workspace mode"),
    ("workspaceId", "workspace"),
    ("inputs", "inputs"),
    ("timeoutMs", "time limit"),
    ("watch", "watch"),
    ("results", "results"),
];

/// A `Map` key under SameValueZero: NaN is itself, `-0` is `0`, objects by identity.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Undefined,
    Null,
    Bool(bool),
    Num(u64),
    Str(Vec<u16>),
    Ref(usize),
}

fn key(value: &Js<'_>) -> Key {
    match value.kind() {
        Kind::Undefined => Key::Undefined,
        Kind::Null => Key::Null,
        Kind::Bool(b) => Key::Bool(b),
        Kind::Number(n) => Key::Num(if n.is_nan() { f64::NAN } else { n + 0.0 }.to_bits()),
        Kind::String(units) => Key::Str(units),
        Kind::Array(_) | Kind::Object(_) => {
            Key::Ref(value.json().map_or(0, |v| std::ptr::from_ref(v).addr()))
        }
    }
}

/// `${value}` in a template literal.
fn tpl(value: &Js<'_>) -> String {
    value.to_js_string()
}

/// `value ?? fallback`, as a template prints it.
fn or(value: &Js<'_>, fallback: &str) -> String {
    if value.is_nullish() {
        fallback.to_owned()
    } else {
        tpl(value)
    }
}

/// `(a ?? null) !== (b ?? null)`.
fn differ_nullish(a: &Js<'_>, b: &Js<'_>) -> bool {
    !(a.is_nullish() && b.is_nullish() || a.strict_eq(b))
}

/// A key JS orders before the others: an array index, ascending.
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// `JSON.stringify`: undefined properties dropped, undefined and non-finite numbers as null,
/// object keys in JS property order, a `Set` or `Map` as `{}`.
fn write_json(v: &Js<'_>, out: &mut Vec<u16>) {
    let push = |out: &mut Vec<u16>, s: &str| out.extend(s.encode_utf16());
    match v.kind() {
        Kind::Undefined | Kind::Null => push(out, "null"),
        Kind::Bool(b) => push(out, if b { "true" } else { "false" }),
        Kind::Number(n) if n.is_finite() => push(out, &number_to_string(n)),
        Kind::Number(_) => push(out, "null"),
        Kind::String(u) => write_string(&u, out),
        Kind::Array(a) => {
            push(out, "[");
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    push(out, ",");
                }
                write_json(&Js::of(item), out);
            }
            push(out, "]");
        }
        Kind::Object(o) if o.len() == 1 && (o.contains_key("$set") || o.contains_key("$map")) => {
            push(out, "{}");
        }
        Kind::Object(o) => {
            let mut entries: Vec<(&String, Js<'_>)> = o
                .iter()
                .map(|(k, x)| (k, Js::of(x)))
                .filter(|(_, x)| !x.is_undefined())
                .collect();
            entries.sort_by_key(|(k, _)| array_index(k).map_or(u64::MAX, u64::from));
            push(out, "{");
            for (i, (k, inner)) in entries.into_iter().enumerate() {
                if i > 0 {
                    push(out, ",");
                }
                write_string(&k.encode_utf16().collect::<Vec<_>>(), out);
                push(out, ":");
                write_json(&inner, out);
            }
            push(out, "}");
        }
    }
}

/// A JSON string as `JSON.stringify` writes it, lone surrogates escaped.
fn write_string(units: &[u16], out: &mut Vec<u16>) {
    out.push(u16::from(b'"'));
    for c in char::decode_utf16(units.iter().copied()) {
        let escaped = match c {
            Ok('"') => "\\\"".to_owned(),
            Ok('\\') => "\\\\".to_owned(),
            Ok('\u{8}') => "\\b".to_owned(),
            Ok('\u{c}') => "\\f".to_owned(),
            Ok('\n') => "\\n".to_owned(),
            Ok('\r') => "\\r".to_owned(),
            Ok('\t') => "\\t".to_owned(),
            Ok(c) if u32::from(c) < 0x20 => format!("\\u{:04x}", u32::from(c)),
            Ok(c) => c.to_string(),
            Err(e) => format!("\\u{:04x}", e.unpaired_surrogate()),
        };
        out.extend(escaped.encode_utf16());
    }
    out.push(u16::from(b'"'));
}

/// `JSON.stringify(value ?? null)`.
fn stringify(value: &Js<'_>) -> Vec<u16> {
    let mut out = Vec::new();
    write_json(value, &mut out);
    out
}

/// Port of `shown` (`packages/core/src/trialPublish.ts:155`), in UTF-16 code units.
fn shown(value: &Js<'_>) -> Vec<u16> {
    if value.is_nullish() {
        return "none".encode_utf16().collect();
    }
    let mut text = match value.kind() {
        Kind::String(u) => u,
        _ => stringify(value),
    };
    if text.len() > 80 {
        text.truncate(80);
        text.push(0x2026);
    }
    text
}

/// `new Map(list.map((x) => [x.id, x]))`: a later duplicate replaces the earlier.
fn by_id<'v>(list: &'v Js<'_>, name: &str) -> Result<HashMap<Key, &'v Value>, String> {
    let mut map = HashMap::new();
    for step in list.array_for("map", name)? {
        map.insert(key(&Js::of(step).get("id")?), step);
    }
    Ok(map)
}

/// `agentNames.get(id)`, for the `Map` the caller passes.
fn map_get<'v>(map: &Js<'v>, id: &Js<'_>) -> Result<Option<&'v Value>, String> {
    let pairs = map
        .input_json()
        .and_then(Value::as_object)
        .filter(|o| o.len() == 1)
        .and_then(|o| o.get("$map"))
        .and_then(Value::as_array);
    let Some(pairs) = pairs else {
        map.get("get")?;
        return Err("TypeError: agentNames.get is not a function".into());
    };
    let wanted = key(id);
    Ok(pairs.iter().rev().find_map(|pair| {
        let pair = pair.as_array()?;
        (key(&Js::opt(pair.first())) == wanted).then(|| pair.get(1))?
    }))
}

/// Port of `resolvedGraphChanges` (`packages/core/src/trialPublish.ts:177`).
pub fn resolved_graph_changes(
    before: Value,
    after: Value,
    agent_names: Option<Value>,
) -> Result<Vec<Value>, String> {
    let (before, after) = (Js::of(&before), Js::of(&after));
    let empty = serde_json::json!({ "$map": [] });
    let names = Js::opt(agent_names.as_ref());
    let names = if names.is_undefined() {
        Js::of(&empty)
    } else {
        names
    };
    let mut changes: Vec<Value> = Vec::new();
    macro_rules! push {
        ($($t:tt)*) => { changes.push(Value::String(format!($($t)*))) };
    }

    let agent = |id: &Js<'_>| -> Result<String, String> {
        if id.is_null() {
            return Ok("nobody".into());
        }
        Ok(
            match map_get(&names, id)?.map(Js::of).filter(|v| !v.is_nullish()) {
                Some(found) => tpl(&found),
                None => tpl(id),
            },
        )
    };
    let before_steps = before.get("steps")?;
    let after_steps = after.get("steps")?;
    let was = by_id(&before_steps, "before.steps")?;
    let now = by_id(&after_steps, "after.steps")?;
    let name = |id: &Js<'_>| -> Result<String, String> {
        if id.is_null() {
            return Ok("nowhere".into());
        }
        let k = key(id);
        let named = |map: &HashMap<Key, &Value>| -> Result<Option<String>, String> {
            let Some(step) = map.get(&k) else {
                return Ok(None);
            };
            let step = Js::of(step);
            let name = step.get("name")?;
            Ok((!name.is_nullish()).then(|| tpl(&name)))
        };
        Ok(match named(&now)? {
            Some(found) => found,
            None => named(&was)?.unwrap_or_else(|| tpl(id)),
        })
    };

    for step in after_steps
        .array_for("map", "after.steps")?
        .iter()
        .map(Js::of)
    {
        if !was.contains_key(&key(&step.get("id")?)) {
            push!("it adds the step \"{}\"", tpl(&step.get("name")?));
        }
    }
    for step in before_steps
        .array_for("map", "before.steps")?
        .iter()
        .map(Js::of)
    {
        if !now.contains_key(&key(&step.get("id")?)) {
            push!("it removes the step \"{}\"", tpl(&step.get("name")?));
        }
    }
    for step in after_steps
        .array_for("map", "after.steps")?
        .iter()
        .map(Js::of)
    {
        let Some(old) = was.get(&key(&step.get("id")?)).map(|v| Js::of(v)) else {
            continue;
        };
        let read =
            |k: &str| -> Result<(Js<'_>, Js<'_>), String> { Ok((old.get(k)?, step.get(k)?)) };
        let label = tpl(&step.get("name")?);
        let (a, b) = read("name")?;
        if !a.strict_eq(&b) {
            push!("\"{}\" is renamed \"{label}\"", tpl(&a));
        }
        let (a, b) = read("type")?;
        if !a.strict_eq(&b) {
            let (b, a) = (tpl(&b), tpl(&a));
            push!("\"{label}\" becomes a {b} step instead of a {a} step");
        }
        let (a, b) = read("agentId")?;
        if !a.strict_eq(&b) {
            let (b, a) = (agent(&b)?, agent(&a)?);
            push!("\"{label}\" is done by {b} instead of {a}");
        }
        let (a, b) = read("entryAction")?;
        if !a.strict_eq(&b) {
            let (b, a) = (or(&b, "nothing"), or(&a, "nothing"));
            push!("\"{label}\" runs {b} instead of {a}");
        }
        let (a, b) = read("instructionsSummary")?;
        if differ_nullish(&a, &b) {
            push!("the instructions of \"{label}\"");
        }
        let (a, b) = read("isTerminal")?;
        if !a.strict_eq(&b) {
            if b.truthy() {
                push!("work ends on \"{label}\" now");
            } else {
                push!("work no longer ends on \"{label}\"");
            }
        }
        let (a, b) = read("position")?;
        if !a.strict_eq(&b) {
            let (a, b) = (tpl(&a), tpl(&b));
            push!("\"{label}\" moves from position {a} to {b}");
        }
        for (k, setting) in STEP_SETTINGS {
            let (a, b) = read(k)?;
            // `JSON.stringify(x ?? null)`: the writer prints undefined as null already.
            if stringify(&a) != stringify(&b) {
                let mut text: Vec<u16> = format!("the {setting} of \"{label}\": ")
                    .encode_utf16()
                    .collect();
                text.extend(shown(&a));
                text.extend(" → ".encode_utf16());
                text.extend(shown(&b));
                changes.push(utf16_string(&text));
            }
        }
    }
    let (entry_before, entry_after) = (before.get("entryStepId")?, after.get("entryStepId")?);
    if differ_nullish(&entry_before, &entry_after) {
        let (a, b) = (name(&entry_after)?, name(&entry_before)?);
        push!("work starts on \"{a}\" instead of \"{b}\"");
    }

    let routes = |graph: &Js<'_>, label: &str| -> Result<Vec<(String, Value)>, String> {
        let list = graph.get("routes")?;
        let mut out: Vec<(String, Value)> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        for route in list.array_for("map", label)? {
            let r = Js::of(route);
            let k = format!(
                "{}\u{0}{}",
                tpl(&r.get("fromStepId")?),
                tpl(&r.get("resultKey")?)
            );
            match at.get(&k) {
                Some(&i) => out[i].1 = route.clone(),
                None => {
                    at.insert(k.clone(), out.len());
                    out.push((k, route.clone()));
                }
            }
        }
        Ok(out)
    };
    let routes_before = routes(&before, "before.routes")?;
    let routes_after = routes(&after, "after.routes")?;
    let find = |list: &[(String, Value)], k: &str| {
        list.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone())
    };
    for (k, route) in &routes_after {
        let route = Js::of(route);
        let from = name(&route.get("fromStepId")?)?;
        let result = tpl(&route.get("resultKey")?);
        let Some(old) = find(&routes_before, k) else {
            push!("\"{from}\" declares the result \"{result}\"");
            continue;
        };
        let old = Js::of(&old);
        if !old.get("target")?.strict_eq(&route.get("target")?) {
            let (to, was_to) = (name(&route.get("target")?)?, name(&old.get("target")?)?);
            push!("\"{from}\" sends \"{result}\" to \"{to}\" instead of \"{was_to}\"");
        }
        if !old.get("label")?.strict_eq(&route.get("label")?)
            || !old.get("tone")?.strict_eq(&route.get("tone")?)
        {
            push!("the words of \"{result}\" on \"{from}\"");
        }
        if !old.get("position")?.strict_eq(&route.get("position")?) {
            push!("the order of \"{result}\" on \"{from}\"");
        }
    }
    for (k, route) in &routes_before {
        if find(&routes_after, k).is_none() {
            let route = Js::of(route);
            let from = name(&route.get("fromStepId")?)?;
            let result = tpl(&route.get("resultKey")?);
            push!("\"{from}\" no longer declares the result \"{result}\"");
        }
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(id: &str, name: &str, position: i64) -> Value {
        json!({ "id": id, "name": name, "type": "agent", "agentId": "a1", "entryAction": null,
            "instructionsSummary": null, "isTerminal": false, "position": position,
            "planMode": false, "workspaceMode": "isolated", "workspaceId": null, "inputs": {},
            "timeoutMs": null, "watch": null, "results": [] })
    }

    #[test]
    fn steps_added_renamed_and_rebound() {
        let before = json!({ "steps": [step("s1", "Fix", 0)], "routes": [], "entryStepId": "s1" });
        let mut renamed = step("s1", "Repair", 0);
        renamed["agentId"] = json!("a2");
        let after =
            json!({ "steps": [renamed, step("s2", "Done", 1)], "routes": [], "entryStepId": "s1" });
        let names = json!({ "$map": [["a2", "Reviewer"]] });
        let changes = resolved_graph_changes(before, after, Some(names)).unwrap();
        assert_eq!(
            changes,
            vec![
                json!("it adds the step \"Done\""),
                json!("\"Fix\" is renamed \"Repair\""),
                json!("\"Repair\" is done by Reviewer instead of a1"),
            ]
        );
    }

    #[test]
    fn settings_and_routes_read_as_sentences() {
        let before = json!({ "steps": [step("s1", "Fix", 0)],
            "routes": [{ "fromStepId": "s1", "resultKey": "ok", "target": "s1", "label": "OK", "tone": null, "position": 0 }],
            "entryStepId": null });
        let mut changed = step("s1", "Fix", 0);
        changed["timeoutMs"] = json!(60000);
        let after = json!({ "steps": [changed], "routes": [], "entryStepId": "s1" });
        let changes = resolved_graph_changes(before, after, None).unwrap();
        assert_eq!(
            changes,
            vec![
                json!("the time limit of \"Fix\": none → 60000"),
                json!("work starts on \"Fix\" instead of \"nowhere\""),
                json!("\"Fix\" no longer declares the result \"ok\""),
            ]
        );
    }

    #[test]
    fn long_values_are_cut_at_eighty_units() {
        let long = Js::owned(json!("x".repeat(100)));
        assert_eq!(shown(&long).len(), 81);
        assert_eq!(
            String::from_utf16_lossy(&stringify(&Js::owned(json!({ "b": 1, "1": 2 })))),
            "{\"1\":2,\"b\":1}"
        );
    }
}
