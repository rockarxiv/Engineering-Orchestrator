//! The Rust port of `packages/core/src/schemas/outputSchema.ts`: `dialectOf` and
//! `formatIssues`.
//!
//! The `OutputSchema` interface wraps ajv and zod and stays in TypeScript. Values are read
//! with JS semantics (`eo_js`), so a document or an issue list the types never promised
//! throws or prints where the original does.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, gt};
use serde_json::Value;

// recorded-literal: the constant JSON_SCHEMA_DIALECT from @eo/core
const JSON_SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// Port of `dialectOf` (`packages/core/src/schemas/outputSchema.ts:99`).
pub fn dialect_of(document: Value) -> Result<Value, String> {
    let document = Js::of(&document);
    if matches!(document.kind(), Kind::Bool(_)) {
        return Ok(Value::from(JSON_SCHEMA_DIALECT));
    }
    let declared = document.get("$schema")?;
    Ok(if matches!(declared.kind(), Kind::String(_)) {
        declared.to_value()
    } else {
        Value::from(JSON_SCHEMA_DIALECT)
    })
}

/// `list.join(separator)`: each element's `ToString`, nullish ones as empty.
fn join(list: &Js<'_>, expr: &str, separator: &str) -> Result<String, String> {
    Ok(list
        .array_for("join", expr)?
        .iter()
        .map(|v| {
            let v = Js::of(v);
            if v.is_nullish() {
                String::new()
            } else {
                v.to_js_string()
            }
        })
        .collect::<Vec<_>>()
        .join(separator))
}

/// Port of `formatIssues` (`packages/core/src/schemas/outputSchema.ts:314`).
pub fn format_issues(issues: Value) -> Result<String, String> {
    let issues = Js::of(&issues);
    let lines = issues
        .array_for("map", "issues")?
        .iter()
        .map(|issue| {
            let issue = Js::of(issue);
            let path = issue.get("path")?;
            let at = if gt(&path.get("length")?, &Js::owned(Value::from(0))) {
                join(&path, "issue.path", ".")?
            } else {
                "(root)".to_owned()
            };
            Ok(format!("- {at}: {}", issue.get("message")?.to_js_string()))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dialects() {
        assert_eq!(dialect_of(json!(true)).unwrap(), json!(JSON_SCHEMA_DIALECT));
        assert_eq!(
            dialect_of(json!({ "$schema": "http://json-schema.org/draft-07/schema#" })).unwrap(),
            json!("http://json-schema.org/draft-07/schema#")
        );
        assert_eq!(
            dialect_of(json!({ "$schema": 7 })).unwrap(),
            json!(JSON_SCHEMA_DIALECT)
        );
        assert!(dialect_of(Value::Null).is_err());
    }

    #[test]
    fn issues_one_per_line() {
        let issues = json!([
            { "path": ["stories", 0, "title"], "message": "Required" },
            { "path": [], "message": "Expected object" },
            { "path": [null, [1, 2]], "message": 3 },
        ]);
        assert_eq!(
            format_issues(issues).unwrap(),
            "- stories.0.title: Required\n- (root): Expected object\n- .1,2: 3"
        );
        assert_eq!(format_issues(json!([])).unwrap(), "");
        assert!(format_issues(json!("x")).is_err());
        assert!(format_issues(json!([{ "path": "ab", "message": "m" }])).is_err());
    }
}
