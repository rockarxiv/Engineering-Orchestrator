//! The pipeline and module reads against what the TypeScript backend answers
//! (src/ported/pipelines.rs), recorded by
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
