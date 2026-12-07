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

/// `assist:list` against `ported-knowledge-assist.json`. A case marked `handedBack` was recorded
/// as the text the TypeScript answered, since it is one the Rust once handed back. Since W8 LD-1
/// only a title cut through a character is (its lone surrogate is what the answer cannot carry):
/// its request must reach the backend, unchanged, and where no backend is spawned it is answered
/// with U+FFFD in the surrogate's place. A lone `pipelineKeepMine` card beside a draft is judged
/// here, and answered as the TypeScript answered it.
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
                let text = call["resultText"].as_str().expect("the answer's text");
                let (lossy, cut) = without_lone_surrogates(text);
                let expected: Value = serde_json::from_str(&lossy).expect("JSON");
                if cut {
                    handed_back += 1;
                    assert_eq!(forwarded, 1, "{} was answered: {answer}", case["what"]);
                    let connection = migrated();
                    load(&connection, &case["tables"]);
                    let alone = ported::knowledge::register_without_backend(
                        Router::default(),
                        Arc::new(Store::from_connection(connection).expect("a store")),
                    );
                    let nowhere = Recorded(Mutex::new(Vec::new()));
                    let answered = alone
                        .dispatch(
                            Request {
                                window: "main".into(),
                                channel: channel.into(),
                                payload: call.get("payload").cloned(),
                            },
                            &nowhere,
                        )
                        .await;
                    assert_eq!(
                        nowhere.0.lock().map(|it| it.len()).unwrap_or_default(),
                        0,
                        "{} was handed back with no backend",
                        case["what"]
                    );
                    assert_eq!(answered, expected, "{} with no backend", case["what"]);
                    continue;
                }
                assert_eq!(forwarded, 0, "{} was handed back", case["what"]);
                assert_eq!(answer, expected, "{}", case["what"]);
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
/// `DiscussionOutputSchema` answer for each result in `ported-knowledge-assist-corpus.json`:
/// every verdict the schema's, a lone `pipelineKeepMine` card beside a draft among them (W8 LD-1).
#[test]
fn the_parse_verdicts_are_the_schemas_own() {
    use eo_shell::ported::knowledge::assist_results::{
        CardsVerdict, assist_output_cards, discussion_output_has_proposal,
    };

    let recorded = fixture("ported-knowledge-assist-corpus.json");
    let corpus = recorded["corpus"].as_array().expect("corpus");
    assert!(corpus.len() > 5000, "a corpus of {} results", corpus.len());
    let (mut with_cards, mut with_proposals) = (0, 0);
    for entry in corpus {
        let value = &entry["value"];
        let cards = entry["assistCards"].as_u64();
        let CardsVerdict::Count(count) = assist_output_cards(value);
        let expected = usize::try_from(cards.unwrap_or(0)).expect("a count");
        assert_eq!(count, expected, "AssistOutputSchema's cards of {value}");
        with_cards += usize::from(count > 0);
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
}

/// JSON text with each lone surrogate escape (`\\ud83d` with no low half after it) written
/// U+FFFD, and whether there was one.
fn without_lone_surrogates(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len());
    let mut cut = false;
    let mut rest = text;
    while let Some(at) = rest.find("\\u") {
        out.push_str(&rest[..at]);
        let escape = &rest[at..];
        let unit = escape
            .get(2..6)
            .and_then(|hex| u16::from_str_radix(hex, 16).ok());
        match unit {
            Some(0xD800..=0xDBFF)
                if escape
                    .get(6..12)
                    .and_then(|next| next.strip_prefix("\\u"))
                    .and_then(|hex| u16::from_str_radix(hex, 16).ok())
                    .is_some_and(|low| (0xDC00..=0xDFFF).contains(&low)) =>
            {
                out.push_str(&escape[..12]);
                rest = &escape[12..];
            }
            Some(0xD800..=0xDFFF) => {
                out.push_str("\\ufffd");
                cut = true;
                rest = &escape[6..];
            }
            _ => {
                out.push_str(&escape[..2]);
                rest = &escape[2..];
            }
        }
    }
    out.push_str(rest);
    (out, cut)
}
