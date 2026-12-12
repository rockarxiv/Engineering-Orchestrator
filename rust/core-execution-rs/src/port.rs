//! The Rust port of `packages/core/src/execution.ts`: reading a persisted run result.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::Value;

/// Port of `parsedResultOf` (`packages/core/src/execution.ts:48`): the parsed half of a
/// persisted run result, tolerating rows written before A-02.
pub fn parsed_result_of(result: Value) -> Result<Value, String> {
    let js = Js::of(&result);
    if js.is_null() {
        return Ok(Value::Null);
    }
    // `"parsed" in result`: an array has no such own key; a primitive throws.
    match js.kind() {
        Kind::Object(o) => Ok(match o.get("parsed") {
            Some(parsed) => parsed.clone(),
            None => result.clone(),
        }),
        Kind::Array(_) => Ok(result.clone()),
        _ => Err(format!(
            "TypeError: Cannot use 'in' operator to search for 'parsed' in {}",
            js.to_js_string()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_the_parsed_half() {
        assert_eq!(
            parsed_result_of(json!({ "raw": 1, "parsed": { "a": 2 } })).unwrap(),
            json!({ "a": 2 })
        );
        assert_eq!(
            parsed_result_of(json!({ "a": 1 })).unwrap(),
            json!({ "a": 1 })
        );
        assert_eq!(
            parsed_result_of(json!({ "parsed": { "$undefined": true } })).unwrap(),
            json!({ "$undefined": true })
        );
        assert_eq!(parsed_result_of(Value::Null).unwrap(), Value::Null);
        assert_eq!(parsed_result_of(json!([1])).unwrap(), json!([1]));
        assert_eq!(
            parsed_result_of(json!("x")).unwrap_err(),
            "TypeError: Cannot use 'in' operator to search for 'parsed' in x"
        );
        assert!(parsed_result_of(Js::UNDEFINED.to_value()).is_err());
    }
}
