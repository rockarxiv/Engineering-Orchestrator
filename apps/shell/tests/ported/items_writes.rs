//! The item writes (src/ported/items_writes.rs) against what the TypeScript backend answers,
//! writes, pushes and announces, recorded by
//! `apps/desktop/src/main/shell/ported.itemsWrites.test.ts`. The recording also holds every
//! candidate of these groups, sorted into ported, left and reads, so a write added to one of them
//! fails here until the module says what becomes of it.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use super::common;

use eo_shell::ported;
use eo_shell::ported::store::{Store, register_functions};
use eo_shell::ported::write::{Pusher, Writer};
use eo_shell::router::{Answer, Fallback, Request, Router};
use serde_json::{Value, json};

/// The module's own source, whose doc comment gives each candidate's reason.
const MODULE: &str = include_str!("../../src/ported/items_writes.rs");

const FIXTURE: &str = "ported-items-writes.json";

#[tokio::test]
async fn the_item_writes_write_answer_push_and_announce_as_the_typescript_backend_does() {
    common::replay_writes(
        FIXTURE,
        &ported::items_writes::CHANNELS,
        ported::items_writes::register,
    )
    .await;
}

fn channels(recorded: &Value, key: &str) -> Vec<String> {
    recorded[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key}"))
        .iter()
        .map(|channel| channel.as_str().expect("a channel").to_owned())
        .collect()
}

#[test]
fn every_item_write_is_ported_or_says_why_it_is_not() {
    let recorded = common::fixture(FIXTURE);
    let ported_channels = channels(&recorded, "ported");
    let left = channels(&recorded, "left");
    let reads = channels(&recorded, "reads");
    assert!(!left.is_empty(), "the contract has no item writes left");

    let mut ours: Vec<String> = ported::items_writes::CHANNELS
        .iter()
        .map(|channel| (*channel).to_owned())
        .collect();
    ours.sort_unstable();
    assert_eq!(
        ours, ported_channels,
        "items_writes.rs ports what the recording says"
    );

    let router = ported::items_writes::register(
        Router::default(),
        Arc::new(Store::new("/nonexistent/eo.db".into())),
        Arc::new(Writer::new(
            "/nonexistent/eo.db".into(),
            Arc::new(common::Frozen(0)),
            Arc::new(common::Pushes::default()),
        )),
    );
    assert_eq!(router.len(), ours.len());
    for channel in &ours {
        assert!(router.holds(channel), "{channel} is not registered");
    }

    let doc: String = MODULE
        .lines()
        .take_while(|line| line.starts_with("//!"))
        .collect::<Vec<_>>()
        .join("\n");
    for channel in left.iter().chain(&reads).chain(&ours) {
        assert!(
            doc.contains(&format!("`{channel}`")),
            "src/ported/items_writes.rs does not say what becomes of {channel}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The cases whose rows hold a minted id inside a JSON text: the Jira outbox entry's payload names
// the comment it carries. `replay_writes` renames whole ids only, so these are replayed here the
// same way with an id inside a string renamed too.

fn is_uuid(text: &[u8]) -> bool {
    text.len() == 36
        && text.iter().enumerate().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Every id in `text`, whole or inside it, as the recorder's `UUIDS` pattern finds them.
fn ids_in(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at + 36 <= bytes.len() {
        if is_uuid(&bytes[at..at + 36]) {
            found.push(&text[at..at + 36]);
            at += 36;
        } else {
            at += 1;
        }
    }
    found
}

fn known_strings(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            into.insert(text.clone());
            for id in ids_in(text) {
                into.insert(id.to_owned());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| known_strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| known_strings(item, into)),
        _ => {}
    }
}

/// Minted ids, whole or inside a string, named by their order of first appearance.
fn minted(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
    match value {
        Value::String(text) if known.contains(text) => value.clone(),
        Value::String(text) => {
            let mut out = text.clone();
            for id in ids_in(text) {
                if !known.contains(id) {
                    let index = names.iter().position(|name| name == id).unwrap_or_else(|| {
                        names.push(id.to_owned());
                        names.len() - 1
                    });
                    out = out.replacen(id, &format!("<minted {index}>"), 1);
                }
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| minted(item, known, names))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), minted(item, known, names)))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[tokio::test]
async fn a_write_whose_rows_name_a_minted_id_inside_a_json_text_is_the_typescript_backends() {
    let recorded = common::fixture(FIXTURE);
    let cases = recorded["embedded"].as_array().expect("embedded");
    assert!(!cases.is_empty(), "the Jira case is recorded");
    for case in cases {
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            register_functions(&connection).expect("functions");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let pushes = Arc::new(common::Pushes::default());
        let router = ported::items_writes::register(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            Arc::new(Writer::new(
                path.clone(),
                Arc::new(common::Frozen(case["now"].as_i64().expect("now"))),
                Arc::clone(&pushes) as Arc<dyn Pusher>,
            )),
        );
        let mut known = HashSet::new();
        known_strings(&case["tables"], &mut known);
        let mut got = Vec::new();
        let mut want = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            known_strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: call["channel"].as_str().expect("channel").into(),
                        payload: call.get("payload").cloned(),
                    },
                    &common::Unreachable,
                )
                .await;
            let made: Vec<Value> = std::mem::take(&mut *pushes.0.lock().expect("pushes"));
            let announced: Vec<Value> = std::mem::take(&mut *pushes.1.lock().expect("effects"));
            got.push(json!({ "result": answer, "pushes": made, "effects": announced }));
            want.push(json!({ "result": call["result"], "pushes": call["pushes"], "effects": call["effects"] }));
        }
        let tables: Vec<String> = case["after"]
            .as_object()
            .expect("after")
            .keys()
            .cloned()
            .collect();
        let after = common::snapshot(
            &rusqlite::Connection::open(&path).expect("the file"),
            &tables,
        );
        let _ = std::fs::remove_file(&path);
        let got = minted(
            &json!({ "calls": got, "after": after }),
            &known,
            &mut Vec::new(),
        );
        let want = minted(
            &json!({ "calls": want, "after": case["after"] }),
            &known,
            &mut Vec::new(),
        );
        assert_eq!(got, want, "{FIXTURE}, {}", case["what"]);
    }
}

// ---------------------------------------------------------------------------------------------
// What the backend answers instead.

/// A fallback standing in for the backend: what reached it.
#[derive(Default)]
struct Backend(Mutex<Vec<Request>>);

impl Fallback for Backend {
    fn forward(&self, request: Request) -> Answer {
        if let Ok(mut seen) = self.0.lock() {
            seen.push(request);
        }
        Box::pin(async { json!({ "ok": true, "data": "the backend's" }) })
    }
}

#[tokio::test]
async fn a_message_the_record_holds_or_whose_answer_sets_something_off_is_handed_to_the_backend() {
    let path = common::migrated_file();
    {
        let connection = rusqlite::Connection::open(&path).expect("the file");
        connection
            .execute_batch(
                "PRAGMA foreign_keys = OFF;
                 DELETE FROM messages;
                 INSERT OR IGNORE INTO people (id, name, created_at, is_admin) VALUES ('01a0a0af-6d78-73d8-9954-953391d30f68', 'you', 1, 0);
                 INSERT INTO messages (id, recipient_id, source, body, options, created_at, from_record) VALUES
                   ('m-record', '01a0a0af-6d78-73d8-9954-953391d30f68', 'template_conflict', 'b', '[\"Yes\"]', 1, 1),
                   ('m-skipped', '01a0a0af-6d78-73d8-9954-953391d30f68', 'job_skipped', 'b', '[\"Run it now\"]', 1, 0),
                   ('m-choice', '01a0a0af-6d78-73d8-9954-953391d30f68', 'template_update_agent_choice', 'b', '[\"Reviewer\"]', 1, 0),
                   ('m-plain', '01a0a0af-6d78-73d8-9954-953391d30f68', 'job_failed', 'b', '[\"Yes\"]', 1, 0),
                   ('m-text', '01a0a0af-6d78-73d8-9954-953391d30f68', 'job_failed', 'b', '[\"Yes\"]', 1, '1');",
            )
            .expect("messages");
    }
    let router = ported::items_writes::register(
        Router::default(),
        Arc::new(Store::new(path.clone())),
        Arc::new(Writer::new(
            path.clone(),
            Arc::new(common::Frozen(5)),
            Arc::new(common::Pushes::default()),
        )),
    );
    let backend = Backend::default();
    let ask = |channel: &str, payload: Value| Request {
        window: "main".into(),
        channel: channel.into(),
        payload: Some(payload),
    };
    let handed = [
        ask("messages:dismiss", json!({ "messageId": "m-record" })),
        ask(
            "messages:answer",
            json!({ "messageId": "m-record", "answer": "Yes" }),
        ),
        ask(
            "messages:answer",
            json!({ "messageId": "m-skipped", "answer": "Run it now" }),
        ),
        ask(
            "messages:answer",
            json!({ "messageId": "m-choice", "answer": "Not offered" }),
        ),
        ask(
            "messages:dismiss",
            json!({ "messageId": "m-text", "actingAgentId": "a" }),
        ),
    ];
    for request in &handed {
        let answer = router.dispatch(request.clone(), &backend).await;
        assert_eq!(answer["data"], "the backend's", "{request:?}");
    }
    assert_eq!(
        backend.0.lock().expect("lock").as_slice(),
        &handed,
        "handed back unchanged"
    );

    // Dismissing a skip or a choice sets nothing off, a plain answer neither, and a refusal is
    // the contract's whatever the message: all answered here.
    for request in [
        ask("messages:dismiss", json!({ "messageId": "m-skipped" })),
        ask("messages:dismiss", json!({ "messageId": "m-choice" })),
        ask(
            "messages:answer",
            json!({ "messageId": "m-plain", "answer": "Yes" }),
        ),
        ask("messages:answer", json!({ "messageId": "m-record" })),
        ask(
            "messages:answer",
            json!({ "messageId": "missing", "answer": "Yes" }),
        ),
    ] {
        let answer = router.dispatch(request.clone(), &backend).await;
        assert_ne!(answer["data"], "the backend's", "{request:?}");
    }
    assert_eq!(backend.0.lock().expect("lock").len(), handed.len());
    let _ = std::fs::remove_file(&path);
}
