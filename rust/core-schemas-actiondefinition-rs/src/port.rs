//! The Rust port of `packages/core/src/schemas/actionDefinition.ts`: an action a role defines
//! for itself, as data (EO-421).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), so an input the types
//! never promised answers (or throws) as the original does. Object literals and spreads keep
//! JS property order (array-index keys first), `Set`s compare by SameValueZero, and
//! `JSON.stringify` drops `undefined` properties as V8 does.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_to_string};
use serde_json::{Map, Value, json};

/// The two answer properties every role-defined action has.
const RESERVED_ANSWER_FIELDS: [&str; 2] = ["result", "summary"];
/// The single result a schema that declared none is given.
const DEFAULT_RESULT_KEY: &str = "done";
/// The actions no pipeline step dispatches (EO-422).
const UNDISPATCHED_ACTIONS: [&str; 5] = ["respond", "interpret", "assist", "scenario", "clarify"];
// recorded-literal: the constant JSON_SCHEMA_DIALECT from @eo/core
const JSON_SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

fn is_plain_object(value: &Js<'_>) -> bool {
    matches!(value.kind(), Kind::Object(_))
}

fn is_reserved(name: &Js<'_>) -> bool {
    RESERVED_ANSWER_FIELDS.iter().any(|r| name.is_str(r))
}

/// A string's code units as a JSON value: a `$utf16` marker where they are not well-formed.
fn units_value(units: Vec<u16>) -> Value {
    String::from_utf16(&units).map_or_else(|_| json!({ "$utf16": units }), Value::String)
}

/// `String.prototype.trim`.
fn trim_units(units: &[u16]) -> &[u16] {
    let ws = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(is_js_whitespace);
    let start = units.iter().position(|u| !ws(u)).unwrap_or(units.len());
    let end = units.iter().rposition(|u| !ws(u)).map_or(start, |i| i + 1);
    &units[start..end]
}

/// `value.trim()`: throws on nullish, and where the value has no such method.
fn trim_of(value: &Js<'_>, expr: &str) -> Result<Vec<u16>, String> {
    value.get("trim")?;
    match value.kind() {
        Kind::String(u) => Ok(trim_units(&u).to_vec()),
        _ => Err(format!("TypeError: {expr}.trim is not a function")),
    }
}

/// `value.length === 0`.
fn is_empty_list(value: &Js<'_>) -> Result<bool, String> {
    Ok(value.get("length")?.strict_eq(&Js::owned(json!(0))))
}

/// `gaps_found` as a person would write it: "Gaps found".
fn label_from_key(key: &[u16]) -> Value {
    // `key.replace(/_+/g, " ")`
    let mut replaced = Vec::with_capacity(key.len());
    for (i, &u) in key.iter().enumerate() {
        if u != u16::from(b'_') {
            replaced.push(u);
        } else if i == 0 || key[i - 1] != u16::from(b'_') {
            replaced.push(u16::from(b' '));
        }
    }
    let words = trim_units(&replaced);
    let Some((&first, rest)) = words.split_first() else {
        return units_value(key.to_vec());
    };
    // `charAt(0).toUpperCase()`: one code unit, so half a surrogate pair stays as it is.
    let mut label: Vec<u16> = match char::from_u32(u32::from(first)) {
        Some(c) => c
            .to_uppercase()
            .collect::<String>()
            .encode_utf16()
            .collect(),
        None => vec![first],
    };
    label.extend_from_slice(rest);
    units_value(label)
}

/// A key JS orders before the others: an array index, ascending.
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// A property defined on an object literal, in JS property order.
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

/// `{ ...value }`: own enumerable properties, a string's code units, nothing of a primitive.
fn entries(value: &Js<'_>) -> Map<String, Value> {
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
            .map(|(i, unit)| (i.to_string(), units_value(vec![*unit])))
            .collect(),
        _ => Map::new(),
    }
}

/// `for (const each of value)`: arrays by element, strings by code point.
fn iterate<'v>(value: &'v Js<'_>, name: &str) -> Result<Vec<Js<'v>>, String> {
    match value.kind() {
        Kind::Array(items) => Ok(items.iter().map(Js::of).collect()),
        Kind::String(units) => Ok(char::decode_utf16(units)
            .map(|c| {
                Js::owned(c.map_or_else(
                    |e| json!({ "$utf16": [e.unpaired_surrogate()] }),
                    |c| Value::String(c.to_string()),
                ))
            })
            .collect()),
        _ => Err(format!("TypeError: {name} is not iterable")),
    }
}

/// A `Set` member under SameValueZero: NaN is itself, `-0` is `0`, objects by identity.
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// `JSON.stringify(value)`: `None` for `undefined`, as JS returns no string.
fn stringify(value: &Js<'_>) -> Option<String> {
    let mut out = String::new();
    (!value.is_undefined()).then(|| {
        write_json(value, &mut out);
        out
    })
}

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

/// Port of `isUndispatchedAction` (`packages/core/src/schemas/actionDefinition.ts:72`).
pub fn is_undispatched_action(action: String) -> Result<bool, String> {
    Ok(UNDISPATCHED_ACTIONS.contains(&action.as_str()))
}

fn fields_from(fields: &Js<'_>) -> Result<Value, String> {
    if is_empty_list(fields)? {
        return Ok(json!({}));
    }
    let mut properties = Map::new();
    for field in &iterate(fields, "fields")? {
        let description = trim_of(&field.get("description")?, "field.description")?;
        let name = field.get("name")?.to_js_string();
        let mut property = if field.get("type")?.is_str("string_list") {
            json!({ "type": "array", "items": { "type": "string" } })
        } else {
            json!({ "type": field.get("type")?.to_value() })
        };
        if !description.is_empty()
            && let Value::Object(p) = &mut property
        {
            p.insert("description".into(), units_value(description));
        }
        // An object assigned to `__proto__` becomes the prototype, not a property.
        if name != "__proto__" {
            define(&mut properties, name, property);
        }
    }
    let required = fields
        .filter("fields", |field| Ok(field.get("required")?.truthy()))?
        .into_iter()
        .map(|field| Ok(Js::of(field).get("name")?.to_value()))
        .collect::<Result<Vec<_>, String>>()?;
    let mut schema = json!({ "type": "object", "properties": properties });
    if !required.is_empty()
        && let Value::Object(s) = &mut schema
    {
        s.insert("required".into(), Value::Array(required));
    }
    Ok(schema)
}

/// Port of `fieldsFromList` (`packages/core/src/schemas/actionDefinition.ts:337`).
pub fn fields_from_list(fields: Value) -> Result<Value, String> {
    fields_from(&Js::of(&fields))
}

/// Port of `proposedActionDraft` (`packages/core/src/schemas/actionDefinition.ts:349`).
pub fn proposed_action_draft(proposed: Value) -> Result<Value, String> {
    let proposed = Js::of(&proposed);
    let mut draft = Map::new();
    for name in ["role", "action", "description", "results"] {
        draft.insert(name.into(), proposed.get(name)?.to_value());
    }
    draft.insert("fields".into(), fields_from(&proposed.get("fields")?)?);
    Ok(Value::Object(draft))
}

/// `new Set(list.map((result) => result.key))`, in insertion order.
fn result_keys(list: &Js<'_>, name: &str) -> Result<Vec<(Key, Value)>, String> {
    let mut keys: Vec<(Key, Value)> = Vec::new();
    let mapped = list
        .array_for("map", name)?
        .iter()
        .map(|result| {
            let result = Js::of(result);
            let k = result.get("key")?;
            Ok((key(&k), k.to_value()))
        })
        .collect::<Result<Vec<_>, String>>()?;
    for (k, v) in mapped {
        if !keys.iter().any(|(seen, _)| *seen == k) {
            keys.push((k, v));
        }
    }
    Ok(keys)
}

fn missing_from(from: &[(Key, Value)], other: &[(Key, Value)]) -> Vec<Value> {
    from.iter()
        .filter(|(k, _)| !other.iter().any(|(o, _)| o == k))
        .map(|(_, v)| v.clone())
        .collect()
}

/// Port of `proposedActionChange` (`packages/core/src/schemas/actionDefinition.ts:426`).
pub fn proposed_action_change(existing: Value, proposed: Value) -> Result<Value, String> {
    let existing = Js::of(&existing);
    let proposed = Js::of(&proposed);
    if existing.is_undefined() {
        return Ok(json!({ "kind": "new" }));
    }
    let existing_results = existing.get("results")?;
    let before = result_keys(&existing_results, "existing.results")?;
    let proposed_results = proposed.get("results")?;
    let after = result_keys(&proposed_results, "proposed.results")?;
    let added = missing_from(&after, &before);
    let removed = missing_from(&before, &after);
    let same = added.is_empty()
        && removed.is_empty()
        && existing
            .get("description")?
            .strict_eq(&proposed.get("description")?)
        && stringify(&existing_results) == stringify(&proposed_results)
        && stringify(&existing.get("fields")?) == stringify(&proposed.get("fields")?);
    Ok(if same {
        json!({ "kind": "same" })
    } else {
        json!({ "kind": "changed", "added": added, "removed": removed })
    })
}

/// Port of `actionAnswerDocument` (`packages/core/src/schemas/actionDefinition.ts:457`).
pub fn action_answer_document(definition: Value) -> Result<Value, String> {
    let definition = Js::of(&definition);
    let fields = definition.get("fields")?;
    if fields.is_nullish() {
        let what = if fields.is_null() {
            "null"
        } else {
            "undefined"
        };
        return Err(format!(
            "TypeError: Cannot destructure property '$schema' of 'definition.fields' as it is {what}."
        ));
    }
    let dialect = fields.get("$schema")?;
    let properties = fields.get("properties")?;
    let required = fields.get("required")?;
    let mut rest = entries(&fields);
    for taken in ["$schema", "properties", "required"] {
        rest.shift_remove(taken);
    }
    let field_properties = entries(&if is_plain_object(&properties) {
        properties
    } else {
        Js::owned(json!({}))
    });
    let field_required: Vec<Value> = match required.kind() {
        Kind::Array(names) => names
            .iter()
            .filter(|name| matches!(Js::of(name).kind(), Kind::String(_)))
            .cloned()
            .collect(),
        _ => Vec::new(),
    };

    let mut document = Map::new();
    let dialect = if matches!(dialect.kind(), Kind::String(_)) {
        dialect.to_value()
    } else {
        Value::from(JSON_SCHEMA_DIALECT)
    };
    document.insert("$schema".into(), dialect);
    let keys = definition
        .get("results")?
        .array_for("map", "definition.results")?
        .iter()
        .map(|result| Ok(Js::of(result).get("key")?.to_value()))
        .collect::<Result<Vec<_>, String>>()?;
    let mut answer = Map::new();
    answer.insert("result".into(), json!({ "type": "string", "enum": keys }));
    answer.insert("summary".into(), json!({ "type": "string" }));
    for (name, schema) in field_properties {
        define(&mut answer, name, schema);
    }
    document.insert("properties".into(), Value::Object(answer));
    let mut names = vec![json!("result"), json!("summary")];
    names.extend(
        field_required
            .into_iter()
            .filter(|n| !is_reserved(&Js::of(n))),
    );
    document.insert("required".into(), Value::Array(names));
    for (name, value) in rest {
        define(&mut document, name, value);
    }
    // Last, so that it is what the document says whatever `fields` said of its own type.
    define(&mut document, "type".into(), json!("object"));
    Ok(Value::Object(document))
}

/// Port of `actionShapeFromSchema` (`packages/core/src/schemas/actionDefinition.ts:509`).
pub fn action_shape_from_schema(document: Value) -> Result<Value, String> {
    let shape = |keys: Vec<Value>, fields: Value| {
        let results: Vec<Value> = keys
            .into_iter()
            .map(|key| {
                let units: Vec<u16> = match Js::of(&key).kind() {
                    Kind::String(u) => u,
                    _ => Vec::new(),
                };
                json!({ "key": key, "label": label_from_key(&units), "meaning": "" })
            })
            .collect();
        json!({ "results": results, "fields": fields })
    };
    let fallback = || vec![Value::from(DEFAULT_RESULT_KEY)];
    let document = Js::of(&document);
    let Kind::Object(written) = document.kind() else {
        return Ok(shape(fallback(), json!({})));
    };
    let declared_type = document.get("type")?;
    if !declared_type.is_undefined() && !declared_type.is_str("object") {
        return Ok(shape(fallback(), json!({})));
    }

    let declared_properties = document.get("properties")?;
    let properties = match declared_properties.kind() {
        Kind::Object(p) => p.clone(),
        _ => Map::new(),
    };
    let declared = Js::opt(properties.get("result"));
    let mut keys: Option<Vec<Value>> = None;
    let type_ok = |d: &Js<'_>| -> Result<bool, String> {
        let t = d.get("type")?;
        Ok(t.is_undefined() || t.is_str("string"))
    };
    if is_plain_object(&declared)
        && type_ok(&declared)?
        && let Kind::Array(list) = declared.get("enum")?.kind()
        && !list.is_empty()
        && list
            .iter()
            .all(|k| matches!(Js::of(k).kind(), Kind::String(_)))
    {
        let mut unique: Vec<(Key, Value)> = Vec::new();
        for k in list {
            let id = key(&Js::of(k));
            if !unique.iter().any(|(seen, _)| *seen == id) {
                unique.push((id, k.clone()));
            }
        }
        keys = Some(unique.into_iter().map(|(_, v)| v).collect());
    }

    let mut fields = written.clone();
    if is_plain_object(&declared_properties) {
        let kept: Map<String, Value> = properties
            .into_iter()
            .filter(|(name, _)| !RESERVED_ANSWER_FIELDS.contains(&name.as_str()))
            .collect();
        fields.insert("properties".into(), Value::Object(kept));
    }
    if let Kind::Array(required) = document.get("required")?.kind() {
        let kept = required
            .iter()
            .filter(|name| {
                let name = Js::of(name);
                !matches!(name.kind(), Kind::String(_)) || !is_reserved(&name)
            })
            .cloned()
            .collect();
        fields.insert("required".into(), Value::Array(kept));
    }
    Ok(shape(keys.unwrap_or_else(fallback), Value::Object(fields)))
}

/// `lines.join("\n")` reads `undefined` and `null` as empty.
fn join_text(value: &Js<'_>) -> String {
    if value.is_nullish() {
        String::new()
    } else {
        value.to_js_string()
    }
}

/// Port of `renderActionDefinitionTask` (`packages/core/src/schemas/actionDefinition.ts:547`).
pub fn render_action_definition_task(definition: Value) -> Result<String, String> {
    let definition = Js::of(&definition);
    let mut lines: Vec<String> = Vec::new();
    let description = definition.get("description")?;
    if !description.is_str("") {
        lines.push(join_text(&description));
        lines.push(String::new());
    }
    lines.push(format!(
        "Answer the \"{}\" action with `result` set to exactly one of these keys, and `summary` saying what you did and what you found — it is posted to the thread as your comment:",
        definition.get("action")?.to_js_string()
    ));
    let results = definition.get("results")?;
    for result in &iterate(&results, "definition.results")? {
        let meaning = result.get("meaning")?;
        let key = result.get("key")?.to_js_string();
        let said = if meaning.is_str("") {
            result.get("label")?
        } else {
            meaning
        };
        lines.push(format!("- `{key}` — {}", said.to_js_string()));
    }
    Ok(lines.join("\n"))
}

/// Port of `actionAnswerSummary` (`packages/core/src/schemas/actionDefinition.ts:560`).
pub fn action_answer_summary(answer: Value) -> Result<Option<String>, String> {
    let answer = Js::of(&answer);
    if !is_plain_object(&answer) {
        return Ok(None);
    }
    let summary = answer.get("summary")?;
    Ok(match summary.kind() {
        Kind::String(u) if !trim_units(&u).is_empty() => summary.as_string(),
        _ => None,
    })
}

/// Port of `keptDefinitionsNote` (`packages/core/src/schemas/actionDefinition.ts:576`).
pub fn kept_definitions_note(kept: Value) -> Result<String, String> {
    let kept = Js::of(&kept);
    if is_empty_list(&kept)? {
        return Ok(String::new());
    }
    let entries = kept.array_for("map", "kept")?;
    let named = entries
        .iter()
        .map(|entry| {
            let entry = Js::of(entry);
            if entry.is_nullish() {
                let what = if entry.is_null() { "null" } else { "undefined" };
                return Err(format!(
                    "TypeError: Cannot destructure property 'role' of '{what}' as it is {what}."
                ));
            }
            let role = entry.get("role")?.to_js_string();
            let action = entry.get("action")?.to_js_string();
            Ok(format!("{role}'s \"{action}\""))
        })
        .collect::<Result<Vec<_>, String>>()?
        .join(", ");
    Ok(if entries.len() == 1 {
        format!(
            "This installation already defines {named} differently; its own definition was kept and the file's was not applied."
        )
    } else {
        format!(
            "This installation already defines these actions differently: {named}. Its own definitions were kept and the file's were not applied."
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn labels_read_as_words() {
        assert_eq!(label_from_key(&units("gaps_found")), json!("Gaps found"));
        assert_eq!(label_from_key(&units("__")), json!("__"));
        assert_eq!(label_from_key(&units("ß_x")), json!("SS x"));
        assert_eq!(label_from_key(&units("a__b")), json!("A b"));
    }

    #[test]
    fn fields_become_a_schema() {
        let list = json!([
            { "name": "gaps", "type": "string_list", "required": true, "description": " the gaps " },
            { "name": "1", "type": "number", "required": false, "description": "" },
        ]);
        assert_eq!(
            fields_from_list(list).unwrap(),
            json!({
                "type": "object",
                "properties": {
                    "1": { "type": "number" },
                    "gaps": { "type": "array", "items": { "type": "string" }, "description": "the gaps" },
                },
                "required": ["gaps"],
            })
        );
        assert_eq!(fields_from_list(json!("")).unwrap(), json!({}));
        assert!(fields_from_list(json!(0)).is_err());
        assert!(fields_from_list(json!("x")).is_err());
    }

    #[test]
    fn changes_compare_keys_and_text() {
        let a = json!({ "description": "d", "results": [{ "key": "x" }], "fields": {} });
        let b = json!({ "description": "d", "results": [{ "key": "y" }], "fields": {} });
        assert_eq!(
            proposed_action_change(a.clone(), b).unwrap(),
            json!({ "kind": "changed", "added": ["y"], "removed": ["x"] })
        );
        assert_eq!(
            proposed_action_change(a.clone(), a.clone()).unwrap(),
            json!({ "kind": "same" })
        );
        assert_eq!(
            proposed_action_change(eo_js::undefined_value(), json!(0)).unwrap(),
            json!({ "kind": "new" })
        );
        assert!(proposed_action_change(Value::Null, a).is_err());
    }

    #[test]
    fn answer_document_puts_type_last() {
        let definition = json!({
            "results": [{ "key": "ok" }],
            "fields": { "type": "object", "properties": { "result": {}, "n": {} }, "required": ["n", "summary", 3], "additionalProperties": false },
        });
        assert_eq!(
            action_answer_document(definition).unwrap(),
            json!({
                "$schema": JSON_SCHEMA_DIALECT,
                "properties": { "result": {}, "summary": { "type": "string" }, "n": {} },
                "required": ["result", "summary", "n"],
                "type": "object",
                "additionalProperties": false,
            })
        );
        assert!(action_answer_document(json!({})).is_err());
    }

    #[test]
    fn shapes_and_notes() {
        let doc = json!({ "properties": { "result": { "enum": ["a", "a", "b_c"] }, "x": {} }, "required": ["result", "x"] });
        assert_eq!(
            action_shape_from_schema(doc).unwrap(),
            json!({
                "results": [
                    { "key": "a", "label": "A", "meaning": "" },
                    { "key": "b_c", "label": "B c", "meaning": "" },
                ],
                "fields": { "properties": { "x": {} }, "required": ["x"] },
            })
        );
        assert_eq!(
            action_answer_summary(json!({ "summary": " s " })).unwrap(),
            Some(" s ".into())
        );
        assert_eq!(
            action_answer_summary(json!({ "summary": " " })).unwrap(),
            None
        );
        assert!(kept_definitions_note(json!({})).is_err());
        assert!(is_undispatched_action("assist".into()).unwrap());
    }
}
