//! The Rust port of `packages/core/src/webhook.ts`: the parts of a webhook both ends agree on.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. Objects this port builds keep
//! JS property order (integer keys first), and `JSON.stringify` is written out by hand.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, number_to_string};
use serde_json::{Map, Value, json};

// recorded-literal: the constant WEBHOOK_PATH_PREFIX from @eo/core
const WEBHOOK_PATH_PREFIX: &str = "/webhooks/";
// recorded-literal: the constant WEBHOOK_TEST_MARKER from @eo/core
const WEBHOOK_TEST_MARKER: &str = "eo_test_event";

/// Port of `webhookPath` (`packages/core/src/webhook.ts:43`).
pub fn webhook_path(path: String) -> Result<String, String> {
    Ok(format!("{WEBHOOK_PATH_PREFIX}{path}"))
}

/// Port of `webhookSigningString` (`packages/core/src/webhook.ts:102`).
pub fn webhook_signing_string(timestamp: f64, raw_body: String) -> Result<String, String> {
    Ok(format!("{}.{raw_body}", number_to_string(timestamp)))
}

/// Port of `describeJobEventOutcome` (`packages/core/src/webhook.ts:282`).
pub fn describe_job_event_outcome(outcome: Value) -> Result<Value, String> {
    let label = match Js::of(&outcome).as_string().as_deref() {
        Some("created") => "Created",
        Some("deduplicated") => "Deduplicated",
        Some("rejected_signature") => "Bad signature",
        Some("rejected_replay") => "Outside the time window",
        Some("malformed") => "Unreadable",
        Some("over_cap") => "Over cap",
        Some("held") => "Waiting",
        Some("refused") => "Refused by the pipeline",
        _ => return Ok(eo_js::undefined_value()),
    };
    Ok(Value::from(label))
}

fn is_pointer(pointer: &str) -> bool {
    pointer.is_empty() || pointer.starts_with('/')
}

/// Port of `isJsonPointer` (`packages/core/src/webhook.ts:304`).
pub fn is_json_pointer(pointer: String) -> Result<bool, String> {
    Ok(is_pointer(&pointer))
}

/// The tokens of a `/`-led pointer, `~1` unescaped before `~0`.
fn tokens(pointer: &str) -> Vec<String> {
    pointer[1..]
        .split('/')
        .map(|raw| raw.replace("~1", "/").replace("~0", "~"))
        .collect()
}

/// `/^(0|[1-9][0-9]*)$/.test(token)`.
fn is_index(token: &str) -> bool {
    token == "0"
        || (token.starts_with(|c: char| ('1'..='9').contains(&c))
            && token.bytes().all(|b| b.is_ascii_digit()))
}

/// Port of `resolveJsonPointer` (`packages/core/src/webhook.ts:321`).
pub fn resolve_json_pointer(document: Value, pointer: String) -> Result<Value, String> {
    if !is_pointer(&pointer) {
        return Ok(eo_js::undefined_value());
    }
    if pointer.is_empty() {
        return Ok(document);
    }
    let undefined = eo_js::undefined_value();
    let mut current: &Value = &document;
    for token in tokens(&pointer) {
        let is_object = matches!(Js::of(current).kind(), Kind::Object(_));
        current = match current {
            Value::Array(a) => {
                // A leading zero is not a number the standard admits, so `/00` is
                // nothing rather than the first element.
                if !is_index(&token) {
                    return Ok(undefined);
                }
                match token.parse::<usize>().ok().and_then(|i| a.get(i)) {
                    Some(v) => v,
                    None => &undefined,
                }
            }
            Value::Object(o) if is_object => match o.get(&token) {
                Some(v) => v,
                None => return Ok(undefined),
            },
            _ => return Ok(undefined),
        };
    }
    Ok(current.clone())
}

/// Port of `webhookFieldText` (`packages/core/src/webhook.ts:357`).
pub fn webhook_field_text(value: Value) -> Result<Value, String> {
    let v = Js::of(&value);
    Ok(match v.kind() {
        Kind::Undefined | Kind::Null => Value::Null,
        Kind::String(_) => value,
        Kind::Number(n) => Value::from(number_to_string(n)),
        Kind::Bool(b) => Value::from(b.to_string()),
        Kind::Array(_) | Kind::Object(_) => {
            let mut out = String::new();
            write_json(&v, &mut out);
            Value::from(out)
        }
    })
}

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

/// `{ ...value }` and `Object.entries(value)`: own enumerable properties, a string's code
/// units, nothing of a primitive.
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
            .map(|(i, unit)| {
                let s = String::from_utf16(&[*unit])
                    .map_or_else(|_| json!({ "$utf16": [unit] }), Value::String);
                (i.to_string(), s)
            })
            .collect(),
        _ => Map::new(),
    }
}

/// A key JS orders before the others: an array index, ascending.
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// `object[key] = value` on a plain object, keeping JS property order. `false` where the
/// write went to the prototype instead (`__proto__` with no own property of that name).
fn js_set(object: &mut Map<String, Value>, key: &str, value: Value) -> bool {
    if let Some(slot) = object.get_mut(key) {
        *slot = value;
        return true;
    }
    if key == "__proto__" {
        return false;
    }
    let at = array_index(key).map_or(object.len(), |n| {
        object
            .keys()
            .take_while(|k| array_index(k).is_some_and(|m| m < n))
            .count()
    });
    object.shift_insert(at, key.to_string(), value);
    true
}

fn with_pointer(document: &Js<'_>, pointer: &Js<'_>, value: Value) -> Result<Value, String> {
    let pointer = match pointer.kind() {
        Kind::String(_) => pointer.to_js_string(),
        Kind::Undefined | Kind::Null => {
            pointer.get("startsWith")?;
            return Err("TypeError: pointer.startsWith is not a function".into());
        }
        _ => return Err("TypeError: pointer.startsWith is not a function".into()),
    };
    if !pointer.starts_with('/') {
        return Ok(document.to_value());
    }
    let tokens = tokens(&pointer);
    let mut root = entries(document);
    let mut current = &mut root;
    let mut value = Some(value);
    for (index, token) in tokens.iter().enumerate() {
        if index == tokens.len() - 1 {
            js_set(current, token, value.take().unwrap_or(Value::Null));
            break;
        }
        // Copied rather than written through, and replaced outright where what is there
        // is not something a pointer can descend into.
        let child = match current.get(token).map(Js::of) {
            Some(next) if matches!(next.kind(), Kind::Object(_)) => entries(&next),
            _ => Map::new(),
        };
        if !js_set(current, token, Value::Object(child)) {
            // The child became the prototype: nothing more lands in an own property.
            break;
        }
        current = match current.get_mut(token.as_str()) {
            Some(Value::Object(o)) => o,
            // INFALLIBLE: the object was set under this key on the line above.
            _ => break,
        };
    }
    Ok(Value::Object(root))
}

/// Port of `withJsonPointer` (`packages/core/src/webhook.ts:387`).
pub fn with_json_pointer(document: Value, pointer: String, value: Value) -> Result<Value, String> {
    let pointer = Value::String(pointer);
    with_pointer(&Js::of(&document), &Js::of(&pointer), value)
}

/// `value ?? ""`.
fn or_empty(value: Js<'_>) -> Value {
    if value.is_nullish() {
        Value::from("")
    } else {
        value.to_value()
    }
}

/// Port of `sampleWebhookPayload` (`packages/core/src/webhook.ts:438`).
pub fn sample_webhook_payload(mapping: Value, nonce: String) -> Result<Value, String> {
    let mapping = Js::of(&mapping);
    let mut payload = json!({ WEBHOOK_TEST_MARKER: true, "id": nonce });
    let title = or_empty(mapping.get("title")?);
    payload = with_pointer(
        &Js::of(&payload),
        &Js::of(&title),
        json!("Test event from EO"),
    )?;
    let body = or_empty(mapping.get("body")?);
    let text = format!("EO sent this to check the webhook for this job. Its id is {nonce}.");
    payload = with_pointer(&Js::of(&payload), &Js::of(&body), json!(text))?;
    let spec = mapping.get("spec")?;
    if spec.is_nullish() {
        return Err("TypeError: Cannot convert undefined or null to object".into());
    }
    for (field, pointer) in entries(&spec) {
        let text = format!("Test value for {field}");
        payload = with_pointer(&Js::of(&payload), &Js::of(&pointer), json!(text))?;
    }
    // The key last, so that a mapping pointing two fields at one place
    // still leaves the door something to deduplicate on.
    let key = or_empty(mapping.get("eventKey")?);
    with_pointer(&Js::of(&payload), &Js::of(&key), json!(nonce))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointers_resolve_as_rfc_6901() {
        let doc = json!({ "a/b": 1, "c~d": 2, "items": [10, 20], "n": null });
        assert_eq!(
            resolve_json_pointer(doc.clone(), "/a~1b".into()).unwrap(),
            json!(1)
        );
        assert_eq!(
            resolve_json_pointer(doc.clone(), "/c~0d".into()).unwrap(),
            json!(2)
        );
        assert_eq!(
            resolve_json_pointer(doc.clone(), "/items/1".into()).unwrap(),
            json!(20)
        );
        assert!(
            Js::of(&resolve_json_pointer(doc.clone(), "/items/01".into()).unwrap()).is_undefined()
        );
        assert!(Js::of(&resolve_json_pointer(doc.clone(), "x".into()).unwrap()).is_undefined());
        assert_eq!(
            resolve_json_pointer(doc.clone(), String::new()).unwrap(),
            doc
        );
    }

    #[test]
    fn writes_keep_js_order() {
        let out = with_json_pointer(json!({ "b": 1 }), "/2/x".into(), json!(true)).unwrap();
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            r#"{"2":{"x":true},"b":1}"#
        );
        let out = with_json_pointer(json!({}), "/__proto__/x".into(), json!(1)).unwrap();
        assert_eq!(out, json!({}));
        assert_eq!(
            with_json_pointer(json!(3), "a".into(), json!(1)).unwrap(),
            json!(3)
        );
    }

    #[test]
    fn field_text_and_stringify() {
        assert_eq!(webhook_field_text(json!(null)).unwrap(), Value::Null);
        assert_eq!(webhook_field_text(json!(1.5)).unwrap(), json!("1.5"));
        assert_eq!(
            webhook_field_text(
                json!({ "a": [1, { "$undefined": true }], "u": { "$undefined": true } })
            )
            .unwrap(),
            json!(r#"{"a":[1,null]}"#)
        );
        assert_eq!(webhook_signing_string(1e21, "b".into()).unwrap(), "1e+21.b");
    }

    #[test]
    fn sample_needs_a_spec() {
        assert!(sample_webhook_payload(json!({}), "n".into()).is_err());
        assert!(sample_webhook_payload(json!(null), "n".into()).is_err());
        let out =
            sample_webhook_payload(json!({ "eventKey": "/k", "spec": {} }), "n".into()).unwrap();
        assert_eq!(out, json!({ "eo_test_event": true, "id": "n", "k": "n" }));
    }
}
