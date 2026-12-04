//! The Rust port of `packages/core/src/schemas/specShape.ts`: what an item type's structured
//! fields are, as data (KAN-147).
//!
//! A faithful translation: values are read with JS semantics (`eo_js`), spreads and
//! assignments keep JS property order, and `in`, `Object.entries` and `.includes` throw where
//! V8 throws. `specIssues` and `missingSpecFields` are not here: they validate through ajv,
//! which has no faithful Rust equivalent for every dialect a pack author may write
//! (ARCHITECTURE.md §21.6), so they stay TypeScript.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::{Map, Value, json};

const CRITERIA_KEYWORD: &str = "x-eo-criteria";
const CRITERIA_OFFER_KEYWORD: &str = "x-eo-criteria-offer";
const ADDED_FIELD_KEYWORD: &str = "x-eo-added";
const EO_KEYWORDS: [&str; 3] = [
    CRITERIA_KEYWORD,
    CRITERIA_OFFER_KEYWORD,
    ADDED_FIELD_KEYWORD,
];
const SYSTEM_SPEC_FIELDS: [&str; 1] = ["touches"];
const STRUCTURAL_KEYWORDS: [&str; 2] = ["type", "items"];
// ---- JS helpers ----------------------------------------------------------------------------

fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// A property defined on an object, in JS property order.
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

/// `Object.entries(value)`.
fn object_entries(value: &Js<'_>) -> Result<Map<String, Value>, String> {
    if value.is_nullish() {
        return Err("TypeError: Cannot convert undefined or null to object".into());
    }
    Ok(spread(value))
}

/// `key in value`.
fn has_in(value: &Js<'_>, key: &str) -> Result<bool, String> {
    match value.kind() {
        Kind::Object(o) => Ok(o.contains_key(key)),
        Kind::Array(a) => Ok(key == "length" || key.parse::<usize>().is_ok_and(|i| i < a.len())),
        _ => Err(format!(
            "TypeError: Cannot use 'in' operator to search for '{key}' in {}",
            value.to_js_string()
        )),
    }
}

// ---- the readers ---------------------------------------------------------------------------

fn field_label_of(name: &str) -> String {
    let mut words = String::with_capacity(name.len());
    let mut joined = false;
    for c in name.chars() {
        let dash = c == '_' || c == '-';
        if !dash {
            words.push(c);
        } else if !joined {
            words.push(' ');
        }
        joined = dash;
    }
    let words = words.trim_matches(is_js_whitespace);
    let mut chars = words.chars();
    match chars.next() {
        // `charAt(0)` of an astral character is half a pair, which `toUpperCase` leaves be.
        Some(c) if u32::from(c) > 0xFFFF => words.to_owned(),
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Port of `fieldLabel` (`packages/core/src/schemas/specShape.ts:193`).
pub fn field_label(name: String) -> Result<String, String> {
    Ok(field_label_of(&name))
}

/// `shape.required.includes(name)`: an array's members, or a string's substrings.
fn includes(list: &Js<'_>, name: &str) -> Result<bool, String> {
    list.get("includes")?;
    match list.kind() {
        Kind::Array(a) => Ok(a.iter().any(|v| Js::of(v).is_str(name))),
        Kind::String(u) => {
            let n: Vec<u16> = name.encode_utf16().collect();
            Ok(n.is_empty() || u.windows(n.len()).any(|w| w == n.as_slice()))
        }
        _ => Err("TypeError: shape.required.includes is not a function".into()),
    }
}

fn fields_of(shape: &Js<'_>) -> Result<Vec<Value>, String> {
    let mut fields = Vec::new();
    for (name, property) in object_entries(&shape.get("properties")?)? {
        let property = Js::of(&property);
        let label = field_label_of(&name);
        let title = property.get("title")?;
        let phrase = if title.is_nullish() {
            Value::from(label.to_lowercase())
        } else {
            title.to_value()
        };
        let kind = property.get("type")?;
        let kind = if kind.is_str("array") {
            json!("string list")
        } else {
            kind.to_value()
        };
        let required = includes(&shape.get("required")?, &name)?;
        let mut field = Map::new();
        field.insert("name".into(), Value::from(name));
        field.insert("label".into(), Value::from(label));
        field.insert("phrase".into(), phrase);
        field.insert("kind".into(), kind);
        field.insert("required".into(), Value::from(required));
        let values = property.get("enum")?;
        if values.truthy() {
            field.insert("values".into(), values.to_value());
        }
        let description = property.get("description")?;
        if !description.is_undefined() {
            field.insert("description".into(), description.to_value());
        }
        for (key, keyword) in [
            ("criteria", CRITERIA_KEYWORD),
            ("offer", CRITERIA_OFFER_KEYWORD),
            ("added", ADDED_FIELD_KEYWORD),
        ] {
            let flag = property.get(keyword)?;
            field.insert(
                key.into(),
                Value::from(matches!(flag.kind(), Kind::Bool(true))),
            );
        }
        fields.push(Value::Object(field));
    }
    Ok(fields)
}

/// Port of `specFields` (`packages/core/src/schemas/specShape.ts:205`).
pub fn spec_fields(shape: Value) -> Result<Vec<Value>, String> {
    fields_of(&Js::of(&shape))
}

fn field_where(shape: &Value, flag: &str) -> Result<Option<Value>, String> {
    Ok(fields_of(&Js::of(shape))?
        .into_iter()
        .find(|f| f[flag] == Value::Bool(true)))
}

/// Port of `criteriaField` (`packages/core/src/schemas/specShape.ts:224`).
pub fn criteria_field(shape: Value) -> Result<Option<Value>, String> {
    field_where(&shape, "criteria")
}

/// Port of `criteriaOfferField` (`packages/core/src/schemas/specShape.ts:229`).
pub fn criteria_offer_field(shape: Value) -> Result<Option<Value>, String> {
    field_where(&shape, "offer")
}

/// Port of `withoutEoKeywords` (`packages/core/src/schemas/specShape.ts:243`).
pub fn without_eo_keywords(property: Value) -> Result<Value, String> {
    let mut copy = spread(&Js::of(&property));
    for keyword in EO_KEYWORDS {
        copy.shift_remove(keyword);
    }
    Ok(Value::Object(copy))
}

fn owned_part(shape: &Js<'_>, spec: &Js<'_>) -> Result<Map<String, Value>, String> {
    let mut owned = spread(spec);
    let properties = shape.get("properties")?;
    for name in SYSTEM_SPEC_FIELDS {
        if !has_in(&properties, name)? {
            owned.shift_remove(name);
        }
    }
    Ok(owned)
}

/// The names every plain object inherits from `Object.prototype`.
const OBJECT_PROTOTYPE: &[&str] = &[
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

/// `object[name] === undefined`, the prototype included.
fn reads_undefined(object: &Map<String, Value>, name: &str) -> bool {
    match object.get(name) {
        Some(value) => Js::of(value).is_undefined(),
        None => !OBJECT_PROTOTYPE.contains(&name),
    }
}

/// Port of `typeOwnedSpec` (`packages/core/src/schemas/specShape.ts:319`).
pub fn type_owned_spec(shape: Value, spec: Option<Value>) -> Result<Value, String> {
    Ok(Value::Object(owned_part(
        &Js::of(&shape),
        &Js::opt(spec.as_ref()),
    )?))
}

/// Port of `withShapeDefaults` (`packages/core/src/schemas/specShape.ts:341`).
pub fn with_shape_defaults(shape: Value, spec: Value) -> Result<Value, String> {
    let mut filled = spread(&Js::of(&spec));
    for (name, property) in object_entries(&Js::of(&shape).get("properties")?)? {
        let fallback = Js::of(&property).get("default")?.to_value();
        let fallback = Js::owned(fallback);
        if !fallback.is_undefined() && reads_undefined(&filled, &name) {
            define(&mut filled, name, fallback.to_value());
        }
    }
    Ok(Value::Object(filled))
}

/// Port of `narrowEnvelopeField` (`packages/core/src/schemas/specShape.ts:397`).
pub fn narrow_envelope_field(envelope: Value, declared: Value) -> Result<Value, String> {
    let envelope = Js::of(&envelope);
    let mut merged = spread(&envelope);
    for (key, value) in spread(&Js::of(&declared)) {
        define(&mut merged, key, value);
    }
    for keyword in STRUCTURAL_KEYWORDS {
        if has_in(&envelope, keyword)? {
            define(
                &mut merged,
                keyword.into(),
                envelope.get(keyword)?.to_value(),
            );
        } else {
            merged.shift_remove(keyword);
        }
    }
    Ok(Value::Object(merged))
}

// ---- jsonSchemaOutputSchema: ajv's compile ---------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn story() -> Value {
        json!({
            "type": "object",
            "properties": {
                "acceptance_criteria": { "minItems": 1, "type": "array", "items": { "type": "string", "minLength": 1 }, "title": "at least one", "x-eo-criteria": true },
                "expected": { "type": "string", "minLength": 1, "x-eo-criteria-offer": true },
                "seats": { "type": "integer", "minimum": 0 },
                "tags": { "type": "array", "uniqueItems": true, "items": { "type": "string" } },
            },
            "required": ["acceptance_criteria", "expected"],
        })
    }

    #[test]
    fn labels_and_fields() {
        assert_eq!(
            field_label("steps_to-reproduce".into()).unwrap(),
            "Steps to reproduce"
        );
        assert_eq!(field_label(" __ ".into()).unwrap(), "");
        let fields = spec_fields(story()).unwrap();
        assert_eq!(fields[0]["phrase"], json!("at least one"));
        assert_eq!(fields[0]["kind"], json!("string list"));
        assert_eq!(fields[1]["required"], json!(true));
        assert_eq!(
            criteria_offer_field(story()).unwrap().unwrap()["name"],
            json!("expected")
        );
        assert!(spec_fields(json!({})).is_err());
        assert!(spec_fields(json!({ "properties": { "a": {} }, "required": 3 })).is_err());
    }

    #[test]
    fn owned_defaults_and_envelopes() {
        assert_eq!(
            type_owned_spec(story(), Some(json!({ "touches": ["a"], "x": 1 }))).unwrap(),
            json!({ "x": 1 })
        );
        assert!(type_owned_spec(json!({}), None).is_err());
        let shape =
            json!({ "properties": { "a": { "default": [] }, "toString": { "default": 1 } } });
        assert_eq!(
            with_shape_defaults(shape, json!({ "b": 1 })).unwrap(),
            json!({ "b": 1, "a": [] })
        );
        assert_eq!(
            narrow_envelope_field(
                json!({ "type": "string", "minLength": 1 }),
                json!({ "type": "number", "items": {}, "description": "d" })
            )
            .unwrap(),
            json!({ "type": "string", "minLength": 1, "description": "d" })
        );
        assert!(narrow_envelope_field(json!("x"), json!({})).is_err());
        assert_eq!(
            without_eo_keywords(json!({ "type": "string", "x-eo-added": true })).unwrap(),
            json!({ "type": "string" })
        );
    }
}
