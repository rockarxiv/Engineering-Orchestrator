//! The knowledge reads (src/ported/knowledge.rs) against what the TypeScript backend answers,
//! recorded by `apps/desktop/src/main/shell/ported.knowledge.test.ts`.
//!
//! `common::replay`, but with each answer read back through its own JSON text before it is
//! compared. `memory:search` answers bm25 scores, and serde_json without `float_roundtrip` reads
//! some 17-digit decimals a unit in the last place off: the recording's
//! `3.7025293680051083` arrives as `3.702529368005108`. Writing the Rust answer out and reading
//! it back gives it the same treatment, so the two are compared digit for digit, as the renderer
//! (whose `JSON.parse` is exact) would see them.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::common;

use common::{Unreachable, fixture, load, migrated};
use eo_shell::ported::{self, store::Store};
use eo_shell::router::{Request, Router};
use serde_json::Value;

const RECORDING: &str = "ported-knowledge.json";

#[tokio::test]
async fn the_knowledge_reads_answer_as_the_typescript_backend_does() {
    let recorded = fixture(RECORDING);
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 40, "a recording of {} cases", cases.len());
    let mut seen = BTreeSet::new();
    for case in cases {
        let connection = migrated();
        load(&connection, &case["tables"]);
        let store = Arc::new(Store::from_connection(connection).expect("a store"));
        let router = ported::knowledge::register(Router::default(), store);
        for call in case["calls"].as_array().expect("calls") {
            let channel = call["channel"].as_str().expect("channel").to_owned();
            seen.insert(channel.clone());
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.clone(),
                        payload: call.get("payload").cloned(),
                    },
                    &Unreachable,
                )
                .await;
            let answer: Value = serde_json::from_str(&answer.to_string()).expect("JSON");
            assert_eq!(
                answer,
                call["result"],
                "{RECORDING}, {}: {channel} {}",
                case["what"],
                call.get("payload")
                    .map(Value::to_string)
                    .unwrap_or_default()
            );
        }
    }
    let mut ported: Vec<&str> = ported::knowledge::CHANNELS.to_vec();
    ported.sort_unstable();
    assert_eq!(
        seen.iter().map(String::as_str).collect::<Vec<_>>(),
        ported,
        "{RECORDING} must record every channel the group ports, and only those"
    );
}

#[tokio::test]
async fn registry_get_answers_as_the_typescript_backend_does() {
    common::replay(
        "ported-knowledge-registry.json",
        &ported::knowledge::REGISTRY_CHANNELS,
        ported::knowledge::register,
    )
    .await;
}
