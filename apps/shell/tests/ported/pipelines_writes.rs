//! The pipeline writes against what the TypeScript backend makes
//! (rust/eo-core/src/ported/pipelines_writes.rs). `tests/fixtures/ported-pipelines-writes.json` is recorded
//! by `apps/desktop/src/main/shell/ported.pipelinesWrites.test.ts`.

use std::sync::Arc;

use super::common;

use common::{Frozen, Pushes, Unreachable, load, migrated_file, snapshot};
use eo_shell::ported::{self, store::Store, write::Writer};
use eo_shell::router::{Request, Router};
use serde_json::{Value, json};

#[tokio::test]
async fn the_pipeline_writes_write_answer_and_push_as_the_typescript_backend_does() {
    common::replay_writes(
        "ported-pipelines-writes.json",
        &ported::pipelines_writes::CHANNELS,
        ported::pipelines_writes::register,
    )
    .await;
}

const TABLES: [&str; 7] = [
    "pipelines",
    "pipeline_steps",
    "step_routes",
    "pipeline_versions",
    "published_sections",
    "items",
    "module_versions",
];

/// Discards the edits on `p1` in a database holding `tables`, and answers what was answered,
/// what was pushed, and every table before and after.
async fn discard(tables: Value) -> (Value, Vec<Value>, Value, Value) {
    let path = migrated_file();
    let names: Vec<String> = TABLES.iter().map(|table| (*table).to_owned()).collect();
    let before = {
        let connection = rusqlite::Connection::open(&path).expect("the file");
        connection
            .execute_batch("PRAGMA foreign_keys = OFF;")
            .expect("pragma");
        load(&connection, &tables);
        snapshot(&connection, &names)
    };
    let pushes = Arc::new(Pushes::default());
    let writer = Arc::new(Writer::new(
        path.clone(),
        Arc::new(Frozen(5)),
        Arc::clone(&pushes) as Arc<dyn ported::write::Pusher>,
    ));
    let answer = ported::pipelines_writes::register(
        Router::default(),
        Arc::new(Store::new(path.clone())),
        writer,
    )
    .dispatch(
        Request {
            window: "main".into(),
            channel: "pipelines:discardEdits".into(),
            payload: Some(json!({ "pipelineId": "p1" })),
        },
        &Unreachable,
    )
    .await;
    let after = snapshot(
        &rusqlite::Connection::open(&path).expect("the file"),
        &names,
    );
    let _ = std::fs::remove_file(&path);
    let made = std::mem::take(&mut *pushes.0.lock().expect("pushes"));
    (answer, made, before, after)
}

/// A diverged pipeline, its published version `v1` holding `steps`, and a live graph of `live`.
fn diverged(version_pipeline: &str, steps: &str, live: Value) -> Value {
    json!({
        "pipelines": [{
            "id": "p1", "name": "P", "created_at": 1, "updated_at": 1,
            "diverged_from_version_id": "v1", "diverged_at": 1, "current_version_id": "v1",
        }],
        "pipeline_versions": [{
            "id": "v1", "pipeline_id": version_pipeline, "number": 1, "steps": steps,
            "routes": "[]", "entry_rules": "[]", "created_at": 1,
        }],
        "pipeline_steps": live,
    })
}

const ONE_STEP: &str = r#"[{"id":"s1","pipelineId":"p1","position":0,"name":"S","type":"agent","entryAction":null,"instructionsSummary":null,"isTerminal":false,"planMode":false}]"#;

/// What a handler that threw is answered: an error, nothing written, nothing pushed.
fn failed() -> Value {
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

#[tokio::test]
async fn a_version_of_another_pipeline_is_restored_nowhere() {
    let live = json!([{ "id": "s1", "pipeline_id": "p1", "position": 0, "name": "S" }]);
    let (answer, pushes, before, after) = discard(diverged("p2", ONE_STEP, live)).await;
    assert_eq!(answer, failed());
    assert!(pushes.is_empty());
    // The graph, the version and the mark are all as they were.
    assert_eq!(after, before);
}

#[tokio::test]
async fn a_live_step_the_snapshot_schema_refuses_fails_the_discard() {
    let live =
        json!([{ "id": "s1", "pipeline_id": "p1", "position": 0, "name": "S", "type": "weird" }]);
    let (answer, pushes, before, after) = discard(diverged("p1", ONE_STEP, live)).await;
    assert_eq!(answer, failed());
    assert!(pushes.is_empty());
    assert_eq!(after, before);
}

#[tokio::test]
async fn a_live_step_whose_json_does_not_parse_fails_the_discard() {
    let live =
        json!([{ "id": "s1", "pipeline_id": "p1", "position": 0, "name": "S", "results": "[" }]);
    let (answer, pushes, before, after) = discard(diverged("p1", ONE_STEP, live)).await;
    assert_eq!(answer, failed());
    assert!(pushes.is_empty());
    assert_eq!(after, before);
}

#[tokio::test]
async fn a_restored_graph_lands_with_its_step_live() {
    let live = json!([{ "id": "s1", "pipeline_id": "p1", "position": 3, "name": "Old" }]);
    let (answer, pushes, _, after) = discard(diverged("p1", ONE_STEP, live)).await;
    assert_eq!(
        answer,
        json!({ "ok": true, "data": { "discarded": true, "version": 1, "problem": null } })
    );
    assert_eq!(
        pushes,
        [json!({ "channel": "config:changed", "payload": {} })]
    );
    assert_eq!(after["pipeline_steps"][0]["name"], "S");
    assert_eq!(after["pipelines"][0]["diverged_at"], Value::Null);
    assert_eq!(after["pipelines"][0]["updated_at"], 5);
}

#[tokio::test]
async fn a_version_number_the_response_refuses_is_written_and_then_failed() {
    let live = json!([{ "id": "s1", "pipeline_id": "p1", "position": 0, "name": "S" }]);
    let mut tables = diverged("p1", ONE_STEP, live);
    tables["pipeline_versions"][0]["number"] = json!(0);
    let (answer, pushes, _, after) = discard(tables).await;
    // As `handleIpcRequest` has it: the handler's writes and its push stand, and the answer it
    // returned fails the response schema.
    assert_eq!(answer, failed());
    assert_eq!(
        pushes,
        [json!({ "channel": "config:changed", "payload": {} })]
    );
    assert_eq!(after["pipelines"][0]["diverged_at"], Value::Null);
}

// ── The section lock (`handleIpcRequest`'s first check) ─────────────

/// What a replica whose pipelines section is published answers `sectionLock`: the refusal, for
/// every channel asked about; and every question asked, in order.
#[derive(Default)]
struct Locked {
    asked: std::sync::Mutex<Vec<Value>>,
    pushes: Pushes,
    /// Whether the backend fails to answer at all.
    unanswered: bool,
}

fn refusal() -> Value {
    json!({
        "ok": false,
        "error": {
            "code": "section-locked",
            "message": "Pipelines are managed by your organisation (published by Dana). Nothing was written.",
            "lock": { "locked": true, "section": "pipelines", "publishedBy": "Dana" },
        },
    })
}

impl ported::write::Pusher for Locked {
    fn push(&self, channel: &str, payload: Value) {
        self.pushes.push(channel, payload);
    }

    fn effect(&self, effect: Value) {
        self.pushes.effect(effect);
    }

    fn ask(&self, question: &str, args: Value) -> ported::write::Asked {
        if let Ok(mut asked) = self.asked.lock() {
            asked.push(json!({ "question": question, "args": args }));
        }
        let answer = if self.unanswered {
            Err("the link closed".to_owned())
        } else if question == "sectionLock" {
            Ok(refusal())
        } else {
            Err(format!("no answer to {question}"))
        };
        Box::pin(std::future::ready(answer))
    }

    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        panic!("{} was handed back", request.channel)
    }
}

/// Every table the locked channels read or write.
const LOCKED_TABLES: [&str; 8] = [
    "pipelines",
    "pipeline_steps",
    "items",
    "projects",
    "app_settings",
    "jobs",
    "modules",
    "runs",
];

/// Asks `channel` with `payload` of a database holding `tables`, the backend answering as
/// `pusher` does; answers what was answered, and the tables before and after.
async fn ask_of(
    pusher: &Arc<Locked>,
    tables: &Value,
    channel: &str,
    payload: Option<Value>,
) -> (Value, Value, Value) {
    let path = migrated_file();
    let names: Vec<String> = LOCKED_TABLES
        .iter()
        .map(|table| (*table).to_owned())
        .collect();
    let before = {
        let connection = rusqlite::Connection::open(&path).expect("the file");
        connection
            .execute_batch("PRAGMA foreign_keys = OFF;")
            .expect("pragma");
        load(&connection, tables);
        snapshot(&connection, &names)
    };
    let writer = Arc::new(Writer::new(
        path.clone(),
        Arc::new(Frozen(5)),
        Arc::clone(pusher) as Arc<dyn ported::write::Pusher>,
    ));
    // The router's door asks the lock before a handler runs, as the shell builds it (W8 M1a).
    let door = Arc::new(eo_shell::core::door::Locks(Arc::clone(&writer)));
    let answer = ported::pipelines_writes::register(
        Router::default(),
        Arc::new(Store::new(path.clone())),
        writer,
    )
    .with_door(door)
    .dispatch(
        Request {
            window: "main".into(),
            channel: channel.into(),
            payload,
        },
        &Unreachable,
    )
    .await;
    let after = snapshot(
        &rusqlite::Connection::open(&path).expect("the file"),
        &names,
    );
    let _ = std::fs::remove_file(&path);
    (answer, before, after)
}

/// A project, a pipeline on it with a step running a module, a webhook job onto it and the
/// module: enough for each locked channel to have written something, were it not locked.
fn lockable_state() -> Value {
    json!({
        "projects": [{ "id": "pr1", "name": "P", "key_prefix": "P", "created_at": 1, "updated_at": 1 }],
        "pipelines": [{ "id": "p1", "project_id": "pr1", "name": "P", "created_at": 1, "updated_at": 1 }],
        "pipeline_steps": [{ "id": "s1", "pipeline_id": "p1", "position": 0, "name": "S", "type": "module", "entry_action": "m2" }],
        "jobs": [{
            "id": "j1", "name": "J", "pipeline_id": "p1", "owner_id": "o1", "created_at": 1, "updated_at": 1,
            "trigger": r#"{"kind":"webhook","path":"orders-in","secret":"ssssssssssssssssssssssssssssssss"}"#,
        }],
        "modules": [{
            "id": "m1", "slug": "m1", "name": "M", "description": "D", "code": "", "manifest": "{}",
            "created_at": 1, "updated_at": 1,
        }],
    })
}

/// Each locked channel, with a payload it would write and one its contract refuses.
fn locked_calls() -> Vec<(&'static str, Option<Value>, Option<Value>)> {
    vec![
        (
            "pipelines:create",
            Some(json!({ "projectId": "pr1", "name": "New" })),
            Some(json!({ "projectId": 7 })),
        ),
        (
            "pipelines:update",
            Some(json!({ "id": "p1", "name": "Renamed" })),
            Some(json!({ "id": "p1", "name": "" })),
        ),
        ("pipelines:delete", Some(json!({ "id": "p1" })), None),
        (
            "pipelines:setWebhookUnattended",
            Some(json!({ "pipelineId": "p1", "unattended": true })),
            Some(json!({ "pipelineId": "p1" })),
        ),
        (
            "modules:archive",
            Some(json!({ "id": "m1" })),
            Some(json!(null)),
        ),
    ]
}

#[tokio::test]
async fn a_published_section_refuses_each_locked_write_before_its_payload_is_read() {
    for (channel, writes, refused) in locked_calls() {
        for payload in [writes, refused] {
            let pusher = Arc::new(Locked::default());
            let (answer, before, after) =
                ask_of(&pusher, &lockable_state(), channel, payload.clone()).await;
            // The lock's refusal, whatever the payload: never the contract's.
            assert_eq!(answer, refusal(), "{channel} {payload:?}");
            assert_eq!(after, before, "{channel} wrote under the lock");
            assert!(
                pusher.pushes.0.lock().expect("pushes").is_empty(),
                "{channel} pushed under the lock"
            );
            // Asked once, with the payload as it came: `undefined` as null.
            assert_eq!(
                *pusher.asked.lock().expect("asked"),
                [json!({
                    "question": "sectionLock",
                    "args": { "channel": channel, "payload": payload.unwrap_or(Value::Null) },
                })],
                "{channel}"
            );
        }
    }
}

#[tokio::test]
async fn a_backend_that_cannot_say_whether_a_section_is_locked_writes_nothing() {
    for (channel, writes, _) in locked_calls() {
        let pusher = Arc::new(Locked {
            unanswered: true,
            ..Locked::default()
        });
        let (answer, before, after) = ask_of(&pusher, &lockable_state(), channel, writes).await;
        assert_eq!(answer, failed(), "{channel}");
        assert_eq!(after, before, "{channel}");
        assert!(pusher.pushes.0.lock().expect("pushes").is_empty());
    }
}

#[tokio::test]
async fn the_discard_is_not_a_locked_channel_and_asks_nothing() {
    let pusher = Arc::new(Locked::default());
    let (answer, _, _) = ask_of(
        &pusher,
        &lockable_state(),
        "pipelines:discardEdits",
        Some(json!({ "pipelineId": "p1" })),
    )
    .await;
    assert_eq!(answer["ok"], true);
    assert!(pusher.asked.lock().expect("asked").is_empty());
}

#[tokio::test]
async fn unlocked_the_same_writes_are_made() {
    // The control for the two above: with no lock, each of the writes does write.
    for (channel, writes, _) in locked_calls() {
        let path = migrated_file();
        let names: Vec<String> = LOCKED_TABLES
            .iter()
            .map(|table| (*table).to_owned())
            .collect();
        let before = {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            load(&connection, &lockable_state());
            snapshot(&connection, &names)
        };
        let pushes = Arc::new(Pushes::default());
        let writer = Arc::new(Writer::new(
            path.clone(),
            Arc::new(Frozen(5)),
            Arc::clone(&pushes) as Arc<dyn ported::write::Pusher>,
        ));
        let answer = ported::pipelines_writes::register(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            writer,
        )
        .dispatch(
            Request {
                window: "main".into(),
                channel: channel.into(),
                payload: writes,
            },
            &Unreachable,
        )
        .await;
        let after = snapshot(
            &rusqlite::Connection::open(&path).expect("the file"),
            &names,
        );
        let _ = std::fs::remove_file(&path);
        assert_eq!(answer["ok"], true, "{channel}: {answer}");
        assert_ne!(after, before, "{channel} wrote nothing");
        assert_eq!(pushes.0.lock().expect("pushes").len(), 1, "{channel}");
    }
}
