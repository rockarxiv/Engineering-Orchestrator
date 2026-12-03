//! The core's half of `routeLimit.notes` (rust/W8.md R3) against what the TypeScript made of the
//! same answers (`ported-route-limit-notes.json`, recorded by
//! apps/desktop/src/main/shell/ported.routeLimitNotes.test.ts): of each installed pack's paragraph
//! as it said it, the lines that go into a route limit's hold and the warnings for the ones that
//! failed.

use eo_shell::core::supervisor::route_limits::route_limit_note_lines;
use serde_json::json;

use super::common;

#[test]
fn the_lines_and_warnings_of_a_route_limits_hold_are_the_typescripts() {
    let recorded = common::fixture("ported-route-limit-notes.json");
    let cases = recorded.as_array().expect("cases");
    assert!(cases.len() > 10, "{} cases", cases.len());
    for case in cases {
        let (lines, warnings) = route_limit_note_lines(&case["answers"]);
        assert_eq!(json!(lines), case["lines"], "{case}");
        assert_eq!(json!(warnings), case["warnings"], "{case}");
    }
}
