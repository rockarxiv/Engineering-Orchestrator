//! The core's port of `fast-uri` (rust/eo-core/src/ported/fast_uri.rs) against `fast-uri`
//! itself, recorded by `apps/desktop/src/main/shell/ported.fastUri.test.ts`: every URI
//! serialised and every pair resolved to the same string, or refused with the same message.

use eo_shell::ported::fast_uri::{parse_serialize, resolve};
use serde_json::{Value, json};

use super::common;

fn answer(result: Result<String, String>) -> Value {
    match result {
        Ok(text) => json!({ "ok": text }),
        Err(message) => json!({ "error": message }),
    }
}

#[test]
fn the_core_reads_a_uri_as_fast_uri_does() {
    let recorded = common::fixture("ported-fast-uri.json");
    let serialized = recorded["serialized"].as_array().expect("the URIs");
    let resolved = recorded["resolved"].as_array().expect("the pairs");
    assert!(
        serialized.len() > 4000 && resolved.len() > 2500,
        "the recording holds every case"
    );
    let mut wrong: Vec<String> = serialized
        .iter()
        .filter_map(|case| {
            let uri = case["uri"].as_str().expect("a URI");
            let answer = answer(parse_serialize(uri));
            (answer != case["answer"]).then(|| format!("{uri:?}: {answer}, not {}", case["answer"]))
        })
        .collect();
    wrong.extend(resolved.iter().filter_map(|case| {
        let base = case["base"].as_str().expect("a base");
        let reference = case["reference"].as_str().expect("a reference");
        let answer = answer(resolve(base, reference));
        (answer != case["answer"])
            .then(|| format!("{base:?} + {reference:?}: {answer}, not {}", case["answer"]))
    }));
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
