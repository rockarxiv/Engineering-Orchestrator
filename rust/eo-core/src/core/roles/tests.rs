//! What the recording cannot show: the schemas' edges one by one, and the JavaScript the roles'
//! text is held to.

use serde_json::json;

use super::outputs::{
    Interpreted, clarify_understanding, implement_handoff, interpreted, respond_message,
};
use super::prompts::prompt_hash;
use super::template;
use crate::core::trials::on_behalf::without_on_your_behalf_note;

#[test]
fn the_implement_schema_fills_its_defaults_and_holds_what_is_present() {
    let good = json!({ "branch": "b", "summary": "", "handoff": "h" });
    assert_eq!(implement_handoff(&good).as_deref(), Some("h"));
    for bad in [
        json!({ "branch": "", "summary": "", "handoff": "h" }),
        json!({ "branch": "b", "handoff": "h" }),
        json!({ "branch": "b", "summary": "", "handoff": "h", "files_changed": null }),
        json!({ "branch": "b", "summary": "", "handoff": "h", "tests_run": "yes" }),
        json!({ "branch": "b", "summary": "", "handoff": "h", "memoryUsed": [1] }),
        json!({ "branch": "b", "summary": "", "handoff": "h", "replies": [{ "comment_id": "", "reply": "r" }] }),
        json!([]),
        json!(null),
    ] {
        assert_eq!(implement_handoff(&bad), None, "{bad}");
    }
}

#[test]
fn the_small_schemas_take_a_filled_string_and_nothing_else() {
    assert_eq!(
        clarify_understanding(&json!({ "ready": true, "understanding": "u" })).as_deref(),
        Some("u")
    );
    assert_eq!(
        clarify_understanding(&json!({ "ready": "true", "understanding": "u" })),
        None
    );
    assert_eq!(
        respond_message(&json!({ "message": "m", "extra": 1 })).as_deref(),
        Some("m")
    );
    assert_eq!(respond_message(&json!({ "message": "" })), None);
    assert_eq!(
        interpreted(&json!({ "status": "answered", "answer": "a" })),
        Some(Interpreted::Answered {
            answer: "a".into(),
            note: None
        })
    );
    assert_eq!(
        interpreted(&json!({ "status": "answered", "answer": "a", "note": null })),
        None
    );
    assert_eq!(
        interpreted(&json!({ "status": "acted", "summary": "s" })),
        None
    );
    assert_eq!(interpreted(&json!({ "status": "other" })), None);
}

#[test]
fn the_text_is_javascripts() {
    // `"".trim()` of the instructions, then SHA-256.
    assert_eq!(prompt_hash("  \u{FEFF}\n"), prompt_hash(""));
    assert_eq!(
        prompt_hash(""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(template(Some(&json!(1.5))), "1.5");
    assert_eq!(template(Some(&json!([1, null, "a"]))), "1,,a");
    assert_eq!(template(None), "undefined");
    assert_eq!(
        without_on_your_behalf_note(
            "Yes.\n\n_On your behalf, trial: the assistant answered this._"
        ),
        "Yes."
    );
    assert_eq!(without_on_your_behalf_note("plain"), "plain");
}

#[test]
fn a_spec_shape_keyword_ajv_knows_and_this_does_not_is_refused_rather_than_skipped() {
    use super::spec_issues::spec_issues;
    let shape = json!({ "type": "object", "properties": { "a": { "type": "string", "pattern": "^y" } }, "required": [] });
    assert!(spec_issues(&shape, Some(&json!({ "a": "x" }))).is_err());
    // Annotations, and keywords Ajv does not know, are ignored as `strict: false` ignores them.
    let shape = json!({ "type": "object", "properties": { "a": { "type": "string", "title": "A", "x-eo-added": true, "default": "" } }, "required": [] });
    assert_eq!(
        spec_issues(&shape, Some(&json!({ "a": "x" }))).ok(),
        Some(vec![])
    );
}
