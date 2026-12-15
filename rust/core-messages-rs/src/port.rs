//! The Rust port of `packages/core/src/messages.ts`: how a message's handling is said.
//!
//! The `switch`es have no `default`, so a value outside the union falls out of them as
//! `undefined`, which is what these return for it.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, undefined_value};
use serde_json::{Value, json};

fn handled_by(by: &Js<'_>, to_the_person: bool) -> Result<Option<&'static str>, String> {
    let kind = by.get("kind")?;
    Ok(if kind.is_str("person") {
        Some(if to_the_person { "you" } else { "the person" })
    } else if kind.is_str("assistant") {
        Some("the assistant")
    } else if kind.is_str("mcp_client") {
        Some("an outside MCP client")
    } else {
        None
    })
}

/// Port of `handledByWords` (`packages/core/src/messages.ts:48`).
pub fn handled_by_words(by: Value, to_the_person: Option<bool>) -> Result<Value, String> {
    Ok(handled_by(&Js::of(&by), to_the_person.unwrap_or(false))?
        .map_or_else(undefined_value, Value::from))
}

/// Code units as a JSON string: one holding a lone surrogate as its marker.
fn utf16_value(units: &[u16]) -> Value {
    match String::from_utf16(units) {
        Ok(s) => Value::String(s),
        Err(_) => json!({ "$utf16": units }),
    }
}

/// `` `${value}` `` as code units.
fn units_of(value: &Js<'_>) -> Vec<u16> {
    match value.kind() {
        Kind::String(u) => u,
        _ => value.to_js_string().encode_utf16().collect(),
    }
}

/// Port of `messageHandledWords` (`packages/core/src/messages.ts:98`).
pub fn message_handled_words(message: Value, to_the_person: Option<bool>) -> Result<Value, String> {
    let message = Js::of(&message);
    let how = message.get("handledHow")?;
    if how.is_null() {
        return Ok(Value::Null);
    }
    if how.is_str("resolved") {
        return Ok(json!("Resolved by EO"));
    }
    if !how.is_str("answered") && !how.is_str("dismissed") {
        return Ok(undefined_value());
    }
    let mut words: Vec<u16> = if how.is_str("answered") {
        let answer = message.get("answer")?;
        let mut words: Vec<u16> = "Answered ".encode_utf16().collect();
        if !answer.is_nullish() {
            words.extend(units_of(&answer));
        }
        let ws = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(is_js_whitespace);
        let end = words.iter().rposition(|u| !ws(u)).map_or(0, |e| e + 1);
        words.truncate(end);
        words
    } else {
        "Dismissed".encode_utf16().collect()
    };
    let by = message.get("handledBy")?;
    if !by.is_null() {
        let who = handled_by(&by, to_the_person.unwrap_or(false))?;
        let who = who.map_or_else(|| "undefined".to_owned(), str::to_owned);
        words.extend(format!(" · by {who}").encode_utf16());
    }
    Ok(utf16_value(&words))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_handled_it() {
        assert_eq!(
            handled_by_words(json!({ "kind": "person" }), Some(true)).unwrap(),
            json!("you")
        );
        assert_eq!(
            handled_by_words(json!({ "kind": "person" }), None).unwrap(),
            json!("the person")
        );
        assert_eq!(
            handled_by_words(json!({ "kind": "x" }), None).unwrap(),
            undefined_value()
        );
        assert!(handled_by_words(Value::Null, None).is_err());
    }

    #[test]
    fn how_it_ended() {
        let words = |m: Value| message_handled_words(m, Some(true)).unwrap();
        assert_eq!(words(json!({ "handledHow": null })), Value::Null);
        assert_eq!(
            words(json!({ "handledHow": "resolved" })),
            json!("Resolved by EO")
        );
        assert_eq!(
            words(
                json!({ "handledHow": "answered", "answer": "Go  ", "handledBy": { "kind": "assistant", "agentId": "a" } })
            ),
            json!("Answered Go · by the assistant")
        );
        assert_eq!(
            words(json!({ "handledHow": "answered", "answer": null, "handledBy": null })),
            json!("Answered")
        );
        assert_eq!(
            words(json!({ "handledHow": "dismissed", "handledBy": { "kind": "person" } })),
            json!("Dismissed · by you")
        );
        assert_eq!(
            words(json!({ "handledHow": "dismissed", "handledBy": { "kind": "?" } })),
            json!("Dismissed · by undefined")
        );
        assert!(message_handled_words(json!({ "handledHow": "dismissed" }), None).is_err());
        assert_eq!(words(json!({})), undefined_value());
    }
}
