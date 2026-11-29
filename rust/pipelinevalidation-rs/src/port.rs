//! The Rust port of `packages/engine/src/pipelineValidation.ts`: `hasBlockingProblem` only.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::Js;
use serde_json::Value;

/// Port of `hasBlockingProblem` (`packages/engine/src/pipelineValidation.ts:1415`).
pub fn has_blocking_problem(problems: Value) -> Result<bool, String> {
    Js::of(&problems).some("problems", |problem| {
        Ok(problem.get("severity")?.is_str("error"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_error_blocks() {
        let problems = json!([{ "severity": "warning" }, { "severity": "error" }]);
        assert!(has_blocking_problem(problems).unwrap());
    }

    #[test]
    fn warnings_and_odd_values_do_not_block() {
        assert!(!has_blocking_problem(json!([{ "severity": "warning" }, "x", 0, []])).unwrap());
        assert!(!has_blocking_problem(json!([])).unwrap());
    }

    #[test]
    fn malformed_input_throws_as_js_does() {
        assert_eq!(
            has_blocking_problem(json!([null])).unwrap_err(),
            "TypeError: Cannot read properties of null (reading 'severity')"
        );
        assert_eq!(
            has_blocking_problem(json!(0)).unwrap_err(),
            "TypeError: problems.some is not a function"
        );
        assert!(has_blocking_problem(Value::Null).is_err());
    }
}
