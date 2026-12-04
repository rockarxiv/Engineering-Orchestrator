//! The Rust port of `packages/core/src/itemTypeAuthoring.ts`: the form's fields as a spec
//! shape and back, and the words a refusal about an item type is written in.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. `specFields` from
//! `schemas/specShape.ts` is ported here, reading only what these callers keep.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, number_to_string};
use serde_json::{Map, Value, json};

// recorded-literal: the constant LOCAL_PACK from @eo/core
const LOCAL_PACK: &str = "local";
// recorded-literal: the constant ADDED_FIELD_KEYWORD from @eo/core
const ADDED_FIELD_KEYWORD: &str = "x-eo-added";
/// The names `name in Object.prototype` finds.
const OBJECT_PROTOTYPE_KEYS: [&str; 12] = [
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

/// `${value}` in a template literal.
fn tpl(value: &Js<'_>) -> String {
    value.to_js_string()
}

/// `value.method()` for a string method: the string, or the throw JS gives.
fn string_for(value: &Js<'_>, name: &str, method: &str) -> Result<String, String> {
    if let Some(s) = value.as_string() {
        return Ok(s);
    }
    value.get(method)?;
    Err(format!("TypeError: {name}.{method} is not a function"))
}

fn trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// A key JS orders before the others: an array index, ascending.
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

/// `...value` in an object literal: own enumerable properties, a string's code units.
fn spread_into(object: &mut Map<String, Value>, value: &Js<'_>) {
    match value.kind() {
        Kind::Object(o) => o
            .iter()
            .for_each(|(k, v)| define(object, k.clone(), v.clone())),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, v)| define(object, i.to_string(), v.clone())),
        Kind::String(u) => u.iter().enumerate().for_each(|(i, unit)| {
            let s = String::from_utf16(&[*unit])
                .map_or_else(|_| json!({ "$utf16": [unit] }), Value::String);
            define(object, i.to_string(), s);
        }),
        _ => {}
    }
}

/// `Object.entries(value)`.
fn entries(value: &Js<'_>) -> Result<Map<String, Value>, String> {
    if value.is_nullish() {
        return Err("TypeError: Cannot convert undefined or null to object".into());
    }
    let mut out = Map::new();
    spread_into(&mut out, value);
    Ok(out)
}

/// A `Set`/`Map` marker's elements (a Map's as `[key, value]` pairs).
fn collection<'v>(value: &Js<'v>) -> Option<(&'v [Value], bool)> {
    let o = value.input_json()?.as_object().filter(|o| o.len() == 1)?;
    let (tag, items) = o.iter().next()?;
    (tag == "$set" || tag == "$map").then_some((items.as_array()?.as_slice(), tag == "$map"))
}

/// `for (const each of value)`: arrays, a `Set`'s elements, a `Map`'s pairs, a string's code
/// points.
fn iterate<'v>(value: &Js<'v>, name: &str) -> Result<Vec<Js<'v>>, String> {
    if let Some((items, _)) = collection(value) {
        return Ok(items.iter().map(Js::of).collect());
    }
    match (value.input_json(), value.kind()) {
        (Some(Value::Array(a)), _) => Ok(a.iter().map(Js::of).collect()),
        (_, Kind::String(u)) => Ok(char::decode_utf16(u.iter().copied())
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

fn same_value_zero(a: &Js<'_>, b: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    a.strict_eq(b) || (nan(a) && nan(b))
}

/// `set.has(key)`, for a `Set` or a `Map`.
fn has(set: &Js<'_>, key: &Js<'_>, name: &str) -> Result<bool, String> {
    if let Some((items, map)) = collection(set) {
        return Ok(items.iter().any(|item| {
            let item = Js::of(item);
            let entry = if map { item.get("0").ok() } else { Some(item) };
            entry.is_some_and(|k| same_value_zero(&k, key))
        }));
    }
    set.get("has")?;
    Err(format!("TypeError: {name}.has is not a function"))
}

/// One field of a shape, as `specFields` reads it and these callers keep it.
struct Field {
    name: String,
    kind: Value,
    required: bool,
    added: bool,
}

/// `shape.required.includes(name)`.
fn includes(required: &Js<'_>, name: &str) -> Result<bool, String> {
    match required.kind() {
        Kind::Array(a) => Ok(a.iter().any(|v| Js::of(v).is_str(name))),
        Kind::String(_) => Ok(required.as_string().is_some_and(|s| s.contains(name))),
        _ => {
            required.get("includes")?;
            Err("TypeError: shape.required.includes is not a function".into())
        }
    }
}

/// Port of `specFields` (`packages/core/src/schemas/specShape.ts:205`).
fn spec_fields(shape: &Js<'_>) -> Result<Vec<Field>, String> {
    let properties = entries(&shape.get("properties")?)?;
    let mut fields = Vec::with_capacity(properties.len());
    for (name, property) in &properties {
        let property = Js::of(property);
        // `property.title ?? label.toLowerCase()`: only the read can throw.
        property.get("title")?;
        let kind = property.get("type")?;
        let kind = if kind.is_str("array") {
            Value::from("string list")
        } else {
            kind.to_value()
        };
        let required = includes(&shape.get("required")?, name)?;
        let added = property
            .get(ADDED_FIELD_KEYWORD)?
            .strict_eq(&Js::owned(json!(true)));
        fields.push(Field {
            name: name.clone(),
            kind,
            required,
            added,
        });
    }
    Ok(fields)
}

/// Port of `isPackShipped` (`packages/core/src/itemTypeAuthoring.ts:46`).
pub fn is_pack_shipped(r#type: Value) -> Result<bool, String> {
    Ok(!Js::of(&r#type).get("packSlug")?.is_str(LOCAL_PACK))
}

/// Port of `toSlug` (`packages/core/src/itemTypeAuthoring.ts:86`).
pub fn to_slug(raw: String) -> Result<String, String> {
    let lower = trim(&raw).to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut gap = false;
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            gap = false;
        } else if !gap {
            out.push('_');
            gap = true;
        }
    }
    Ok(out.trim_matches('_').to_owned())
}

/// Port of `fieldNameFor` (`packages/core/src/itemTypeAuthoring.ts:105`).
pub fn field_name_for(raw: String, pack_field_names: Value) -> Result<String, String> {
    let key = Value::String(raw);
    if has(&Js::of(&pack_field_names), &Js::of(&key), "packFieldNames")? {
        return Ok(key.as_str().unwrap_or_default().to_owned());
    }
    to_slug(key.as_str().unwrap_or_default().to_owned())
}

/// Port of `propertyFor` (`packages/core/src/itemTypeAuthoring.ts:121`): `None` where no case
/// of the switch matches and the function returns `undefined`.
fn property_for(kind: &Js<'_>, required: bool) -> Option<Value> {
    let text = || json!({ "type": "string" });
    Some(match kind.as_string()?.as_str() {
        "number" => json!({ "type": "number" }),
        "boolean" => json!({ "type": "boolean" }),
        "string list" if required => {
            json!({ "type": "array", "items": { "type": "string", "minLength": 1 }, "minItems": 1 })
        }
        "string list" => json!({ "type": "array", "items": text() }),
        "string" if required => json!({ "type": "string", "minLength": 1 }),
        "string" => text(),
        _ => return None,
    })
}

/// Port of `specShapeFromFields` (`packages/core/src/itemTypeAuthoring.ts:142`).
pub fn spec_shape_from_fields(fields: Value) -> Result<Value, String> {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for field in iterate(&Js::of(&fields), "fields")? {
        let name = field.get("name")?;
        let property = property_for(&field.get("kind")?, field.get("required")?.truthy());
        define(
            &mut properties,
            tpl(&name),
            property.unwrap_or_else(eo_js::undefined_value),
        );
        if field.get("required")?.truthy() {
            required.push(name.to_value());
        }
    }
    Ok(json!({ "type": "object", "properties": properties, "required": required }))
}

fn drafts(fields: impl Iterator<Item = Field>, required: Option<bool>) -> Value {
    let drafts = fields.map(
        |f| json!({ "name": f.name, "kind": f.kind, "required": required.unwrap_or(f.required) }),
    );
    Value::Array(drafts.collect())
}

/// Port of `specFieldDrafts` (`packages/core/src/itemTypeAuthoring.ts:163`).
pub fn spec_field_drafts(shape: Value) -> Result<Value, String> {
    Ok(drafts(spec_fields(&Js::of(&shape))?.into_iter(), None))
}

/// Port of `itemTypeDraftProblem` (`packages/core/src/itemTypeAuthoring.ts:187`): `null`
/// as a value, since a `Set` argument sends the call down the JSON path.
pub fn item_type_draft_problem(
    draft: Value,
    pack_field_names: Option<Value>,
) -> Result<Value, String> {
    Ok(draft_problem(draft, pack_field_names)?.map_or(Value::Null, Value::String))
}

fn draft_problem(draft: Value, pack_field_names: Option<Value>) -> Result<Option<String>, String> {
    let empty = json!({ "$set": [] });
    let names = Js::opt(pack_field_names.as_ref());
    let names = if names.is_undefined() {
        Js::of(&empty)
    } else {
        names
    };
    let draft = Js::of(&draft);
    let label = string_for(&draft.get("label")?, "draft.label", "trim")?;
    if trim(&label).is_empty() {
        return Ok(Some("A type needs a name — “Case”, say.".into()));
    }
    if trim(&string_for(&draft.get("plural")?, "draft.plural", "trim")?).is_empty() {
        return Ok(Some("A type needs a plural name — “Cases”, say.".into()));
    }
    if to_slug(label.clone())?.is_empty() {
        let label = trim(&label);
        return Ok(Some(format!(
            "“{label}” has no letters or digits in it, so there is no word to file items under."
        )));
    }

    let mut seen: Vec<String> = Vec::new();
    for field in iterate(&draft.get("fields")?, "draft.fields")? {
        let raw = string_for(&field.get("name")?, "field.name", "trim")?;
        if trim(&raw).is_empty() {
            return Ok(Some("Every field needs a name.".into()));
        }
        let name = field_name_for(raw.clone(), names.to_value())?;
        if name.is_empty() {
            let raw = trim(&raw);
            return Ok(Some(format!(
                "“{raw}” has no letters or digits in it, so it cannot be a field name."
            )));
        }
        let raw = Value::String(raw);
        if !has(&names, &Js::of(&raw), "packFieldNames")?
            && OBJECT_PROTOTYPE_KEYS.contains(&name.as_str())
        {
            return Ok(Some(format!(
                "“{name}” is a name every object already has, so EO could not tell a value for it from none. Give the field another name."
            )));
        }
        if seen.contains(&name) {
            return Ok(Some(format!(
                "Two fields are called “{name}”. Each field needs its own name."
            )));
        }
        seen.push(name);
    }
    Ok(None)
}

/// Port of `itemTypeHoldsItemsMessage` (`packages/core/src/itemTypeAuthoring.ts:220`).
pub fn item_type_holds_items_message(r#type: Value, count: f64) -> Result<Option<String>, String> {
    if count <= 0.0 {
        return Ok(None);
    }
    let r#type = Js::of(&r#type);
    let label = tpl(&r#type.get("label")?);
    if count == 1.0 {
        return Ok(Some(format!(
            "“{label}” has 1 item of it. Change its type or delete it before removing the type."
        )));
    }
    let plural = string_for(&r#type.get("plural")?, "type.plural", "toLowerCase")?.to_lowercase();
    let count = number_to_string(count);
    Ok(Some(format!(
        "“{label}” has {count} {plural}. Change their type or delete them before removing the type."
    )))
}

/// `type.label` and `type.packSlug`, read in the order the template names them.
fn label_and_pack(r#type: &Value, pack_first: bool) -> Result<(String, String), String> {
    let r#type = Js::of(r#type);
    let [first, second] = if pack_first {
        ["packSlug", "label"]
    } else {
        ["label", "packSlug"]
    };
    let first = tpl(&r#type.get(first)?);
    let second = tpl(&r#type.get(second)?);
    Ok(if pack_first {
        (second, first)
    } else {
        (first, second)
    })
}

/// Port of `packItemTypeRefusal` (`packages/core/src/itemTypeAuthoring.ts:234`).
pub fn pack_item_type_refusal(r#type: Value) -> Result<String, String> {
    let (label, pack) = label_and_pack(&r#type, true)?;
    Ok(format!(
        "The {pack} pack ships “{label}”, so EO would create it again at the next start. Uninstall the pack to be rid of it."
    ))
}

/// Port of `packItemTypeEditRefusal` (`packages/core/src/itemTypeAuthoring.ts:247`).
pub fn pack_item_type_edit_refusal(r#type: Value) -> Result<String, String> {
    let (label, pack) = label_and_pack(&r#type, false)?;
    Ok(format!(
        "“{label}” comes from the {pack} pack, so whether it holds other items is the pack's. You can rename it and add optional fields of your own."
    ))
}

/// Port of `itemTypeActionOverridesRefusal` (`packages/core/src/itemTypeAuthoring.ts:252`).
pub fn item_type_action_overrides_refusal(r#type: Value) -> Result<String, String> {
    if is_pack_shipped(r#type.clone())? {
        let (label, pack) = label_and_pack(&r#type, false)?;
        return Ok(format!(
            "“{label}” comes from the {pack} pack, so what an action means on it is the pack's. You can rename it and add optional fields of your own."
        ));
    }
    let label = tpl(&Js::of(&r#type).get("label")?);
    Ok(format!(
        "What an action means on “{label}” cannot be changed here."
    ))
}

/// Port of `addedFieldDrafts` (`packages/core/src/itemTypeAuthoring.ts:263`).
pub fn added_field_drafts(shape: Value) -> Result<Value, String> {
    let fields = spec_fields(&Js::of(&shape))?;
    Ok(drafts(fields.into_iter().filter(|f| f.added), Some(false)))
}

fn is_added(property: &Js<'_>) -> Result<bool, String> {
    Ok(property
        .get(ADDED_FIELD_KEYWORD)?
        .strict_eq(&Js::owned(json!(true))))
}

/// Port of `withAddedFields` (`packages/core/src/itemTypeAuthoring.ts:280`).
pub fn with_added_fields(shape: Value, added: Value) -> Result<Value, String> {
    let shape = Js::of(&shape);
    let mut properties = Map::new();
    for (name, property) in entries(&shape.get("properties")?)? {
        if !is_added(&Js::of(&property))? {
            define(&mut properties, name, property);
        }
    }
    for field in iterate(&Js::of(&added), "added")? {
        let name = tpl(&field.get("name")?);
        if properties.contains_key(&name) {
            continue;
        }
        let mut property = Map::new();
        if let Some(own) = property_for(&field.get("kind")?, false) {
            spread_into(&mut property, &Js::of(&own));
        }
        define(&mut property, ADDED_FIELD_KEYWORD.into(), json!(true));
        define(&mut properties, name, Value::Object(property));
    }
    let mut out = Map::new();
    spread_into(&mut out, &shape);
    let required = shape.get("required")?;
    let kept = required.filter("shape.required", |name| {
        Ok(match properties.get(&tpl(name)) {
            Some(property) => !is_added(&Js::of(property))?,
            None => false,
        })
    })?;
    let kept = Value::Array(kept.into_iter().cloned().collect());
    define(&mut out, "properties".into(), Value::Object(properties));
    define(&mut out, "required".into(), kept);
    Ok(Value::Object(out))
}

/// Port of `packItemTypeFieldsProblem` (`packages/core/src/itemTypeAuthoring.ts:311`).
pub fn pack_item_type_fields_problem(
    r#type: Value,
    fields: Value,
) -> Result<Option<String>, String> {
    let list = Js::of(&fields);
    let items = list.array_for("map", "fields")?;
    let mut asked: Vec<(Js<'_>, &Value)> = Vec::with_capacity(items.len());
    for field in items {
        let name = Js::of(field).get("name")?.to_value();
        match asked
            .iter_mut()
            .find(|(k, _)| same_value_zero(k, &Js::of(&name)))
        {
            Some(slot) => slot.1 = field,
            None => asked.push((Js::owned(name), field)),
        }
    }
    let ty = Js::of(&r#type);
    let pack_fields: Vec<Field> = spec_fields(&ty.get("specShape")?)?
        .into_iter()
        .filter(|f| !f.added)
        .collect();
    let taken = |field: &Field| -> Result<Option<String>, String> {
        let label = tpl(&ty.get("label")?);
        let kind = match Js::of(&field.kind).to_js_string().as_str() {
            "string" => "text",
            "number" => "number",
            "boolean" => "yes / no",
            "string list" => "list of text",
            _ => {
                return Err(
                    "TypeError: Cannot read properties of undefined (reading 'toLowerCase')".into(),
                );
            }
        };
        let pack = tpl(&ty.get("packSlug")?);
        Ok(Some(format!(
            "“{label}” already has a field “{}” from the {pack} pack, of kind {kind}. The pack's fields stay as it ships them — give a field of your own another name.",
            field.name
        )))
    };
    for field in &pack_fields {
        let name = Value::String(field.name.clone());
        let named = list.filter("fields", |other| {
            Ok(other.get("name")?.strict_eq(&Js::of(&name)))
        })?;
        if named.len() > 1 {
            return taken(field);
        }
        let Some((_, wanted)) = asked.iter().find(|(k, _)| k.is_str(&field.name)) else {
            let (label, pack) = label_and_pack(&r#type, true)?;
            return Ok(Some(format!(
                "“{}” is the {pack} pack's field on “{label}”, so it cannot be removed. Fields you add sit beside the pack's; they do not replace them.",
                field.name
            )));
        };
        let wanted = Js::of(wanted);
        if !wanted.get("kind")?.strict_eq(&Js::of(&field.kind)) {
            return taken(field);
        }
        if !wanted
            .get("required")?
            .strict_eq(&Js::owned(Value::Bool(field.required)))
        {
            let (label, pack) = label_and_pack(&r#type, false)?;
            let is = if field.required {
                "required"
            } else {
                "optional"
            };
            return Ok(Some(format!(
                "Whether “{}” is required on “{label}” is the {pack} pack's to say, and it is {is}.",
                field.name
            )));
        }
    }
    let required = list.find("fields", |field| {
        let name = field.get("name")?;
        let pack = pack_fields.iter().any(|f| name.is_str(&f.name));
        Ok(!pack && field.get("required")?.truthy())
    })?;
    let Some(required) = required else {
        return Ok(None);
    };
    let name = tpl(&Js::of(required).get("name")?);
    let (label, pack) = label_and_pack(&r#type, false)?;
    Ok(Some(format!(
        "“{name}” cannot be required. A field added to “{label}”, which the {pack} pack ships, is optional, so whatever files one without it — the pack's own template, a plan, a job or a module — keeps working."
    )))
}

/// Port of `fieldHoldsValuesMessage` (`packages/core/src/itemTypeAuthoring.ts:347`).
pub fn field_holds_values_message(
    r#type: Value,
    field: String,
    count: f64,
) -> Result<Option<String>, String> {
    if count <= 0.0 {
        return Ok(None);
    }
    let r#type = Js::of(&r#type);
    let holders = if count == 1.0 {
        let label = string_for(&r#type.get("label")?, "type.label", "toLowerCase")?;
        format!("1 {} holds", label.to_lowercase())
    } else {
        let plural = string_for(&r#type.get("plural")?, "type.plural", "toLowerCase")?;
        format!("{} {} hold", number_to_string(count), plural.to_lowercase())
    };
    let whom = if count == 1.0 { "that item" } else { "them" };
    Ok(Some(format!(
        "{holders} a value for “{field}”. Clear it on {whom} before removing or renaming the field, or changing its kind."
    )))
}

/// Port of `addedFieldCollisions` (`packages/core/src/itemTypeAuthoring.ts:363`).
pub fn added_field_collisions(row: Value, shipped: Value) -> Result<Vec<String>, String> {
    let added: Vec<String> = spec_fields(&Js::of(&row))?
        .into_iter()
        .filter(|f| f.added)
        .map(|f| f.name)
        .collect();
    Ok(spec_fields(&Js::of(&shipped))?
        .into_iter()
        .filter(|f| !f.added && added.contains(&f.name))
        .map(|f| f.name)
        .collect())
}

/// Port of `addedFieldCollisionMessage` (`packages/core/src/itemTypeAuthoring.ts:378`).
pub fn added_field_collision_message(
    r#type: Value,
    field: String,
    r#where: Value,
) -> Result<String, String> {
    let r#where = Js::of(&r#where);
    let holder = if r#where.is_null() {
        "this installation".into()
    } else {
        tpl(&r#where)
    };
    let (label, pack) = label_and_pack(&r#type, true)?;
    Ok(format!(
        "The {pack} pack's “{label}” has a field “{field}”, and {holder} already added a field “{field}” of its own to “{label}”. EO kept the added field and its items' values, and merged nothing from the pack's “{label}”: the pack's field and the added one cannot share a name."
    ))
}

/// Port of `itemTypeOptionLabel` (`packages/core/src/itemTypeAuthoring.ts:399`).
pub fn item_type_option_label(r#type: Value, among: Value) -> Result<Value, String> {
    let ty = Js::of(&r#type);
    let among = Js::of(&among);
    let shared = among.filter("among", |other| {
        let label = other.get("label")?;
        Ok(label.strict_eq(&ty.get("label")?))
    })?;
    if shared.len() > 1 {
        let (label, pack) = label_and_pack(&r#type, false)?;
        return Ok(Value::String(format!("{label} ({pack})")));
    }
    Ok(ty.get("label")?.to_value())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_normalise_like_the_form() {
        assert_eq!(
            to_slug("  Customer name! ".into()).unwrap(),
            "customer_name"
        );
        assert_eq!(to_slug("__".into()).unwrap(), "");
    }

    #[test]
    fn pack_field_names_are_a_set() {
        let set = json!({ "$set": ["customer-name"] });
        assert_eq!(
            field_name_for("customer-name".into(), set.clone()).unwrap(),
            "customer-name"
        );
        assert_eq!(
            field_name_for("Customer Name".into(), set).unwrap(),
            "customer_name"
        );
        assert!(field_name_for("a".into(), json!(["a"])).is_err());
    }

    #[test]
    fn constructor_is_refused_unless_the_pack_owns_it() {
        let draft = json!({ "label": "Case", "plural": "Cases",
            "fields": [{ "name": "constructor", "kind": "string", "required": false }] });
        assert!(
            item_type_draft_problem(draft.clone(), None)
                .unwrap()
                .is_string()
        );
        let own = json!({ "$set": ["constructor"] });
        assert_eq!(
            item_type_draft_problem(draft, Some(own)).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn added_fields_sit_beside_the_pack() {
        let shape = json!({ "type": "object", "properties": { "a": { "type": "string" } }, "required": ["a"] });
        let out = with_added_fields(
            shape,
            json!([{ "name": "b", "kind": "number", "required": true }]),
        )
        .unwrap();
        assert_eq!(
            out["properties"]["b"],
            json!({ "type": "number", "x-eo-added": true })
        );
        assert_eq!(out["required"], json!(["a"]));
    }
}
