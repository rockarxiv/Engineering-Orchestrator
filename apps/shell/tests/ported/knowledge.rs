//! The knowledge reads (rust/eo-core/src/ported/knowledge.rs) against what the TypeScript backend answers,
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

/// `assist:list` against `ported-knowledge-assist.json`. A case marked `handedBack` is one whose
/// answer turns on what the Rust does not judge (a lone `pipelineKeepMine` card beside a draft,
/// a title cut through a character): its request must reach the backend, unchanged.
#[tokio::test]
async fn assist_list_answers_as_the_typescript_backend_does() {
    use eo_shell::router::{Answer, Fallback};
    use std::sync::Mutex;

    struct Recorded(Mutex<Vec<String>>);
    impl Fallback for Recorded {
        fn forward(&self, request: Request) -> Answer {
            if let Ok(mut forwarded) = self.0.lock() {
                forwarded.push(request.channel.clone());
            }
            Box::pin(std::future::ready(
                serde_json::json!({ "handedBackToTheBackend": request.channel }),
            ))
        }
    }

    let recorded = fixture("ported-knowledge-assist.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 5, "a recording of {} cases", cases.len());
    let mut handed_back = 0;
    for case in cases {
        let connection = migrated();
        load(&connection, &case["tables"]);
        let store = Arc::new(Store::from_connection(connection).expect("a store"));
        let router = ported::knowledge::register(Router::default(), store);
        for call in case["calls"].as_array().expect("calls") {
            let channel = call["channel"].as_str().expect("channel");
            assert!(ported::knowledge::ASSIST_CHANNELS.contains(&channel));
            let fallback = Recorded(Mutex::new(Vec::new()));
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.into(),
                        payload: call.get("payload").cloned(),
                    },
                    &fallback,
                )
                .await;
            let forwarded = fallback.0.lock().map(|it| it.len()).unwrap_or_default();
            if case["handedBack"] == true {
                handed_back += 1;
                assert_eq!(forwarded, 1, "{} was answered: {answer}", case["what"]);
                continue;
            }
            assert_eq!(forwarded, 0, "{} was handed back", case["what"]);
            let answer: Value = serde_json::from_str(&answer.to_string()).expect("JSON");
            assert_eq!(
                answer,
                call["result"],
                "ported-knowledge-assist.json, {}: {}",
                case["what"],
                call.get("payload")
                    .map(Value::to_string)
                    .unwrap_or_default()
            );
        }
    }
    assert!(handed_back > 0, "the recording hands nothing back");
}

/// The parse verdicts `assist:list` turns on, held to what `AssistOutputSchema` and
/// `DiscussionOutputSchema` answer for each result in `ported-knowledge-assist-corpus.json`. A
/// verdict the Rust gives is the schema's; one it does not give (`Unsure`) is a result it hands
/// back, and those are only ever a lone `pipelineKeepMine` card beside a draft.
#[test]
fn the_parse_verdicts_are_the_schemas_own() {
    use eo_shell::ported::knowledge::assist_results::{
        CardsVerdict, assist_output_cards, discussion_output_has_proposal,
    };

    let recorded = fixture("ported-knowledge-assist-corpus.json");
    let corpus = recorded["corpus"].as_array().expect("corpus");
    assert!(corpus.len() > 5000, "a corpus of {} results", corpus.len());
    let (mut unsure, mut with_cards, mut with_proposals) = (0, 0, 0);
    for entry in corpus {
        let value = &entry["value"];
        let cards = entry["assistCards"].as_u64();
        match assist_output_cards(value) {
            CardsVerdict::Count(count) => {
                let expected = usize::try_from(cards.unwrap_or(0)).expect("a count");
                assert_eq!(count, expected, "AssistOutputSchema's cards of {value}");
                with_cards += usize::from(count > 0);
            }
            CardsVerdict::Unsure => {
                unsure += 1;
                assert!(
                    value.get("draft").is_some(),
                    "unsure of a result with no draft: {value}"
                );
            }
        }
        let proposals = entry["discussionProposals"].as_u64();
        let slots = value
            .get("proposals")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        for slot in 0..=slots {
            let expected = proposals.is_some_and(|count| (slot as u64) < count);
            assert_eq!(
                discussion_output_has_proposal(value, slot),
                expected,
                "DiscussionOutputSchema's proposal {slot} of {value}"
            );
            with_proposals += usize::from(expected);
        }
    }
    assert!(
        with_cards > 300 && with_proposals > 300,
        "a corpus that parses too rarely"
    );
    assert!(unsure < corpus.len() / 50, "{unsure} results not judged");
}
