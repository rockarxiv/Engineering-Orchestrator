//! `jobs:testEvent` on the core (rust/eo-core/src/core/jobs/test_event.rs, rust/W8.md LC-2)
//! against what `sendTestWebhookEventCommand` answers and writes through `receiveWebhook`'s door,
//! recorded by `apps/desktop/src/main/shell/ported.jobsTestEvent.test.ts`.
//!
//! Each case's rows are loaded into a migrated database file, the job scheduler is made on a core
//! with the clock stopped where the recording stopped it and its attachments kept in a folder of
//! the replay's own, and each press is answered by `core.jobs.answer` as the router hands it: the
//! answer, the pushes, what was told the supervisor, and the rows after. A press mints a nonce the
//! sample carries in its body, so both sides are read as the recorder reads them: every id not in
//! the case's rows renamed in order of first appearance wherever it appears, a body's hash recorded
//! as a hash, an attachment's path from its `files` folder on.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use eo_shell::core::actor::Core;
use eo_shell::core::actor::Subsystem as _;
use eo_shell::core::bus::Relay;
use eo_shell::core::clock::{Clock, ManualClock};
use eo_shell::core::ids::Sequential;
use eo_shell::core::jobs::module_host::{CheckEnv, CheckFuture, WatchCheck};
use eo_shell::core::jobs::rows::{Job, Module};
use eo_shell::core::jobs::{Config, Jobs, MINUTE, run_now};
use eo_shell::core::owns::RustOwns;
use eo_shell::ported::store::{Store, register_functions};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// What the core tells Node about: the effects and the nudges, in order.
#[derive(Default)]
struct Told(Mutex<Vec<Value>>);

impl Relay for Told {
    fn effect(&self, effect: Value) {
        self.0.lock().expect("effects").push(effect);
    }

    fn state_changed(&self, promptly: bool) {
        self.0
            .lock()
            .expect("effects")
            .push(json!({ "kind": "stateChanged", "promptly": promptly }));
    }
}

/// No press runs a watch job's module.
struct NoCheck;

impl WatchCheck for NoCheck {
    fn check(&self, _: &CheckEnv, _: &Job, _: &Module, _: &Value) -> CheckFuture {
        panic!("a press ran a watch check")
    }
}

/// Whether `text` at `at` starts a 36-character id.
fn id_at(text: &str, at: usize) -> bool {
    text.get(at..at + 36).is_some_and(|candidate| {
        candidate.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => matches!(c, '0'..='9' | 'a'..='f'),
        })
    })
}

/// The recorder's `steady`: ids not in `known` renamed wherever they appear, a sha256 as what it
/// is, a stored attachment's path from `/files/` on.
fn steady(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
    match value {
        Value::String(text) => {
            if text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return Value::String("<sha256>".into());
            }
            let text = match text.find("/files/") {
                Some(at) if at > 0 && text.starts_with('/') => {
                    format!("<attachments>{}", &text[at..])
                }
                _ => text.clone(),
            };
            let mut out = String::new();
            let mut at = 0;
            while at < text.len() {
                if id_at(&text, at) {
                    let found = &text[at..at + 36];
                    if known.contains(found) {
                        out.push_str(found);
                    } else {
                        let index =
                            names
                                .iter()
                                .position(|name| name == found)
                                .unwrap_or_else(|| {
                                    names.push(found.to_owned());
                                    names.len() - 1
                                });
                        out.push_str(&format!("<minted {index}>"));
                    }
                    at += 36;
                } else {
                    let c = text[at..].chars().next().expect("a character");
                    out.push(c);
                    at += c.len_utf8();
                }
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| steady(item, known, names))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), steady(item, known, names)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The recorded pushes less what Node's engine pushes on hearing a comment posted
/// (`onCommentPosted` → `announceItem`): the core announces the comment (the `commentPosted`
/// effect it relays), and the `items:changed` for its item is Node's.
fn pushed_by_the_core(call: &Value, after: &Value) -> Value {
    let mut pushes = call["pushes"].as_array().cloned().unwrap_or_default();
    for effect in call["effects"].as_array().into_iter().flatten() {
        if effect["kind"] != "commentPosted" {
            continue;
        }
        let Some(item_id) = after["comments"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|comment| comment["id"] == effect["commentId"])
            .map(|comment| comment["item_id"].clone())
        else {
            continue;
        };
        if let Some(at) = pushes.iter().position(|push| {
            push["channel"] == "items:changed" && push["payload"]["itemId"] == item_id
        }) {
            pushes.remove(at);
        }
    }
    Value::Array(pushes)
}

#[test]
fn test_event_sends_holds_and_answers_as_the_typescript_backend_does() {
    let recording = common::fixture("ported-jobs-test-event.json");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            register_functions(&connection).expect("functions");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let attachments = path.with_extension("attachments");
        let clock = Arc::new(ManualClock::new(case["now"].as_i64().expect("now")));
        let ids: Arc<dyn eo_shell::core::ids::Ids> =
            Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>));
        let pushes = Arc::new(common::Pushes::default());
        let told = Arc::new(Told::default());
        let core = Core::new(eo_shell::core::actor::Config {
            owns: RustOwns::of(["jobs", "core"]),
            clock: Arc::clone(&clock) as Arc<dyn Clock>,
            ids: Arc::clone(&ids),
            relay: Arc::clone(&told) as Arc<dyn Relay>,
            subsystems: Vec::new(),
        });
        let jobs: Rc<Jobs> = Jobs::new(
            Config {
                store: Arc::new(Store::new(path.clone())),
                writer: Arc::new(
                    Writer::new(
                        path.clone(),
                        Arc::clone(&clock) as Arc<dyn Clock>,
                        Arc::clone(&pushes) as Arc<dyn Pusher>,
                    )
                    .with_ids(Arc::clone(&ids)),
                ),
                clock: Arc::clone(&clock) as Arc<dyn Clock>,
                ids,
                check: Arc::new(NoCheck),
                attachments: Some(attachments.clone()),
                interval: MINUTE,
            },
            &core,
        );
        let mut known = HashSet::new();
        common::strings(&case["tables"], &mut known);
        let mut got = Vec::new();
        let mut want = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            common::strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            let mut args = json!({ "channel": run_now::CHANNELS[1] });
            if let Some(payload) = call.get("payload") {
                args["payload"] = payload.clone();
            }
            let answering = jobs
                .call(&core, "answer", args)
                .expect("core.jobs.answer is a method");
            let answer = runtime
                .block_on(tokio::task::LocalSet::new().run_until(answering))
                .expect("an answer");
            let pushed: Vec<Value> = std::mem::take(&mut *pushes.0.lock().expect("pushes"));
            let effects: Vec<Value> = std::mem::take(&mut *told.0.lock().expect("effects"));
            got.push(json!({ "result": answer, "pushes": pushed, "effects": effects }));
            want.push(json!({
                "result": call["result"],
                "pushes": pushed_by_the_core(call, &case["after"]),
                "effects": call["effects"],
            }));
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
        // Each stored payload is the body its event row holds, byte for byte.
        for attachment in after["attachments"].as_array().into_iter().flatten() {
            let stored = attachment["storage_path"].as_str().expect("a path");
            let body = std::fs::read_to_string(stored).expect("the stored payload");
            let row = after["job_events"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|event| event["item_id"] == attachment["item_id"])
                .expect("the event that filed it");
            assert_eq!(row["payload"].as_str(), Some(body.as_str()), "{what}");
        }
        let got = steady(
            &json!({ "calls": got, "after": after }),
            &known,
            &mut Vec::new(),
        );
        let want = steady(
            &json!({ "calls": want, "after": case["after"] }),
            &known,
            &mut Vec::new(),
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&attachments);
        assert_eq!(got, want, "{what}");
    }
}
