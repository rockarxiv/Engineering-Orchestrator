//! The Rust port of `packages/core/src/debug.ts`: which window and which recorded rows are
//! debug mode's.

#![forbid(unsafe_code)]

use serde_json::Value;

/// The `LEARNING_REVIEW_ACTIVITY_EVENTS` map, in its declaration order.
const LEARNING_REVIEW_ACTIVITY_EVENTS: [(&str, &str); 3] = [
    ("tool_call", "learning_review_tool_call"),
    ("tool_result", "learning_review_tool_result"),
    ("output", "learning_review_output"),
];

/// The marker in the URL's query that makes a window the debug window.
const DEBUG_WINDOW_SEARCH: &str = "window=debug";

/// Port of `learningReviewActivityKind` (`packages/core/src/debug.ts:46`).
pub fn learning_review_activity_kind(r#type: String) -> Result<Option<Value>, String> {
    for (kind, recorded_as) in LEARNING_REVIEW_ACTIVITY_EVENTS {
        if recorded_as == r#type {
            return Ok(Some(Value::from(kind)));
        }
    }
    Ok(None)
}

/// Port of `isDebugWindowSearch` (`packages/core/src/debug.ts:64`).
pub fn is_debug_window_search(search: String) -> Result<bool, String> {
    // `search.replace(/^\?/, "")` removes one leading `?` only.
    let rest = search.strip_prefix('?').unwrap_or(&search);
    Ok(rest.split('&').any(|part| part == DEBUG_WINDOW_SEARCH))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_map_back_from_recorded_types() {
        assert_eq!(
            learning_review_activity_kind("learning_review_output".into()).unwrap(),
            Some(Value::from("output"))
        );
        assert_eq!(
            learning_review_activity_kind("output".into()).unwrap(),
            None
        );
    }

    #[test]
    fn debug_window_search_reads_query_parts() {
        assert!(is_debug_window_search("?window=debug".into()).unwrap());
        assert!(is_debug_window_search("a=1&window=debug".into()).unwrap());
        assert!(!is_debug_window_search("??window=debug".into()).unwrap());
        assert!(!is_debug_window_search("?window=debugx".into()).unwrap());
    }
}
