//! The Rust port of `packages/core/src/people.ts`: the sentence an inbox row is waiting on, and
//! what to call a person where there is room for one word.
//!
//! A faithful translation: `waitingOn` is read with JS semantics (`eo_js`), so a value the
//! schema never promised throws where the original throws. JS `\s` and `trim` strip the same
//! set of characters, `eo_js::is_js_whitespace`.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace};
use serde_json::Value;

/// `name.trim().split(/\s+/)[0] ?? name`, for a `name` of any JS type.
fn first_name_of(name: &Js<'_>) -> Result<String, String> {
    // `name.trim` throws on nullish, and calling it throws on anything that is not a string.
    name.get("trim")?;
    let Kind::String(_) = name.kind() else {
        return Err("TypeError: name.trim is not a function".into());
    };
    let name = name.as_string().unwrap_or_default();
    let trimmed = name.trim_matches(is_js_whitespace);
    // The first piece of a split always exists, so `?? name` never applies.
    Ok(trimmed
        .split(is_js_whitespace)
        .next()
        .unwrap_or(trimmed)
        .to_owned())
}

/// Port of `waitingOnLabel` (`packages/core/src/people.ts:98`).
pub fn waiting_on_label(waiting_on: Value) -> Result<String, String> {
    let waiting_on = Js::of(&waiting_on);
    if waiting_on.get("who")?.is_str("you") {
        return Ok("Waiting on you".into());
    }
    if waiting_on.get("who")?.is_str("unclaimed") {
        return Ok("Unclaimed".into());
    }
    Ok(format!(
        "Waiting on {}",
        first_name_of(&waiting_on.get("name")?)?
    ))
}

/// Port of `firstName` (`packages/core/src/people.ts:113`).
pub fn first_name(name: String) -> Result<String, String> {
    first_name_of(&Js::owned(Value::String(name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn labels() {
        assert_eq!(
            waiting_on_label(json!({"who": "you"})).unwrap(),
            "Waiting on you"
        );
        assert_eq!(
            waiting_on_label(json!({"who": "unclaimed"})).unwrap(),
            "Unclaimed"
        );
        assert_eq!(
            waiting_on_label(json!({"who": "person", "name": "  Anna\u{3000}Ruiz "})).unwrap(),
            "Waiting on Anna"
        );
        assert!(
            waiting_on_label(json!(null))
                .unwrap_err()
                .contains("reading 'who'")
        );
        assert!(
            waiting_on_label(json!({}))
                .unwrap_err()
                .contains("reading 'trim'")
        );
        assert_eq!(
            waiting_on_label(json!({"name": 3})).unwrap_err(),
            "TypeError: name.trim is not a function"
        );
    }

    #[test]
    fn first_names() {
        assert_eq!(first_name("\u{feff}bom ab".into()).unwrap(), "bom");
        assert_eq!(first_name("tab\tseparated".into()).unwrap(), "tab");
        assert_eq!(first_name(String::new()).unwrap(), "");
        assert_eq!(first_name("   ".into()).unwrap(), "");
    }
}
