//! The core's JSON Schema judge (rust/eo-core/src/core/output_schemas/ajv, W8 LD-3) against what
//! `jsonSchemaOutputSchema` answers, recorded by
//! `apps/desktop/src/main/shell/ported.ajvJudge.test.ts`: every document the gallery's packs and
//! the developer pack carry, a few answer documents, and a case for each keyword ajv gives code to
//! and each way it refuses a document.
//!
//! Each document must compile here as it did there, or throw ajv's sentence; and each value held
//! to one must come back with the same issues in the same order. A case the recorder marks `node`
//! is one the judge must not answer: it says `Unknown`, and whoever asked hands the call on. A
//! case the recorder made at random (`generated`) may be one too. A value `parse` throws on (a
//! reference that comes back to the same value fills ajv's stack) must throw the same here. A
//! `pattern` the backtracking matcher runs must settle each value it is held to, unless the case
//! was made at random.

use eo_shell::core::output_schemas::ajv::{self, Compiled};
use serde_json::json;

use super::common;

#[test]
fn the_judge_reads_a_document_as_ajv_does() {
    let cases = common::fixture("ported-ajv-judge.json");
    let cases = cases.as_array().expect("a list of cases");
    assert!(cases.len() > 100, "the recording holds every case");
    // Every difference, not the first: the judge is one reading, and a fix is seen whole.
    let mut wrong: Vec<String> = Vec::new();
    for case in cases {
        let what = case["what"].as_str().expect("a name");
        let document = &case["document"];
        let compiled = ajv::compile(document);
        // Made at random: left to the backend is allowed.
        if case.get("generated").is_some() && matches!(compiled, Compiled::Unknown(_)) {
            continue;
        }
        if case.get("node").is_some() {
            if !matches!(compiled, Compiled::Unknown(_)) {
                wrong.push(format!(
                    "{what}: answered {compiled:?} for a document it does not read"
                ));
            }
            continue;
        }
        if let Some(thrown) = case.get("thrown") {
            let thrown = Compiled::Throws(thrown.as_str().expect("a message").to_owned());
            if compiled != thrown {
                wrong.push(format!("{what}: {compiled:?}, not {thrown:?}"));
            }
            continue;
        }
        if compiled != Compiled::Compiles {
            wrong.push(format!("{what}: {compiled:?}, not Compiles"));
            continue;
        }
        for result in case["results"].as_array().expect("its results") {
            let value = &result["value"];
            // What `parse` reports, or the message of what it throws.
            let parsed = match ajv::parse(document, value) {
                // A pattern's test not settled within the matcher's limits: left to the backend,
                // which only a case made at random may be.
                Ok(None) if case.get("generated").is_some() => continue,
                Ok(None) => json!("left unsettled"),
                Ok(Some(issues)) => json!({ "issues": issues
                    .into_iter()
                    .map(|issue| json!({ "path": issue.path, "message": issue.message }))
                    .collect::<Vec<_>>() }),
                Err(thrown) => json!({ "throws": thrown }),
            };
            let recorded = match result.get("throws") {
                Some(thrown) => json!({ "throws": thrown }),
                None => json!({ "issues": result["issues"] }),
            };
            if parsed != recorded {
                wrong.push(format!(
                    "{what}: {value} is judged {parsed}, not {recorded}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
