//! The answer schema as Codex's strict mode takes it, and the answer read back into the shape
//! the caller asked for (`strictCodexOutputSchema`, `fromStrictCodexAnswer` in
//! `providers/codex.ts`).

use serde_json::{Map, Value, json};

use crate::attachments::js_keys;

const MAP_ENTRY_NAME: &str = "name";
const MAP_ENTRY_VALUE: &str = "value";
const MAX_SCHEMA_DEPTH: usize = 64;

fn is_schema_object(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Object(_)))
}

/// `Object.entries`, in the order JavaScript lists an object's keys.
fn entries(object: &Map<String, Value>) -> Vec<(&String, &Value)> {
    js_keys(object)
        .into_iter()
        .map(|k| (k, &object[k.as_str()]))
        .collect()
}

fn is_map_schema(node: &Map<String, Value>) -> bool {
    if node.get("type") != Some(&json!("object")) {
        return false;
    }
    if let Some(Value::Object(properties)) = node.get("properties")
        && !properties.is_empty()
    {
        return false;
    }
    match node.get("additionalProperties") {
        Some(Value::Bool(true)) => true,
        values => is_schema_object(values),
    }
}

fn map_as_entries(source: &Map<String, Value>) -> Value {
    let said = match source.get("description") {
        Some(Value::String(d)) => format!("{d} "),
        _ => String::new(),
    };
    let mut out = Map::new();
    out.insert("type".into(), json!("array"));
    if let Some(Value::String(title)) = source.get("title") {
        out.insert("title".into(), json!(title));
    }
    out.insert("description".into(), json!(format!("{said}A map, written as a list of its entries: one entry per key, with `{MAP_ENTRY_NAME}` the key and `{MAP_ENTRY_VALUE}` what it maps to. No key twice.")));
    let names = source.get("propertyNames");
    let values = source.get("additionalProperties");
    let mut properties = Map::new();
    properties.insert(
        MAP_ENTRY_NAME.into(),
        if is_schema_object(names) {
            normalize(names.unwrap_or(&Value::Null))
        } else {
            json!({ "type": "string" })
        },
    );
    properties.insert(
        MAP_ENTRY_VALUE.into(),
        if is_schema_object(values) {
            normalize(values.unwrap_or(&Value::Null))
        } else {
            json!({})
        },
    );
    out.insert(
        "items".into(),
        json!({ "type": "object", "properties": properties, "required": [MAP_ENTRY_NAME, MAP_ENTRY_VALUE], "additionalProperties": false }),
    );
    Value::Object(out)
}

fn required_keys(node: &Map<String, Value>) -> Vec<String> {
    match node.get("required") {
        Some(Value::Array(keys)) => keys
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// `normalizeSchemaNode`.
fn normalize(value: &Value) -> Value {
    let source = match value {
        Value::Array(items) => return Value::Array(items.iter().map(normalize).collect()),
        Value::Object(source) => source,
        other => return other.clone(),
    };
    if is_map_schema(source) {
        return map_as_entries(source);
    }
    let mut normalized = Map::new();
    for (key, child) in entries(source) {
        let key = key.as_str();
        if matches!(key, "$schema" | "default" | "propertyNames") {
            continue;
        }
        if matches!(key, "const" | "enum" | "required") {
            normalized.insert(key.into(), child.clone());
            continue;
        }
        if matches!(key, "properties" | "$defs" | "definitions")
            && let Value::Object(table) = child
        {
            let mut out = Map::new();
            for (name, schema) in entries(table) {
                out.insert(name.clone(), normalize(schema));
            }
            normalized.insert(key.into(), Value::Object(out));
            continue;
        }
        let key = if key == "oneOf" { "anyOf" } else { key };
        normalized.insert(key.into(), normalize(child));
    }
    if source.get("type") == Some(&json!("object")) {
        normalized.insert("additionalProperties".into(), json!(false));
        match normalized.get("properties").cloned() {
            Some(Value::Object(properties)) => {
                let required = required_keys(source);
                let mut out = Map::new();
                for (key, child) in entries(&properties) {
                    out.insert(
                        key.clone(),
                        if required.contains(key) {
                            child.clone()
                        } else {
                            nullable(child)
                        },
                    );
                }
                let keys: Vec<Value> = js_keys(&properties).into_iter().map(|k| json!(k)).collect();
                normalized.insert("properties".into(), Value::Object(out));
                normalized.insert("required".into(), Value::Array(keys));
            }
            _ => {
                normalized.insert("required".into(), json!([]));
            }
        }
    }
    Value::Object(normalized)
}

fn nullable(child: &Value) -> Value {
    let Value::Object(node) = child else {
        return child.clone();
    };
    if accepts_null(node) {
        return child.clone();
    }
    if let Some(Value::String(kind)) = node.get("type")
        && matches!(kind.as_str(), "string" | "number" | "integer" | "boolean")
        && !node.contains_key("const")
    {
        let mut out = node.clone();
        out.insert("type".into(), json!([kind, "null"]));
        if let Some(Value::Array(values)) = node.get("enum") {
            let mut values = values.clone();
            values.push(Value::Null);
            out.insert("enum".into(), Value::Array(values));
        }
        return Value::Object(out);
    }
    if let Some(Value::Array(union)) = node.get("anyOf")
        && node
            .keys()
            .all(|k| matches!(k.as_str(), "anyOf" | "description" | "title"))
    {
        let mut out = node.clone();
        let mut union = union.clone();
        union.push(json!({ "type": "null" }));
        out.insert("anyOf".into(), Value::Array(union));
        return Value::Object(out);
    }
    json!({ "anyOf": [child, { "type": "null" }] })
}

fn accepts_null(node: &Map<String, Value>) -> bool {
    let kind = node.get("type");
    if kind == Some(&json!("null"))
        || matches!(kind, Some(Value::Array(kinds)) if kinds.contains(&json!("null")))
    {
        return true;
    }
    if let Some(constant) = node.get("const") {
        return constant.is_null();
    }
    if let Some(Value::Array(values)) = node.get("enum") {
        return values.contains(&Value::Null);
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(branches)) = node.get(key) {
            return branches
                .iter()
                .any(|b| matches!(b, Value::Object(b) if accepts_null(b)));
        }
    }
    kind.is_none()
        && !node.contains_key("$ref")
        && !node.contains_key("allOf")
        && !node.contains_key("not")
}

/// `strictCodexOutputSchema`.
pub fn strict_output_schema(schema: &Value) -> Value {
    normalize(schema)
}

/// `fromStrictCodexAnswer`.
pub fn from_strict_answer(value: &Value, schema: &Value) -> Value {
    read_strict(value, schema, schema, 0)
}

/// `decodeURIComponent`, as much of it as a JSON pointer segment needs; a segment it cannot
/// decode is kept as written (where the TypeScript would have thrown, the answer is unchanged).
fn decode_uri_component(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = segment.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `resolveLocalRef`.
fn resolve_local_ref<'a>(node: &'a Value, root: &'a Value) -> Option<&'a Map<String, Value>> {
    let mut current = node;
    for _ in 0..MAX_SCHEMA_DEPTH {
        let Value::Object(object) = current else {
            return None;
        };
        let Some(Value::String(reference)) = object.get("$ref") else {
            return Some(object);
        };
        let pointer = reference.strip_prefix('#')?;
        let mut target = Some(root);
        for segment in pointer.split('/').filter(|s| !s.is_empty()) {
            let key = decode_uri_component(segment)?
                .replace("~1", "/")
                .replace("~0", "~");
            target = match target {
                Some(Value::Object(o)) => o.get(&key),
                _ => None,
            };
        }
        current = target?;
    }
    None
}

fn read_strict(value: &Value, node: &Value, root: &Value, depth: usize) -> Value {
    if depth > MAX_SCHEMA_DEPTH {
        return value.clone();
    }
    let Some(schema) = resolve_local_ref(node, root) else {
        return value.clone();
    };
    if let Value::Array(items) = value {
        for key in ["anyOf", "oneOf"] {
            if let Some(Value::Array(branches)) = schema.get(key) {
                let resolved: Vec<Option<&Map<String, Value>>> = branches
                    .iter()
                    .map(|b| resolve_local_ref(b, root))
                    .collect();
                let branch = resolved
                    .iter()
                    .flatten()
                    .find(|b| b.get("type") == Some(&json!("array")))
                    .or_else(|| resolved.iter().flatten().find(|b| is_map_schema(b)));
                return match branch {
                    None => value.clone(),
                    Some(branch) => {
                        read_strict(value, &Value::Object((*branch).clone()), root, depth + 1)
                    }
                };
            }
        }
        if is_map_schema(schema) {
            return entries_as_map(items, schema, root, depth);
        }
        let prefix = schema.get("prefixItems");
        let each = schema.get("items");
        return Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    let entry_schema = match (prefix, each) {
                        (Some(Value::Array(prefix)), _) if index < prefix.len() => {
                            Some(&prefix[index])
                        }
                        (_, Some(Value::Array(items))) => items.get(index),
                        (_, items) => items,
                    };
                    match entry_schema {
                        None => entry.clone(),
                        Some(s) => read_strict(entry, s, root, depth + 1),
                    }
                })
                .collect(),
        );
    }
    let Value::Object(object) = value else {
        return value.clone();
    };
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(branches)) = schema.get(key) {
            let branch = branches
                .iter()
                .find(|b| branch_fits(object, b, root, depth));
            return match branch {
                None => value.clone(),
                Some(branch) => read_strict(value, branch, root, depth + 1),
            };
        }
    }
    let Some(Value::Object(properties)) = schema.get("properties") else {
        return value.clone();
    };
    let required = required_keys(schema);
    let mut stripped = Map::new();
    for (key, entry) in entries(object) {
        let Some(property) = properties.get(key.as_str()) else {
            stripped.insert(key.clone(), entry.clone());
            continue;
        };
        if entry.is_null()
            && !required.contains(key)
            && let Some(resolved) = resolve_local_ref(property, root)
            && !accepts_null(resolved)
        {
            continue;
        }
        stripped.insert(key.clone(), read_strict(entry, property, root, depth + 1));
    }
    Value::Object(stripped)
}

fn entries_as_map(
    items: &[Value],
    schema: &Map<String, Value>,
    root: &Value,
    depth: usize,
) -> Value {
    let value_schema = schema.get("additionalProperties");
    let mut folded = Map::new();
    for entry in items {
        let Value::Object(entry) = entry else {
            return Value::Array(items.to_vec());
        };
        if entry.len() != 2 || !entry.contains_key(MAP_ENTRY_VALUE) {
            return Value::Array(items.to_vec());
        }
        let Some(Value::String(name)) = entry.get(MAP_ENTRY_NAME) else {
            return Value::Array(items.to_vec());
        };
        if folded.contains_key(name) {
            return Value::Array(items.to_vec());
        }
        let inner = &entry[MAP_ENTRY_VALUE];
        folded.insert(
            name.clone(),
            match value_schema {
                Some(s @ Value::Object(_)) => read_strict(inner, s, root, depth + 1),
                _ => inner.clone(),
            },
        );
    }
    // `Object.fromEntries`: in the order JavaScript lists the keys it made.
    let mut ordered = Map::new();
    for key in js_keys(&folded) {
        ordered.insert(key.clone(), folded[key.as_str()].clone());
    }
    Value::Object(ordered)
}

fn branch_fits(value: &Map<String, Value>, candidate: &Value, root: &Value, depth: usize) -> bool {
    if depth > MAX_SCHEMA_DEPTH {
        return false;
    }
    let branch = resolve_local_ref(candidate, root);
    if object_branch_fits(value, branch) {
        return true;
    }
    ["anyOf", "oneOf"].iter().any(|key| {
        matches!(branch.and_then(|b| b.get(*key)), Some(Value::Array(nested)) if nested.iter().any(|inner| branch_fits(value, inner, root, depth + 1)))
    })
}

/// `===` on JSON: only a primitive is equal to anything.
fn strictly_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(_) | Value::Array(_), _) | (_, Value::Object(_) | Value::Array(_)) => false,
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

fn object_branch_fits(value: &Map<String, Value>, branch: Option<&Map<String, Value>>) -> bool {
    let Some(branch) = branch else {
        return false;
    };
    let Some(Value::Object(properties)) = branch.get("properties") else {
        return false;
    };
    if !value.keys().all(|k| properties.contains_key(k)) {
        return false;
    }
    let required = required_keys(branch);
    properties.iter().all(|(key, property)| {
        let Value::Object(property) = property else {
            return true;
        };
        let Some(given) = value.get(key) else {
            return !((property.contains_key("const") || property.contains_key("enum"))
                && required.contains(key));
        };
        if let Some(constant) = property.get("const") {
            return strictly_equal(constant, given);
        }
        match property.get("enum") {
            Some(Value::Array(values)) => values.iter().any(|v| strictly_equal(v, given)),
            _ => true,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_a_map_a_list_and_reads_it_back() {
        let schema = json!({ "type": "object", "properties": { "counts": { "type": "object", "additionalProperties": { "type": "integer" } }, "note": { "type": "string" } }, "required": ["counts"] });
        let strict = strict_output_schema(&schema);
        assert_eq!(strict["required"], json!(["counts", "note"]));
        assert_eq!(strict["additionalProperties"], json!(false));
        assert_eq!(
            strict["properties"]["note"]["type"],
            json!(["string", "null"])
        );
        assert_eq!(strict["properties"]["counts"]["type"], json!("array"));
        let answer = json!({ "counts": [{ "name": "a", "value": 1 }, { "name": "b", "value": 2 }], "note": null });
        assert_eq!(
            from_strict_answer(&answer, &schema),
            json!({ "counts": { "a": 1, "b": 2 } })
        );
    }

    #[test]
    fn picks_the_union_branch_that_fits() {
        let schema = json!({ "oneOf": [{ "type": "object", "properties": { "kind": { "const": "a" }, "x": { "type": "string" } }, "required": ["kind"] }, { "type": "object", "properties": { "kind": { "const": "b" }, "y": { "type": "string" } }, "required": ["kind"] }] });
        assert_eq!(
            from_strict_answer(&json!({ "kind": "b", "y": null }), &schema),
            json!({ "kind": "b" })
        );
    }
}
