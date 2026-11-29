//! The Rust port of `packages/core/src/schemas/index.ts`: the two functions it exports that
//! need no registry, `actionDefinitionProviderSchema` and `stripFieldTagBleed`.
//!
//! `actionAnswerDocument` (`schemas/actionDefinition.ts`) and `dialectOf`
//! (`schemas/outputSchema.ts`) are ported beside them, and the clarification branch is the
//! document `z.toJSONSchema(ClarificationRequiredSchema, { io: "input" })` emits under zod 4
//! (`zod@4.6.7`), after `spellTypeUnionsAsAnyOf` (which changes nothing in it). Values are read
//! with JS semantics (`eo_js`), and objects are built in JS property order: array-index keys
//! first, then insertion order, a spread key that is already there keeping its place.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::{Map, Value, json};

// recorded-literal: the constant JSON_SCHEMA_DIALECT from @eo/core
const JSON_SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";
// recorded-literal: the constant RESERVED_ANSWER_FIELDS from @eo/core
const RESERVED_ANSWER_FIELDS: [&str; 2] = ["result", "summary"];

/// The keys of the wrapper's `$defs` under which an embedded branch is put.
const EMBEDDED_BRANCH_PREFIX: &str = "outcome_";

/// The identity given to an embedded branch that declares none.
const EMBEDDED_BRANCH_ID: &str = "urn:eo:output-schema:";

/// The keywords whose meaning depends on which resource they sit in.
const REFERENCE_KEYWORDS: [&str; 9] = [
    "$ref",
    "$id",
    "$anchor",
    "$defs",
    "$dynamicRef",
    "$dynamicAnchor",
    "$recursiveRef",
    "$recursiveAnchor",
    "definitions",
];

/// A key JS orders before the others: an array index. (From `rust/core-itemextensions-rs`.)
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// A property defined on an object, in JS property order. (From `rust/core-itemextensions-rs`.)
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

/// The own enumerable properties `...value` copies: an object's, an array's and a string's
/// by index, none of a number's or a boolean's.
fn own_entries(value: &Js<'_>) -> Vec<(String, Value)> {
    match value.kind() {
        Kind::Object(o) => o.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Kind::Array(a) => a
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Kind::String(u) => (u.iter().enumerate())
            .map(|(i, unit)| (i.to_string(), crate::js::utf16_string(&[*unit])))
            .collect(),
        _ => Vec::new(),
    }
}

/// `actionAnswerDocument` (`packages/core/src/schemas/actionDefinition.ts:457`).
fn action_answer_document(definition: &Js<'_>) -> Result<Value, String> {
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
    let (dialect, properties, required) = (
        fields.get("$schema")?,
        fields.get("properties")?,
        fields.get("required")?,
    );
    let results = definition.get("results")?;
    let keys = results.array_for("map", "definition.results")?.iter();
    let keys = keys.map(|result| Ok(Js::of(result).get("key")?.to_value()));
    let keys = keys.collect::<Result<Vec<_>, String>>()?;

    let mut props = Map::new();
    define(
        &mut props,
        "result".into(),
        json!({ "type": "string", "enum": keys }),
    );
    define(&mut props, "summary".into(), json!({ "type": "string" }));
    if let Kind::Object(fp) = properties.kind() {
        fp.iter()
            .for_each(|(k, v)| define(&mut props, k.clone(), v.clone()));
    }
    let mut names = vec![json!("result"), json!("summary")];
    if let Kind::Array(listed) = required.kind() {
        let kept = listed.iter().filter(|name| {
            let name = Js::of(name);
            matches!(name.kind(), Kind::String(_))
                && !RESERVED_ANSWER_FIELDS.iter().any(|r| name.is_str(r))
        });
        names.extend(kept.cloned());
    }

    let mut document = Map::new();
    let dialect = match dialect.kind() {
        Kind::String(_) => dialect.to_value(),
        _ => json!(JSON_SCHEMA_DIALECT),
    };
    define(&mut document, "$schema".into(), dialect);
    define(&mut document, "properties".into(), Value::Object(props));
    define(&mut document, "required".into(), Value::Array(names));
    for (key, value) in own_entries(&fields) {
        if !["$schema", "properties", "required"].contains(&key.as_str()) {
            define(&mut document, key, value);
        }
    }
    // Last, so that it is what the document says whatever `fields` said of its own type.
    define(&mut document, "type".into(), json!("object"));
    Ok(Value::Object(document))
}

/// `CLARIFICATION_REQUIRED.toJsonSchema()`: zod's document for `ClarificationRequiredSchema`,
/// built by zod's rules — a check before the `type` it narrows, a `default` before both, and
/// a defaulted key left out of `required` (`io: "input"`).
fn clarification_document() -> Value {
    let text = json!({ "type": "string", "minLength": 1 });
    let options = json!({ "default": [], "type": "array", "items": { "type": "string" } });
    let question = json!({
        "type": "object",
        "properties": {
            "id": text, "question": text, "why": text, "options": options,
            "allow_free_text": { "default": true, "type": "boolean" },
        },
        "required": ["id", "question", "why"],
    });
    json!({
        "$schema": JSON_SCHEMA_DIALECT,
        "type": "object",
        "properties": {
            "status": { "type": "string", "const": "clarification_required" },
            "questions": { "minItems": 1, "type": "array", "items": question },
        },
        "required": ["status", "questions"],
    })
}

/// `dialectOf` (`packages/core/src/schemas/outputSchema.ts:99`).
fn dialect_of(document: &Value) -> Value {
    // A boolean document declares nothing.
    let declared = Js::opt(document.as_object().and_then(|o| o.get("$schema")));
    match declared.kind() {
        Kind::String(_) => declared.to_value(),
        _ => json!(JSON_SCHEMA_DIALECT),
    }
}

/// `carriesReferences`: any key anywhere that would be read relative to the document's root.
fn carries_references(value: &Value) -> bool {
    match value {
        Value::Array(a) => a.iter().any(carries_references),
        Value::Object(o) => o.iter().any(|(k, child)| {
            REFERENCE_KEYWORDS.contains(&k.as_str()) || carries_references(child)
        }),
        _ => false,
    }
}

/// `placeBranch`: one branch of the wrapper, embedded under `$defs` when it refers to itself.
fn place_branch(document: Value, index: usize, defs: &mut Map<String, Value>) -> Value {
    let mut copy = match document {
        Value::Bool(true) => return json!({}),
        Value::Bool(false) => return json!({ "not": {} }),
        other => own_entries(&Js::of(&other))
            .into_iter()
            .collect::<Map<_, _>>(),
    };
    copy.shift_remove("$schema");
    if !copy
        .iter()
        .any(|(k, v)| REFERENCE_KEYWORDS.contains(&k.as_str()) || carries_references(v))
    {
        return Value::Object(copy);
    }
    if !matches!(Js::opt(copy.get("$id")).kind(), Kind::String(_)) {
        copy.insert("$id".into(), json!(format!("{EMBEDDED_BRANCH_ID}{index}")));
    }
    defs.insert(
        format!("{EMBEDDED_BRANCH_PREFIX}{index}"),
        Value::Object(copy),
    );
    json!({ "$ref": format!("#/$defs/{EMBEDDED_BRANCH_PREFIX}{index}") })
}

/// `providerSchemaFor` (`packages/core/src/schemas/index.ts:151`), for a schema that does not
/// say its value may be absent.
fn provider_schema_for(document: Value) -> Value {
    let mut defs = Map::new();
    let dialect = dialect_of(&document);
    let branches: Vec<Value> = [clarification_document(), document]
        .into_iter()
        .enumerate()
        .map(|(index, branch)| place_branch(branch, index, &mut defs))
        .collect();
    let mut wrapper = json!({
        "$schema": dialect,
        "type": "object",
        "properties": { "outcome": { "anyOf": branches } },
        "required": ["outcome"],
    });
    if let (false, Some(w)) = (defs.is_empty(), wrapper.as_object_mut()) {
        w.insert("$defs".into(), Value::Object(defs));
    }
    wrapper
}

/// Port of `actionDefinitionProviderSchema` (`packages/core/src/schemas/index.ts:218`).
pub fn action_definition_provider_schema(definition: Value) -> Result<Value, String> {
    let document = action_answer_document(&Js::of(&definition))?;
    Ok(provider_schema_for(document))
}

/// Port of `stripFieldTagBleed` (`packages/core/src/schemas/index.ts:355`): removes the first
/// match of `\s*</KEY>\s*(?:</invoke>\s*)?$`, `KEY` the key as a literal. `\s` is JS's
/// whitespace, and the match is the leftmost one, which starts where a run of whitespace does.
pub fn strip_field_tag_bleed(key: String, value: String) -> Result<String, String> {
    let tag = format!("</{key}>");
    let skip_ws = |s: &str| s.trim_start_matches(is_js_whitespace).len();
    let matches_from = |rest: &str| {
        let rest = &rest[rest.len() - skip_ws(rest)..];
        let Some(rest) = rest.strip_prefix(tag.as_str()) else {
            return false;
        };
        let rest = rest.trim_start_matches(is_js_whitespace);
        rest.is_empty()
            || rest
                .strip_prefix("</invoke>")
                .is_some_and(|r| skip_ws(r) == 0)
    };
    let mut after_ws = false;
    for (at, c) in value.char_indices() {
        if !after_ws && matches_from(&value[at..]) {
            return Ok(value[..at].to_string());
        }
        after_ws = is_js_whitespace(c);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_only_the_fields_own_tag_at_the_end() {
        let strip =
            |k: &str, v: &str| strip_field_tag_bleed(k.into(), v.into()).unwrap_or_default();
        assert_eq!(
            strip("note", "Filed it. \n</note> </invoke>\n"),
            "Filed it."
        );
        assert_eq!(strip("note", "a</note></note>"), "a</note>");
        assert_eq!(strip("note", "a</note> x"), "a</note> x");
        assert_eq!(strip("a.b", "x</a.b>"), "x");
        assert_eq!(strip("a.b", "x</aXb>"), "x</aXb>");
        assert_eq!(
            strip("n", "x</n></invoke></invoke>"),
            "x</n></invoke></invoke>"
        );
    }

    #[test]
    fn wraps_the_answer_document_beside_a_clarification() {
        let definition = json!({
            "results": [{ "key": "done" }],
            "fields": { "properties": { "0": {}, "x": {} }, "required": ["x", "summary", 1], "type": "string", "a": 1 },
        });
        let schema = action_definition_provider_schema(definition).unwrap_or_default();
        let branch = &schema["properties"]["outcome"]["anyOf"][1];
        let keys: Vec<_> = branch
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        assert_eq!(keys, ["properties", "required", "type", "a"]);
        let props: Vec<_> = branch["properties"]
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        assert_eq!(props, ["0", "result", "summary", "x"]);
        assert_eq!(branch["required"], json!(["result", "summary", "x"]));
        assert_eq!(schema["required"], json!(["outcome"]));
        let embedded = json!({ "results": [], "fields": { "$defs": {} } });
        let schema = action_definition_provider_schema(embedded).unwrap_or_default();
        assert_eq!(
            schema["properties"]["outcome"]["anyOf"][1],
            json!({ "$ref": "#/$defs/outcome_1" })
        );
        assert_eq!(
            schema["$defs"]["outcome_1"]["$id"],
            json!("urn:eo:output-schema:1")
        );
        assert!(action_definition_provider_schema(json!({})).is_err());
        assert!(action_definition_provider_schema(json!({ "fields": {} })).is_err());
    }
}
