//! The documents the core composes rather than looks up (KAN-147): what `intake` answers with,
//! a classification into one of the project's types (`intakeOutputSchemaFor`,
//! `packages/core/src/schemas/intake.ts`), and what a decomposition answers with, children of the
//! project's work types (`refineOutputSchemaFor`, `schemas/refine.ts`). Each type's own fields
//! go in through `withoutEoKeywords` and `narrowEnvelopeField`, the gated ports in
//! `core-schemas-specshape-rs`. Objects are built in JavaScript's property order, as the
//! TypeScript's object literals and assignments build them.

use serde_json::{Map, Value, json};

use super::{js_keys, js_object_insert};

/// `type.slug`, `type.container` and `type.specShape` of one registry item type, as
/// `knowledge::item_types_for` writes it, its fields in the order zod parses them into.
struct Composable<'a> {
    slug: &'a Value,
    container: bool,
    properties: Map<String, Value>,
    required: Vec<Value>,
}

impl<'a> Composable<'a> {
    fn of(entry: &'a Value) -> Self {
        Self::read(entry, parsed_property)
    }

    /// A type as a pack ships it (`DEVELOPER_ITEM_TYPES`' values), its fields in the order the
    /// pack declares them: nothing has parsed them.
    fn shipped(entry: &'a Value) -> Self {
        Self::read(entry, Value::clone)
    }

    fn read(entry: &'a Value, field: fn(&Value) -> Value) -> Self {
        let shape = &entry["specShape"];
        Self {
            slug: &entry["slug"],
            container: entry["container"] == Value::Bool(true),
            properties: shape["properties"]
                .as_object()
                .map(|properties| {
                    let mut parsed = Map::new();
                    for name in js_keys(properties) {
                        js_object_insert(&mut parsed, name.to_owned(), field(&properties[name]));
                    }
                    parsed
                })
                .unwrap_or_default(),
            required: shape["required"].as_array().cloned().unwrap_or_default(),
        }
    }

    /// Each declared field over the envelope's own property of that name, if it has one.
    fn fields_over(&self, properties: &mut Map<String, Value>) -> Result<(), String> {
        for name in js_keys(&self.properties) {
            let property = &self.properties[name];
            let declared = core_schemas_specshape_rs::port::without_eo_keywords(property.clone())?;
            let field = match properties.get(name) {
                None => declared,
                Some(envelope) => core_schemas_specshape_rs::port::narrow_envelope_field(
                    envelope.clone(),
                    declared,
                )?,
            };
            js_object_insert(properties, name.to_owned(), field);
        }
        Ok(())
    }
}

/// `SpecPropertySchema`'s keys first, in its order, then the rest as they came: a field as
/// `SpecShapeSchema.safeParse` gives it back (`itemTypesRepo.ts`'s `specShapeOf`), since zod's
/// loose object writes its own keys before the ones it passes through. Its `items` likewise.
const SPEC_PROPERTY_KEYS: [&str; 8] = [
    "type",
    "items",
    "enum",
    "title",
    "description",
    "x-eo-criteria",
    "x-eo-criteria-offer",
    "x-eo-added",
];

fn loose(object: &Map<String, Value>, own: &[&str]) -> Map<String, Value> {
    let mut out = Map::new();
    for key in own {
        if let Some(value) = object.get(*key) {
            js_object_insert(&mut out, (*key).to_owned(), value.clone());
        }
    }
    for key in js_keys(object) {
        if !own.contains(&key) {
            js_object_insert(&mut out, key.to_owned(), object[key].clone());
        }
    }
    out
}

fn parsed_property(property: &Value) -> Value {
    let Some(object) = property.as_object() else {
        return property.clone();
    };
    let mut parsed = loose(object, &SPEC_PROPERTY_KEYS);
    if let Some(Value::Object(items)) = parsed.get("items") {
        let items = Value::Object(loose(items, &["type"]));
        js_object_insert(&mut parsed, "items".into(), items);
    }
    Value::Object(parsed)
}

fn object(pairs: Vec<(&str, Value)>) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, value) in pairs {
        js_object_insert(&mut out, key.to_owned(), value);
    }
    out
}

/// `branchFor(type)`: a classification into this type.
fn intake_branch(item_type: &Composable<'_>) -> Result<Value, String> {
    let mut properties = object(vec![
        ("type", json!({ "type": "string", "const": item_type.slug })),
        ("ready", json!({ "type": "boolean", "const": true })),
    ]);
    let mut required = vec![json!("type"), json!("ready")];
    if item_type.container {
        js_object_insert(
            &mut properties,
            "understanding".into(),
            json!({ "type": "string", "minLength": 1 }),
        );
        js_object_insert(
            &mut properties,
            "decisions".into(),
            json!({ "default": [], "type": "array", "items": {
                "type": "object",
                "properties": {
                    "topic": { "type": "string", "minLength": 1 },
                    "decision": { "type": "string", "minLength": 1 },
                },
                "required": ["topic", "decision"],
            } }),
        );
        required.push(json!("understanding"));
    } else {
        js_object_insert(
            &mut properties,
            "title".into(),
            json!({ "type": "string", "minLength": 1 }),
        );
        js_object_insert(&mut properties, "body".into(), json!({ "type": "string" }));
        required.extend([json!("title"), json!("body")]);
    }
    item_type.fields_over(&mut properties)?;
    // `required.push(...type.specShape.required.filter((name) => !required.includes(name)))`:
    // filtered against the list as it stood before the push.
    let kept: Vec<Value> = item_type
        .required
        .iter()
        .filter(|name| !required.contains(name))
        .cloned()
        .collect();
    required.extend(kept);
    Ok(Value::Object(object(vec![
        ("type", json!("object")),
        ("properties", Value::Object(properties)),
        ("required", Value::Array(required)),
    ])))
}

/// `intakeOutputSchemaFor(registry.itemTypes.values())`'s document.
pub fn intake_document(item_types: &[Value]) -> Result<Value, String> {
    intake_document_of(item_types, Composable::of)
}

/// `intakeOutputSchemaFor(Object.values(DEVELOPER_ITEM_TYPES))`: the same document over the types
/// the packs ship, as the registry's own role declares it.
pub fn shipped_intake_document(item_types: &[Value]) -> Result<Value, String> {
    intake_document_of(item_types, Composable::shipped)
}

fn intake_document_of<'a>(
    item_types: &'a [Value],
    composable: fn(&'a Value) -> Composable<'a>,
) -> Result<Value, String> {
    if item_types.is_empty() {
        return Ok(json!({
            "type": "object",
            "properties": {
                "type": { "type": "string", "minLength": 1 },
                "ready": { "type": "boolean", "const": true },
            },
            "required": ["type", "ready"],
        }));
    }
    let branches = item_types
        .iter()
        .map(|entry| intake_branch(&composable(entry)))
        .collect::<Result<Vec<_>, String>>()?;
    Ok(json!({ "anyOf": branches }))
}

/// `childBranch(type)`: a child of this work type.
fn refine_branch(item_type: &Composable<'_>) -> Result<Value, String> {
    let gate = json!({
        "type": "object",
        "properties": {
            "story": { "type": "integer", "minimum": 0 },
            "wait": { "type": "string", "enum": ["finished", "reached", "none"] },
            "step": { "type": "string", "minLength": 1 },
        },
        "required": ["story", "wait"],
        "additionalProperties": false,
    });
    let mut properties = object(vec![
        ("type", json!({ "type": "string", "const": item_type.slug })),
        ("title", json!({ "type": "string", "minLength": 1 })),
        ("body", json!({ "type": "string" })),
        ("repository", json!({ "type": "string" })),
        (
            "depends_on",
            json!({ "default": [], "type": "array", "items": { "anyOf": [{ "type": "integer", "minimum": 0 }, gate] } }),
        ),
        (
            "touches",
            json!({ "default": [], "type": "array", "items": { "type": "string", "pattern": "^\\S+$" } }),
        ),
    ]);
    item_type.fields_over(&mut properties)?;
    let mut required = vec![json!("type"), json!("title"), json!("body")];
    required.extend(
        item_type
            .required
            .iter()
            .filter(|name| !matches!(name.as_str(), Some("type" | "title" | "body")))
            .cloned(),
    );
    Ok(Value::Object(object(vec![
        ("type", json!("object")),
        ("properties", Value::Object(properties)),
        ("required", Value::Array(required)),
    ])))
}

/// `refineOutputSchemaFor(registry.itemTypes.values())`'s document: a child of each type that
/// is not a container.
pub fn refine_document(item_types: &[Value]) -> Result<Value, String> {
    let branches = item_types
        .iter()
        .map(Composable::of)
        .filter(|item_type| !item_type.container)
        .map(|item_type| refine_branch(&item_type))
        .collect::<Result<Vec<_>, String>>()?;
    let items = if branches.is_empty() {
        json!({
            "type": "object",
            "properties": {
                "type": { "type": "string", "minLength": 1 },
                "title": { "type": "string", "minLength": 1 },
                "body": { "type": "string" },
            },
            "required": ["type", "title"],
        })
    } else {
        json!({ "anyOf": branches })
    };
    Ok(json!({
        "type": "object",
        "properties": { "children": { "type": "array", "minItems": 1, "items": items } },
        "required": ["children"],
    }))
}
