//! The pipeline writes against what the TypeScript backend makes
//! (src/ported/pipelines_writes.rs). `tests/fixtures/ported-pipelines-writes.json` is recorded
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
