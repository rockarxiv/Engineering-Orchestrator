//! A module scenario chat's result judged by the core (`rust/eo-core/src/core/roles/
//! scenario_output.rs`, rust/W8.md LF-1) as `registry.validateActionResult` judges it in the
//! TypeScript (`ported-scenario-output.json`, recorded by
//! apps/desktop/src/main/shell/ported.scenarioOutput.test.ts): what it accepts, and what it refuses
//! in zod's issues and words, byte for byte.

use eo_shell::core::output_schemas;
use serde_json::Value;

use super::common;

#[test]
fn a_scenario_chats_result_is_judged_as_the_typescript_judges_it() {
    let recorded = common::fixture("ported-scenario-output.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 40, "{} cases", cases.len());
    for case in cases {
        let what = case["what"].as_str().expect("what");
        let answer = output_schemas::validate_scenario_result(&case["raw"])
            .unwrap_or_else(|thrown| panic!("{what}: {thrown}"))
            .unwrap_or_else(|| panic!("{what}: handed to Node"));
        assert_eq!(answer, case["answer"], "{what}");
        // And `roles::scenario`'s reading agrees: what passes is what the chat posts.
        if case["answer"]["ok"] == Value::Bool(true) {
            assert_eq!(
                eo_shell::core::roles::scenario_output::scenario_output(&case["answer"]["value"]),
                Some(case["answer"]["value"].clone()),
                "{what}: read again"
            );
        }
    }
}
