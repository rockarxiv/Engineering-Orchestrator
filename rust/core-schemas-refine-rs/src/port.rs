//! The Rust port of `packages/core/src/schemas/refine.ts`: the children of a decomposition,
//! and the spec each one stores.
//!
//! The schemas stay in TypeScript; these are the functions the file exports, bar
//! `refineOutputSchemaFor`, which returns ajv's validator and stays in JS. `refineChildren`
//! reads each entry through `ChildEnvelopeSchema.safeParse`, so that one schema is ported as
//! zod 4 (`zod@4.6.7`) runs it: a loose object, the shape's keys parsed in order, absent
//! optional keys left out, defaults filled in, and every other key passed through after them.
//! The values are read with JS semantics (`eo_js`).

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::{Map, Value, json};

/// The keys a child carries itself. Everything else it answers with is its spec.
const REFINE_CHILD_ENVELOPE: [&str; 6] = [
    "type",
    "title",
    "body",
    "repository",
    "depends_on",
    "touches",
];

// recorded-literal: the constant DEPENDENCY_WAITS from @eo/core
const DEPENDENCY_WAITS: [&str; 3] = ["finished", "reached", "none"];

/// A key JS orders before the others: an array index, ascending.
/// (Copied from `rust/core-itemextensions-rs`.)
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// A property defined on an object literal, in JS property order.
/// (Copied from `rust/core-itemextensions-rs`.)
fn define(object: &mut Map<String, Value>, key: String, value: Value) {
    if let Some(slot) = object.get_mut(&key) {
        *slot = value;
        return;
    }
    let at = array_index(&key).map_or(object.len(), |n| {
        object
            .keys()
            .take_while(|k| array_index(k).is_some_and(|m| m < n))
            .count()
    });
    object.shift_insert(at, key, value);
}

/// A string's code units, one property each, as spread and `Object.keys` see them.
fn units_of(units: &[u16]) -> impl Iterator<Item = (String, Value)> + '_ {
    units.iter().enumerate().map(|(i, unit)| {
        let s = String::from_utf16(&[*unit])
            .map_or_else(|_| json!({ "$utf16": [unit] }), Value::String);
        (i.to_string(), s)
    })
}

/// `...value` in an object literal: own enumerable properties, a string's code units.
/// (Copied from `rust/core-itemextensions-rs`.)
fn spread_into(object: &mut Map<String, Value>, value: &Js<'_>) {
    match value.kind() {
        Kind::Object(o) => o
            .iter()
            .for_each(|(k, v)| define(object, k.clone(), v.clone())),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, v)| define(object, i.to_string(), v.clone())),
        Kind::String(u) => units_of(&u).for_each(|(k, v)| define(object, k, v)),
        _ => {}
    }
}

/// A `Set`/`Map` marker's elements (a Map's as `[key, value]` pairs).
fn collection<'v>(value: &Js<'v>) -> Option<&'v [Value]> {
    let o = value.input_json()?.as_object().filter(|o| o.len() == 1)?;
    let (tag, items) = o.iter().next()?;
    (tag == "$set" || tag == "$map").then_some(items.as_array()?.as_slice())
}

/// `[...value]`: arrays, a `Set`'s elements, a `Map`'s pairs, a string's code points.
/// (After `rust/core-itemtypeauthoring-rs`.)
fn spread_list(value: &Js<'_>, name: &str) -> Result<Value, String> {
    if let Some(items) = collection(value) {
        return Ok(Value::Array(items.to_vec()));
    }
    match (value.json(), value.kind()) {
        (Some(Value::Array(a)), _) => Ok(Value::Array(a.clone())),
        (_, Kind::String(u)) => Ok(Value::Array(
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

/// A Zod schema, as far as `ChildEnvelopeSchema` uses one.
enum Schema {
    /// `z.string().min(1)` when `true`, `z.string()` otherwise.
    Str(bool),
    /// `z.number().int().nonnegative()`.
    Index,
    /// `z.enum(DEPENDENCY_WAITS)`.
    Wait,
    List(&'static Schema),
    /// `z.object(shape)`: unknown keys stripped.
    Obj(&'static [(&'static str, Schema)]),
    /// `z.union([...])`: the first option that parses.
    Union(&'static [Schema]),
    Optional(&'static Schema),
    /// `.default(value)`: the value when the input is `undefined`.
    Default(&'static Schema, fn() -> Value),
}

use Schema::{Default, Index, List, Obj, Optional, Str, Union, Wait};

/// `DependencyOnStorySchema`: a bare index, or `{ story, wait, step? }`.
const DEPENDENCY_ON_STORY: Schema = Union(&[
    Index,
    Obj(&[
        ("story", Index),
        ("wait", Wait),
        ("step", Optional(&Str(true))),
    ]),
]);

/// `ChildEnvelopeSchema`'s shape, in order.
const CHILD_ENVELOPE: [(&str, Schema); 6] = [
    ("type", Optional(&Str(true))),
    ("title", Str(true)),
    ("body", Default(&Str(false), || json!(""))),
    ("repository", Optional(&Str(false))),
    (
        "depends_on",
        Default(&List(&DEPENDENCY_ON_STORY), || json!([])),
    ),
    ("touches", Default(&List(&Str(true)), || json!([]))),
];

/// One shape key of a `z.object`, into `out`: `None` where it fails.
fn parse_key(
    out: &mut Map<String, Value>,
    o: &Map<String, Value>,
    key: &str,
    field: &Schema,
) -> Option<()> {
    let value = Js::opt(o.get(key));
    if let Optional(_) = field {
        // An absent optional key contributes nothing; a present `undefined` stays undefined.
        if value.is_undefined() {
            if o.contains_key(key) {
                out.insert(key.into(), eo_js::undefined_value());
            }
            return Some(());
        }
    }
    out.insert(key.into(), parse(field, &value)?);
    Some(())
}

/// `schema.safeParse(value)`: the data, or `None` where it fails.
fn parse(schema: &Schema, value: &Js<'_>) -> Option<Value> {
    match (schema, value.kind()) {
        (Default(_, fallback), Kind::Undefined) => Some(fallback()),
        (Default(inner, _) | Optional(inner), _) => parse(inner, value),
        (Str(min), Kind::String(u)) => (!*min || !u.is_empty()).then(|| value.to_value()),
        (Index, Kind::Number(n)) => {
            let safe = n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0;
            (safe && n >= 0.0).then(|| value.to_value())
        }
        (Wait, Kind::String(_)) => DEPENDENCY_WAITS
            .iter()
            .any(|wait| value.is_str(wait))
            .then(|| value.to_value()),
        (List(inner), Kind::Array(a)) => a
            .iter()
            .map(|v| parse(inner, &Js::of(v)))
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        (Obj(shape), Kind::Object(o)) => {
            let mut out = Map::new();
            for (key, field) in *shape {
                parse_key(&mut out, o, key, field)?;
            }
            Some(Value::Object(out))
        }
        (Union(options), _) => options.iter().find_map(|option| parse(option, value)),
        _ => None,
    }
}

/// `ChildEnvelopeSchema.safeParse(entry)`: the envelope's fields, then every other key the
/// entry carries, or `None` where it fails.
fn parse_envelope(entry: &Js<'_>) -> Option<Map<String, Value>> {
    let Kind::Object(o) = entry.kind() else {
        return None;
    };
    let mut out = Map::new();
    for (key, field) in &CHILD_ENVELOPE {
        parse_key(&mut out, o, key, field)?;
    }
    for (key, value) in o {
        if REFINE_CHILD_ENVELOPE.contains(&key.as_str()) || key == "__proto__" {
            continue;
        }
        out.insert(key.clone(), value.clone());
    }
    Some(out)
}

/// `value ?? null`, owned.
fn or_null(value: &Js<'_>) -> Value {
    if value.is_nullish() {
        Value::Null
    } else {
        value.to_value()
    }
}

/// Port of `refineChildren` (`packages/core/src/schemas/refine.ts:412`).
pub fn refine_children(value: Value) -> Result<Vec<Value>, String> {
    let bag = Js::of(&value);
    if !matches!(bag.kind(), Kind::Array(_) | Kind::Object(_)) {
        return Ok(vec![]);
    }
    let mut entries = bag.get("children")?;
    if entries.is_nullish() {
        entries = bag.get("stories")?;
    }
    let Kind::Array(entries) = entries.kind() else {
        return Ok(vec![]);
    };

    let mut children = Vec::new();
    for entry in entries {
        let Some(data) = parse_envelope(&Js::of(entry)) else {
            continue;
        };
        let mut spec = Map::new();
        for (name, answered) in &data {
            if REFINE_CHILD_ENVELOPE.contains(&name.as_str()) {
                continue;
            }
            if !Js::of(answered).is_undefined() {
                spec.insert(name.clone(), answered.clone());
            }
        }
        let field = |name: &str| Js::opt(data.get(name));
        let mut child = Map::new();
        child.insert("type".into(), or_null(&field("type")));
        for name in ["title", "body", "repository", "depends_on", "touches"] {
            let value = field(name);
            if name != "repository" || !value.is_undefined() {
                child.insert(name.into(), value.to_value());
            }
        }
        child.insert("spec".into(), Value::Object(spec));
        children.push(Value::Object(child));
    }
    Ok(children)
}

/// `Object.keys(value)`: throws on `null` and `undefined`.
fn object_keys(value: &Js<'_>) -> Result<Vec<String>, String> {
    match value.kind() {
        Kind::Undefined | Kind::Null => {
            Err("TypeError: Cannot convert undefined or null to object".into())
        }
        Kind::Object(o) => Ok(o.keys().cloned().collect()),
        Kind::Array(a) => Ok((0..a.len()).map(|i| i.to_string()).collect()),
        Kind::String(u) => Ok(units_of(&u).map(|(k, _)| k).collect()),
        _ => Ok(vec![]),
    }
}

/// Port of `specFromAnswer` (`packages/core/src/schemas/intake.ts:237`).
fn spec_from_answer(shape: &Js<'_>, answer: &Map<String, Value>) -> Result<Value, String> {
    let mut spec = Map::new();
    for name in object_keys(&shape.get("properties")?)? {
        let value = Js::opt(answer.get(&name));
        if !value.is_undefined() {
            define(&mut spec, name, value.to_value());
        }
    }
    Ok(Value::Object(spec))
}

/// Port of `childSpec` (`packages/core/src/schemas/refine.ts:460`).
pub fn child_spec(shape: Value, child: Value) -> Result<Value, String> {
    let child = Js::of(&child);
    let mut answered = Map::new();
    spread_into(&mut answered, &child.get("spec")?);
    let kind = child.get("type")?;
    if !kind.is_null() {
        define(&mut answered, "type".into(), kind.to_value());
    }
    for name in ["title", "body", "repository", "depends_on", "touches"] {
        let value = child.get(name)?;
        if name != "repository" || !value.is_undefined() {
            define(&mut answered, name.into(), value.to_value());
        }
    }
    spec_from_answer(&Js::of(&shape), &answered)
}

/// `story[name]`, trimmed, unless it is absent or blank.
fn branch_of(story: &Js<'_>, name: &str) -> Result<Option<String>, String> {
    let value = story.get(name)?;
    if value.is_undefined() {
        return Ok(None);
    }
    let Some(text) = value.as_string() else {
        return Err(if value.is_null() {
            "TypeError: Cannot read properties of null (reading 'trim')".into()
        } else {
            format!("TypeError: story.{name}.trim is not a function")
        });
    };
    let trimmed = text.trim_matches(is_js_whitespace);
    Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
}

/// Port of `childrenFromStories` (`packages/core/src/schemas/refine.ts:483`).
pub fn children_from_stories(stories: Vec<Value>) -> Result<Vec<Value>, String> {
    stories
        .iter()
        .map(|story| {
            let story = Js::of(story);
            let mut child = Map::new();
            child.insert("type".into(), Value::Null);
            child.insert("title".into(), story.get("title")?.to_value());
            child.insert("body".into(), story.get("body")?.to_value());
            let repository = story.get("repository")?;
            if !repository.is_undefined() {
                child.insert("repository".into(), repository.to_value());
            }
            for name in ["depends_on", "touches"] {
                let list = spread_list(&story.get(name)?, &format!("story.{name}"))?;
                child.insert(name.into(), list);
            }
            let mut spec = Map::new();
            spread_into(&mut spec, &story.get("spec")?);
            let criteria = story.get("acceptance_criteria")?.to_value();
            define(&mut spec, "acceptance_criteria".into(), criteria);
            child.insert("spec".into(), Value::Object(spec));
            for (name, key) in [
                ("base_branch", "baseBranch"),
                ("existing_branch", "existingBranch"),
            ] {
                if let Some(branch) = branch_of(&story, name)? {
                    child.insert(key.into(), Value::String(branch));
                }
            }
            let priority = story.get("priority")?;
            if !priority.is_undefined() {
                child.insert("priority".into(), priority.to_value());
            }
            Ok(Value::Object(child))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn children_parse_through_the_envelope() {
        let answer = json!({ "children": [
            { "type": "story", "title": "A", "depends_on": [0, { "story": 1, "wait": "none", "x": 1 }], "extra": 2 },
            { "title": "" },
            { "title": "B", "touches": ["a b"] },
            "nope"
        ] });
        let out = refine_children(answer).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(
            out[0],
            json!({ "type": "story", "title": "A", "body": "", "depends_on": [0, { "story": 1, "wait": "none" }], "touches": [], "spec": { "extra": 2 } })
        );
        assert_eq!(out[1]["type"], Value::Null);
        assert_eq!(
            refine_children(json!({ "stories": [{ "title": "S", "depends_on": [-1] }] })).unwrap(),
            Vec::<Value>::new()
        );
        assert_eq!(refine_children(json!("x")).unwrap(), Vec::<Value>::new());
        assert_eq!(refine_children(json!([1])).unwrap(), Vec::<Value>::new());
    }

    #[test]
    fn child_spec_takes_what_the_shape_declares() {
        let shape = json!({ "properties": { "touches": {}, "customer": {}, "title": {}, "repository": {} } });
        let child = json!({ "type": null, "title": "T", "body": "", "depends_on": [], "touches": ["x"], "spec": { "customer": "c", "other": 1 } });
        assert_eq!(
            child_spec(shape, child.clone()).unwrap(),
            json!({ "touches": ["x"], "customer": "c", "title": "T" })
        );
        assert!(child_spec(json!({}), child).is_err());
        assert!(child_spec(json!({ "properties": {} }), Value::Null).is_err());
    }

    #[test]
    fn stories_become_children() {
        let stories = vec![json!({
            "title": "S", "body": "b", "acceptance_criteria": ["ok"], "depends_on": { "$set": [0] }, "touches": ["p"],
            "base_branch": "  main ", "existing_branch": " ", "priority": 2, "spec": { "acceptance_criteria": "old", "k": 1 }
        })];
        assert_eq!(
            children_from_stories(stories).unwrap(),
            vec![json!({
                "type": null, "title": "S", "body": "b", "depends_on": [0], "touches": ["p"],
                "spec": { "acceptance_criteria": ["ok"], "k": 1 }, "baseBranch": "main", "priority": 2
            })]
        );
        assert!(children_from_stories(vec![json!({ "depends_on": [], "touches": 3 })]).is_err());
        assert!(
            children_from_stories(vec![
                json!({ "depends_on": [], "touches": [], "base_branch": 1 })
            ])
            .is_err()
        );
    }
}
