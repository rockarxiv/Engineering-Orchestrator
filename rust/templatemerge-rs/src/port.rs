//! The Rust port of `packages/engine/src/templateMerge.ts`: comparing a pipeline three ways.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. Steps are keyed by id with a JS
//! `Map` (SameValueZero, objects by identity), routes by `JSON.stringify([from, key])`.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, number_to_string};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// The step settings compared field by field.
const COMPARED_STEP_FIELDS: [&str; 7] = [
    "type",
    "entryAction",
    "ownerRole",
    "watch",
    "inputs",
    "timeoutMs",
    "results",
];

/// The route fields that make up a route's value.
const COMPARED_ROUTE_FIELDS: [&str; 4] = ["target", "label", "tone", "traversalLimit"];

/// `v[key]`, borrowing from `v` where the property is one of its own.
fn prop<'v>(v: &'v Value, key: &str) -> Result<Js<'v>, String> {
    let js = Js::of(v);
    let found = js.get(key)?;
    if found.is_undefined() {
        return Ok(Js::UNDEFINED);
    }
    let own = match v {
        Value::Object(o) => o.get(key),
        Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    };
    Ok(own.map_or_else(|| Js::owned(found.to_value()), Js::of))
}

/// The elements of `graph[field]`, as `graph[field].map(...)` reads them.
fn list<'v>(graph: &'v Value, field: &str) -> Result<&'v [Value], String> {
    Js::of(graph).get(field)?;
    let elements = match graph {
        Value::Object(o) => o.get(field),
        _ => None,
    };
    match elements {
        Some(Value::Array(a)) => Ok(a),
        other => Js::opt(other).array_for("map", field).map(|_| &[][..]),
    }
}

/// A JS `Map`/`Set` key: SameValueZero, objects and arrays by identity.
#[derive(PartialEq, Eq, Hash, Clone)]
enum Key {
    Undefined,
    Null,
    Bool(bool),
    Num(u64),
    Str(Vec<u16>),
    Ref(usize),
}

fn key_of(v: &Js<'_>) -> Key {
    match v.kind() {
        Kind::Undefined => Key::Undefined,
        Kind::Null => Key::Null,
        Kind::Bool(b) => Key::Bool(b),
        Kind::Number(n) if n.is_nan() => Key::Num(f64::NAN.to_bits()),
        Kind::Number(n) => Key::Num((n + 0.0).to_bits()),
        Kind::String(u) => Key::Str(u),
        Kind::Array(_) | Kind::Object(_) => {
            Key::Ref(v.json().map_or(0, |r| std::ptr::from_ref(r).addr()))
        }
    }
}

/// `a === b`, objects and arrays by identity.
fn identical(a: &Js<'_>, b: &Js<'_>) -> bool {
    match (a.kind(), b.kind()) {
        (Kind::Array(_) | Kind::Object(_), Kind::Array(_) | Kind::Object(_)) => {
            key_of(a) == key_of(b)
        }
        _ => a.strict_eq(b),
    }
}

/// `new Map(steps.map((step) => [step.id, step]))`.
fn by_step_id(steps: &[Value]) -> Result<HashMap<Key, &Value>, String> {
    let mut map = HashMap::new();
    for step in steps {
        map.insert(key_of(&prop(step, "id")?), step);
    }
    Ok(map)
}

/// `new Map(routes.map(...))` by route key: its keys in insertion order, and the map.
type Routes<'v> = (Vec<String>, HashMap<String, &'v Value>);

fn by_route_key(routes: &[Value]) -> Result<Routes<'_>, String> {
    let (mut order, mut map) = (Vec::new(), HashMap::new());
    for route in routes {
        let key = route_key_of(&prop(route, "fromStepId")?, &prop(route, "resultKey")?);
        if map.insert(key.clone(), route).is_none() {
            order.push(key);
        }
    }
    Ok((order, map))
}

fn route_key_of(from_step_id: &Js<'_>, result_key: &Js<'_>) -> String {
    let mut out = String::from("[");
    write_json(from_step_id, false, &mut out);
    out.push(',');
    write_json(result_key, false, &mut out);
    out.push(']');
    out
}

/// `JSON.stringify`, or with `sorted` the JSON of `normalise(value)`: undefined as null,
/// undefined properties dropped, keys in order.
fn write_json(v: &Js<'_>, sorted: bool, out: &mut String) {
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
                write_json(&Js::of(item), sorted, out);
            }
            out.push(']');
        }
        Kind::Object(o) => {
            let mut entries: Vec<(&String, Js<'_>)> = o
                .iter()
                .map(|(k, inner)| (k, Js::of(inner)))
                .filter(|(_, inner)| !inner.is_undefined())
                .collect();
            if sorted {
                entries.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
            }
            out.push('{');
            for (i, (k, inner)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(&k.encode_utf16().collect::<Vec<_>>(), out);
                out.push(':');
                write_json(inner, sorted, out);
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

fn canonical(value: &Js<'_>) -> String {
    let mut out = String::new();
    write_json(value, true, &mut out);
    out
}

fn same(a: &Js<'_>, b: &Js<'_>) -> bool {
    canonical(a) == canonical(b)
}

fn classify(base: &Js<'_>, current: &Js<'_>, template: &Js<'_>) -> &'static str {
    let person_changed = !same(base, current);
    let template_changed = !same(base, template);
    if !person_changed && !template_changed {
        return "unchanged";
    }
    if !person_changed {
        return "template";
    }
    if !template_changed {
        return "person";
    }
    if same(current, template) {
        "same"
    } else {
        "conflict"
    }
}

/// `value ?? null`.
fn or_null(v: &Js<'_>) -> Value {
    if v.is_nullish() {
        Value::Null
    } else {
        v.to_value()
    }
}

fn step_value(step: Option<&Value>) -> Result<Value, String> {
    let Some(step) = step else {
        return Ok(Value::Null);
    };
    let mut out = Map::new();
    for field in COMPARED_STEP_FIELDS {
        out.insert(field.into(), or_null(&prop(step, field)?));
    }
    Ok(Value::Object(out))
}

fn route_value(route: Option<&&Value>) -> Result<Value, String> {
    let Some(route) = route else {
        return Ok(Value::Null);
    };
    let mut out = Map::new();
    for field in COMPARED_ROUTE_FIELDS {
        let v = prop(route, field)?;
        if field == "traversalLimit" && v.is_nullish() {
            continue;
        }
        out.insert(field.into(), or_null(&v));
    }
    Ok(Value::Object(out))
}

/// Every value of the lists, once each, in the order they are first met.
fn union_in_order<T, K: Eq + std::hash::Hash>(
    lists: impl IntoIterator<Item = Vec<T>>,
    key: impl Fn(&T) -> K,
) -> Vec<T> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for value in lists.into_iter().flatten() {
        if seen.insert(key(&value)) {
            out.push(value);
        }
    }
    out
}

fn change(key: Value, outcome: &str, values: [Value; 3]) -> Value {
    let [base, current, template] = values;
    json!({ "key": key, "outcome": outcome, "base": base, "current": current, "template": template })
}

fn ids(steps: &[Value]) -> Result<Vec<Js<'_>>, String> {
    steps.iter().map(|s| prop(s, "id")).collect()
}

/// The comparison, and the step id each change is keyed by (as the `Map` the merge reads
/// it into sees it: the same object, not a copy).
type Comparison = (Value, Vec<Key>);

fn compare(base: &Value, current: &Value, template: &Value) -> Result<Comparison, String> {
    let mut changes: Vec<Value> = Vec::new();
    let mut step_keys: Vec<Key> = Vec::new();
    let graphs = [base, current, template];
    let mut step_maps = Vec::new();
    for graph in graphs {
        step_maps.push(by_step_id(list(graph, "steps")?)?);
    }
    let lists = [current, template, base]
        .into_iter()
        .map(|g| ids(list(g, "steps")?))
        .collect::<Result<Vec<_>, String>>()?;
    for step_id in union_in_order(lists, key_of) {
        let k = key_of(&step_id);
        let [in_base, in_current, in_template] = [0, 1, 2].map(|i| step_maps[i].get(&k).copied());
        if let (Some(b), Some(c), Some(t)) = (in_base, in_current, in_template) {
            for field in COMPARED_STEP_FIELDS {
                let values = [prop(b, field)?, prop(c, field)?, prop(t, field)?];
                let outcome = classify(&values[0], &values[1], &values[2]);
                if outcome != "unchanged" {
                    let key =
                        json!({ "kind": "setting", "stepId": step_id.to_value(), "field": field });
                    changes.push(change(key, outcome, values.map(|v| v.to_value())));
                    step_keys.push(k.clone());
                }
            }
            continue;
        }
        let values = [
            step_value(in_base)?,
            step_value(in_current)?,
            step_value(in_template)?,
        ];
        let outcome = classify(
            &Js::of(&values[0]),
            &Js::of(&values[1]),
            &Js::of(&values[2]),
        );
        if outcome != "unchanged" {
            let key = json!({ "kind": "step", "stepId": step_id.to_value() });
            changes.push(change(key, outcome, values));
            step_keys.push(k);
        }
    }

    let mut route_maps = Vec::new();
    for graph in graphs {
        route_maps.push(by_route_key(list(graph, "routes")?)?);
    }
    let [base_routes, current_routes, template_routes] = [0, 1, 2].map(|i| &route_maps[i]);
    let keys = [current_routes, template_routes, base_routes].map(|(order, _)| order.clone());
    for route_key in union_in_order(keys, String::clone) {
        let [b, c, t] = [base_routes, current_routes, template_routes].map(|r| r.1.get(&route_key));
        let Some(sample) = c.or(t).or(b) else {
            continue;
        };
        let values = [route_value(b)?, route_value(c)?, route_value(t)?];
        let outcome = classify(
            &Js::of(&values[0]),
            &Js::of(&values[1]),
            &Js::of(&values[2]),
        );
        if outcome != "unchanged" {
            let key = json!({
                "kind": "route",
                "fromStepId": prop(sample, "fromStepId")?.to_value(),
                "resultKey": prop(sample, "resultKey")?.to_value(),
            });
            changes.push(change(key, outcome, values));
            step_keys.push(Key::Undefined);
        }
    }

    let conflicts: Vec<Value> = changes
        .iter()
        .filter(|c| c["outcome"] == "conflict")
        .cloned()
        .collect();
    Ok((
        json!({ "changes": changes, "conflicts": conflicts }),
        step_keys,
    ))
}

/// Port of `classifyKey` (`packages/engine/src/templateMerge.ts:126`).
pub fn classify_key(base: Value, current: Value, template: Value) -> Result<Value, String> {
    Ok(classify(&Js::of(&base), &Js::of(&current), &Js::of(&template)).into())
}

/// Port of `compareThreeWay` (`packages/engine/src/templateMerge.ts:136`).
pub fn compare_three_way(base: Value, current: Value, template: Value) -> Result<Value, String> {
    Ok(compare(&base, &current, &template)?.0)
}

/// `{ ...value }`: own enumerable properties, a string's code units, nothing of a primitive.
fn spread(value: &Js<'_>) -> Map<String, Value> {
    match value.kind() {
        Kind::Object(o) => o.clone(),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Kind::String(u) => u
            .iter()
            .enumerate()
            .map(|(i, unit)| {
                let s = String::from_utf16(&[*unit])
                    .map_or_else(|_| json!({ "$utf16": [unit] }), Value::String);
                (i.to_string(), s)
            })
            .collect(),
        _ => Map::new(),
    }
}

/// A step placed in the merged graph: the original, or the person's with settings laid over.
enum Placed<'v> {
    Kept(&'v Value),
    Updated(&'v Value, Map<String, Value>),
}

impl Placed<'_> {
    fn original(&self) -> &Value {
        match self {
            Placed::Kept(v) | Placed::Updated(v, _) => v,
        }
    }
}

/// Port of `mergeThreeWay` (`packages/engine/src/templateMerge.ts:203`).
pub fn merge_three_way(base: Value, current: Value, template: Value) -> Result<Value, String> {
    let (comparison, step_keys) = compare(&base, &current, &template)?;
    if comparison["conflicts"]
        .as_array()
        .is_some_and(|c| !c.is_empty())
    {
        return Ok(json!({ "ok": false, "comparison": comparison }));
    }

    let template_steps = by_step_id(list(&template, "steps")?)?;
    let (_, template_routes) = by_route_key(list(&template, "routes")?)?;
    let empty = Vec::new();
    let changes = comparison["changes"].as_array().unwrap_or(&empty);
    let taken = changes
        .iter()
        .zip(step_keys)
        .filter(|(c, _)| c["outcome"] == "template");

    let mut removed_steps = HashSet::new();
    let mut added_steps = HashSet::new();
    let mut fields_by_step: HashMap<Key, Vec<String>> = HashMap::new();
    let mut removed_routes = HashSet::new();
    let mut added_routes = HashSet::new();
    let mut changed_routes = HashSet::new();
    for (change, step_key) in taken {
        let key = &change["key"];
        let kind = Js::of(&key["kind"]);
        if kind.is_str("step") {
            if change["template"].is_null() {
                removed_steps.insert(step_key);
            } else {
                added_steps.insert(step_key);
            }
        } else if kind.is_str("setting") {
            let field = key["field"].as_str().unwrap_or_default().to_owned();
            fields_by_step.entry(step_key).or_default().push(field);
        } else {
            let route_key = route_key_of(&prop(key, "fromStepId")?, &prop(key, "resultKey")?);
            if change["template"].is_null() {
                removed_routes.insert(route_key);
            } else if change["current"].is_null() {
                added_routes.insert(route_key);
            } else {
                changed_routes.insert(route_key);
            }
        }
    }

    // The person's steps, in their order, with the template's settings
    // laid over the fields only it changed.
    let mut steps: Vec<Placed<'_>> = Vec::new();
    for step in list(&current, "steps")? {
        let id = key_of(&prop(step, "id")?);
        if removed_steps.contains(&id) {
            continue;
        }
        let (Some(fields), Some(from_template)) =
            (fields_by_step.get(&id), template_steps.get(&id))
        else {
            steps.push(Placed::Kept(step));
            continue;
        };
        let mut updated = spread(&Js::of(step));
        for field in fields {
            updated.insert(field.clone(), prop(from_template, field)?.to_value());
        }
        // A pinned module version belongs to the module it pins (EO-770).
        if fields.iter().any(|f| f == "entryAction") && has_property(step, "moduleVersion")? {
            let pinned = or_null(&prop(from_template, "moduleVersion")?);
            updated.insert("moduleVersion".into(), pinned);
        }
        steps.push(Placed::Updated(step, updated));
    }

    // Then each step the template added, after the one it follows there.
    let template_list = list(&template, "steps")?;
    for (index, step) in template_list.iter().enumerate() {
        if !added_steps.contains(&key_of(&prop(step, "id")?)) {
            continue;
        }
        let mut at = 0;
        for previous in template_list[..index].iter().rev() {
            let previous_id = prop(previous, "id")?;
            let mut found = None;
            for (i, placed) in steps.iter().enumerate() {
                if identical(&prop(placed.original(), "id")?, &previous_id) {
                    found = Some(i);
                    break;
                }
            }
            if let Some(found) = found {
                at = found + 1;
                break;
            }
        }
        steps.insert(at, Placed::Kept(step));
    }

    let mut routes: Vec<Value> = Vec::new();
    for route in list(&current, "routes")? {
        let route_key = route_key_of(&prop(route, "fromStepId")?, &prop(route, "resultKey")?);
        if removed_routes.contains(&route_key) {
            continue;
        }
        match template_routes.get(&route_key) {
            Some(from_template) if changed_routes.contains(&route_key) => {
                let mut updated = spread(&Js::of(route));
                // A limit the template's route has none of is cleared, not left out (EO-921).
                for field in COMPARED_ROUTE_FIELDS {
                    let theirs = prop(from_template, field)?;
                    if field != "traversalLimit" {
                        updated.insert(field.into(), theirs.to_value());
                    } else if !theirs.is_nullish() || !Js::opt(updated.get(field)).is_nullish() {
                        updated.insert(field.into(), or_null(&theirs));
                    }
                }
                routes.push(Value::Object(updated));
            }
            _ => routes.push(route.clone()),
        }
    }
    for route in list(&template, "routes")? {
        let route_key = route_key_of(&prop(route, "fromStepId")?, &prop(route, "resultKey")?);
        if added_routes.contains(&route_key) {
            routes.push(route.clone());
        }
    }

    let steps: Vec<Value> = steps
        .into_iter()
        .map(|placed| match placed {
            Placed::Kept(v) => v.clone(),
            Placed::Updated(_, map) => Value::Object(map),
        })
        .collect();
    Ok(
        json!({ "ok": true, "comparison": comparison, "merged": { "steps": steps, "routes": routes } }),
    )
}

/// `key in value`: throws on a primitive, as the `in` operator does.
fn has_property(value: &Value, key: &str) -> Result<bool, String> {
    let js = Js::of(value);
    match js.kind() {
        Kind::Object(o) => Ok(o.contains_key(key)),
        Kind::Array(_) => Ok(false),
        _ => Err(format!(
            "TypeError: Cannot use 'in' operator to search for '{key}' in {}",
            js.to_js_string()
        )),
    }
}

/// Port of `describeUpdateKey` (`packages/engine/src/templateMerge.ts:297`).
pub fn describe_update_key(key: Value) -> Result<String, String> {
    let key = Js::of(&key);
    let kind = key.get("kind")?;
    let text = |field: &str| key.get(field).map(|v| v.to_js_string());
    if kind.is_str("step") {
        return Ok(format!("step {}", text("stepId")?));
    }
    if kind.is_str("setting") {
        return Ok(format!("{}: {}", text("stepId")?, text("field")?));
    }
    Ok(format!(
        "{} \u{2192} {}",
        text("fromStepId")?,
        text("resultKey")?
    ))
}

/// Port of `sameValue` (`packages/engine/src/templateMerge.ts:309`).
pub fn same_value(a: Value, b: Value) -> Result<bool, String> {
    Ok(same(&Js::of(&a), &Js::of(&b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, owner: &str) -> Value {
        json!({ "id": id, "type": "agent", "entryAction": "work", "ownerRole": owner,
                "watch": null, "inputs": {}, "timeoutMs": null, "results": [] })
    }

    #[test]
    fn same_value_ignores_key_order_and_undefined() {
        assert!(same_value(json!({"a": 1, "b": 2}), json!({"b": 2, "a": 1})).unwrap());
        assert!(same_value(json!({"a": 1, "b": {"$undefined": true}}), json!({"a": 1})).unwrap());
        assert!(same_value(json!({"$num": "NaN"}), Value::Null).unwrap());
        assert!(!same_value(json!([1, 2]), json!([2, 1])).unwrap());
    }

    #[test]
    fn classify_follows_the_table() {
        let c = |a, b, t| classify_key(json!(a), json!(b), json!(t)).unwrap();
        assert_eq!(c("a", "a", "a"), json!("unchanged"));
        assert_eq!(c("a", "a", "b"), json!("template"));
        assert_eq!(c("a", "b", "a"), json!("person"));
        assert_eq!(c("a", "b", "b"), json!("same"));
        assert_eq!(c("a", "b", "c"), json!("conflict"));
    }

    #[test]
    fn merge_takes_the_templates_change_and_added_step() {
        let base = json!({ "steps": [step("a", "x")], "routes": [] });
        let current = json!({ "steps": [step("a", "x")], "routes": [] });
        let template = json!({ "steps": [step("a", "y"), step("b", "z")], "routes": [] });
        let out = merge_three_way(base, current, template).unwrap();
        assert_eq!(out["ok"], json!(true));
        assert_eq!(out["merged"]["steps"][0]["ownerRole"], json!("y"));
        assert_eq!(out["merged"]["steps"][1]["id"], json!("b"));
    }

    #[test]
    fn describes_keys_and_throws_on_null() {
        let k = json!({ "kind": "route", "fromStepId": "merge_request", "resultKey": "opened" });
        assert_eq!(
            describe_update_key(k).unwrap(),
            "merge_request \u{2192} opened"
        );
        assert!(describe_update_key(Value::Null).is_err());
        assert!(compare_three_way(Value::Null, json!({}), json!({})).is_err());
    }

    #[test]
    fn route_keys_stringify_as_js() {
        let key = route_key_of(&Js::of(&json!(1e21)), &Js::UNDEFINED);
        assert_eq!(key, "[1e+21,null]");
        assert_eq!(
            route_key_of(&Js::of(&json!("a\"\u{1}")), &Js::of(&json!(null))),
            "[\"a\\\"\\u0001\",null]"
        );
    }
}
