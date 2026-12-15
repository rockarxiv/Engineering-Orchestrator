//! The pipeline and module reads against what the TypeScript backend answers
//! (rust/eo-core/src/ported/pipelines.rs), recorded by
//! `apps/desktop/src/main/shell/ported.pipelines.test.ts`.

use std::sync::Arc;

use super::common;

use common::{Unreachable, load, migrated};
use eo_shell::ported::{self, store::Store};
use eo_shell::router::Request;
use serde_json::{Value, json};

#[tokio::test]
async fn the_pipeline_and_module_reads_answer_as_the_typescript_backend_does() {
    common::replay(
        "ported-pipelines.json",
        &ported::pipelines::CHANNELS,
        ported::pipelines::register,
    )
    .await;
}

/// `value` with every `from` in its strings written `to`.
fn swap(value: &Value, from: &str, to: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(from, to)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| swap(item, from, to)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), swap(item, from, to)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The column heads (`pipelineSteps:list`) against `ported-pipelines-steps.json`. Their
/// workspaces stat the disk, so the recorded tree is made again under a fresh directory for each
/// case, and its path written in where the recording says `<root>` and back out of each answer.
#[tokio::test]
async fn the_column_heads_answer_as_the_typescript_backend_does() {
    let recorded = common::fixture("ported-pipelines-steps.json");
    let placeholder = recorded["root"].as_str().expect("root");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 10, "a recording of {} cases", cases.len());
    for (index, case) in cases.iter().enumerate() {
        let root = std::env::temp_dir().join(format!(
            "eo-ported-pipeline-steps-{}-{index}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        for entry in recorded["disk"].as_array().expect("disk") {
            let path = root.join(entry["path"].as_str().expect("path"));
            if entry["dir"] == true {
                std::fs::create_dir_all(&path).expect("a directory");
            } else {
                std::fs::create_dir_all(path.parent().expect("a parent")).expect("its directory");
                std::fs::write(&path, entry["text"].as_str().expect("text")).expect("a file");
            }
        }
        let real = root.to_string_lossy().into_owned();
        let connection = migrated();
        load(&connection, &swap(&case["tables"], placeholder, &real));
        let store = Arc::new(Store::from_connection(connection).expect("a store"));
        let router = ported::pipelines::register(Default::default(), store);
        for call in case["calls"].as_array().expect("calls") {
            let channel = call["channel"].as_str().expect("channel");
            assert!(ported::pipelines::STEPS_CHANNELS.contains(&channel));
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.into(),
                        payload: call.get("payload").cloned(),
                    },
                    &Unreachable,
                )
                .await;
            assert_eq!(
                swap(&answer, &real, placeholder),
                call["result"],
                "{}: {}",
                case["what"],
                call.get("payload")
                    .map(Value::to_string)
                    .unwrap_or_default()
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Every table these channels read, empty: what the migrations seed is not the case's.
const TABLES: [&str; 8] = [
    "app_settings",
    "projects",
    "items",
    "pipelines",
    "pipeline_steps",
    "modules",
    "module_versions",
    "module_tests",
];

/// Asks `channel` of a database holding `tables`, and nothing else in the tables it reads.
async fn ask(tables: Value, channel: &str, payload: Value) -> Value {
    let connection = migrated();
    let mut all: serde_json::Map<String, Value> = TABLES
        .iter()
        .map(|table| ((*table).to_owned(), json!([])))
        .collect();
    if let Value::Object(given) = tables {
        all.extend(given);
    }
    load(&connection, &Value::Object(all));
    let store = Arc::new(Store::from_connection(connection).expect("a store"));
    ported::pipelines::register(Default::default(), store)
        .dispatch(
            Request {
                window: "main".into(),
                channel: channel.into(),
                payload: Some(payload),
            },
            &Unreachable,
        )
        .await
}

/// What the backend answers when a row cannot be read or breaks the response's schema: an
/// error, never a partial answer (a packaged build's words; see `ported::answer`).
fn failed() -> Value {
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

const MODULE: &str = "m1";

fn module_tables(manifest: &str, versions: Value) -> Value {
    json!({
        "modules": [{
            "id": MODULE, "slug": "m", "name": "M", "description": "d", "code": "c",
            "manifest": manifest, "created_at": 1, "updated_at": 1,
        }],
        "module_versions": versions,
    })
}

fn version(number: Value, manifest: &str, tests: &str) -> Value {
    json!({
        "id": format!("v{number}"), "module_id": MODULE, "number": number, "name": "M",
        "description": "d", "code": "c", "manifest": manifest, "tests": tests, "created_at": 1,
    })
}

const MANIFEST: &str = r#"{"name":"M","description":"d","results":["ok"]}"#;

#[tokio::test]
async fn a_pipeline_row_whose_json_does_not_parse_fails_the_list() {
    let tables = json!({
        "pipelines": [{
            "id": "p1", "name": "P", "entry_rules": "not json", "created_at": 1, "updated_at": 1,
        }],
    });
    assert_eq!(ask(tables, "pipelines:list", json!({})).await, failed());
}

#[tokio::test]
async fn a_step_whose_json_does_not_parse_fails_the_list() {
    let tables = json!({
        "pipelines": [{ "id": "p1", "name": "P", "created_at": 1, "updated_at": 1 }],
        "pipeline_steps": [{
            "id": "s1", "pipeline_id": "p1", "position": 0, "name": "S", "results": "[",
        }],
    });
    assert_eq!(
        ask(tables.clone(), "pipelines:list", json!({})).await,
        failed()
    );
    // An archive's list reads no steps.
    assert_eq!(
        ask(tables, "pipelines:list", json!({ "includeArchived": true }))
            .await
            .pointer("/data/pipelines/0/id"),
        Some(&json!("p1"))
    );
}

#[tokio::test]
async fn a_position_the_schema_refuses_fails_the_list() {
    let tables = json!({
        "pipelines": [{ "id": "p1", "name": "P", "position": "first", "created_at": 1, "updated_at": 1 }],
    });
    assert_eq!(ask(tables, "pipelines:list", json!({})).await, failed());
}

#[tokio::test]
async fn an_unsplit_setting_that_is_not_iterable_fails_a_projects_list() {
    let tables = json!({
        "app_settings": [{ "key": "pipelines.sharedUntilSplit", "value": "{}", "updated_at": 0 }],
    });
    assert_eq!(
        ask(
            tables.clone(),
            "pipelines:list",
            json!({ "projectId": "a" })
        )
        .await,
        failed()
    );
    // Read only for a project.
    assert_eq!(
        ask(tables, "pipelines:list", json!({})).await,
        json!({ "ok": true, "data": { "pipelines": [] } })
    );
}

#[tokio::test]
async fn a_module_whose_manifest_does_not_parse_cannot_be_read() {
    for channel in ["moduleTests:list", "moduleVersions:list"] {
        assert_eq!(
            ask(
                module_tables("{", json!([])),
                channel,
                json!({ "moduleId": MODULE })
            )
            .await,
            failed(),
            "{channel}"
        );
    }
}

#[tokio::test]
async fn a_version_the_schema_refuses_fails_the_answer() {
    // A number that is not one a version can have.
    let tables = module_tables(MANIFEST, json!([version(json!(0), MANIFEST, "[]")]));
    assert_eq!(
        ask(tables, "moduleVersions:list", json!({ "moduleId": MODULE })).await,
        failed()
    );
    let refused = [
        // A manifest without results.
        r#"{"name":"M","description":"d"}"#,
        // A manifest naming a variable no environment could hold.
        r#"{"name":"M","description":"d","results":["ok"],"needs":{"env":["A-B"]}}"#,
        // An input of a type a module cannot declare.
        r#"{"name":"M","description":"d","results":["ok"],"inputs":{"x":{"type":"date"}}}"#,
    ];
    for manifest in refused {
        let tables = module_tables(MANIFEST, json!([version(json!(1), manifest, "[]")]));
        assert_eq!(
            ask(
                tables,
                "moduleVersions:get",
                json!({ "moduleId": MODULE, "number": 1 })
            )
            .await,
            failed(),
            "{manifest}"
        );
    }
}

#[tokio::test]
async fn an_older_version_whose_tests_are_not_a_list_cannot_be_opened() {
    let tables = module_tables(
        MANIFEST,
        json!([
            version(json!(1), MANIFEST, r#""abc""#),
            version(json!(2), MANIFEST, "null"),
            version(json!(3), MANIFEST, "[]"),
        ]),
    );
    assert_eq!(
        ask(
            tables.clone(),
            "moduleVersions:get",
            json!({ "moduleId": MODULE, "number": 1 })
        )
        .await,
        failed()
    );
    // `null.length` throws, so the list fails too.
    assert_eq!(
        ask(tables, "moduleVersions:list", json!({ "moduleId": MODULE })).await,
        failed()
    );
}

/// The column heads read every row their TypeScript reads, so a row whose JSON does not parse,
/// or a job whose trigger its schema refuses, fails the answer as it throws there.
#[tokio::test]
async fn a_column_head_over_a_row_that_cannot_be_read_fails() {
    let pipeline = json!({ "id": "p1", "name": "P", "created_at": 1, "updated_at": 1 });
    let step = |extra: Value| {
        let mut step = json!({ "id": "s1", "pipeline_id": "p1", "position": 0, "name": "S" });
        if let (Value::Object(step), Value::Object(extra)) = (&mut step, extra) {
            step.extend(extra);
        }
        step
    };
    let unreadable = [
        json!({ "pipelines": [pipeline], "pipeline_steps": [step(json!({ "inputs": "{" }))] }),
        json!({
            "pipelines": [pipeline],
            "pipeline_steps": [step(json!({ "agent_id": "a1" }))],
            "agents": [{ "id": "a1", "name": "A", "role": "r", "provider": "claude", "instructions": "", "config": "nope" }],
        }),
        json!({
            "pipelines": [pipeline],
            "jobs": [{ "id": "j1", "name": "J", "trigger": "{\"kind\":\"later\"}", "pipeline_id": "p1", "owner_id": "o", "created_at": 1, "updated_at": 1 }],
        }),
        json!({
            "pipelines": [{ "id": "p1", "name": "P", "current_version_id": "v1", "created_at": 1, "updated_at": 1 }],
            "pipeline_versions": [{ "id": "v1", "pipeline_id": "p1", "number": 1, "steps": "[", "routes": "[]", "created_at": 1 }],
        }),
    ];
    for tables in unreadable {
        let mut all = json!({
            "agents": [], "jobs": [], "pipeline_versions": [], "workspaces": [], "people": [],
            "mcp_servers": [], "action_definitions": [], "action_settings": [], "item_types": [],
        });
        if let (Value::Object(all), Value::Object(given)) = (&mut all, tables.clone()) {
            all.extend(given);
        }
        assert_eq!(
            ask(all, "pipelineSteps:list", json!({ "pipelineId": "p1" })).await,
            failed(),
            "{tables}"
        );
    }
}
