//! The item reads against what the TypeScript backend answers (rust/eo-core/src/ported/items.rs).
//!
//! `tests/fixtures/ported-items.json` is recorded from the real backend by
//! `apps/desktop/src/main/shell/ported.items.test.ts`.

use super::common;

use eo_shell::ported;

#[tokio::test]
async fn the_item_reads_answer_as_the_typescript_backend_does() {
    common::replay(
        "ported-items.json",
        &ported::items::CHANNELS,
        ported::items::register,
    )
    .await;
}

#[tokio::test]
async fn the_board_lists_answer_as_the_typescript_backend_does() {
    common::replay(
        "ported-items-board.json",
        &ported::items::BOARD_CHANNELS,
        ported::items::register,
    )
    .await;
}

#[tokio::test]
async fn the_item_page_answers_as_the_typescript_backend_does() {
    common::replay(
        "ported-items-detail.json",
        &ported::items::DETAIL_CHANNELS,
        ported::items::register,
    )
    .await;
}

#[tokio::test]
async fn an_items_key_is_resolved_as_the_typescript_backend_resolves_it() {
    common::replay(
        "ported-items-keys.json",
        &ported::items::KEY_CHANNELS,
        ported::items::register,
    )
    .await;
}

/// What the board hands back to the backend rather than answering: a card filed by a job, a
/// card watching its step, and a board with an item that declares `touches` (items.rs says why).
#[tokio::test]
async fn the_board_hands_back_what_it_cannot_answer() {
    use eo_shell::ported::store::Store;
    use eo_shell::router::{Answer, Fallback, Request, Router};
    use std::sync::{Arc, Mutex};

    struct Recorded(Mutex<Vec<String>>);
    impl Fallback for Recorded {
        fn forward(&self, request: Request) -> Answer {
            if let Ok(mut forwarded) = self.0.lock() {
                forwarded.push(request.channel.clone());
            }
            Box::pin(std::future::ready(
                serde_json::json!({ "ok": true, "data": "backend" }),
            ))
        }
    }

    let recorded = common::fixture("ported-items-board.json");
    let board = recorded["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|case| case["what"] == "a board with every kind of card")
        .expect("the full board");
    let item = "01900000-0000-7000-8000-000000009003";
    let build = "01900000-0000-7000-8000-0000000009c1";
    for (what, statement) in [
        (
            "touches",
            format!("UPDATE items SET spec = '{{\"touches\":[\"src/a.ts\"]}}' WHERE id = '{item}'"),
        ),
        (
            "a job's item",
            format!(
                "INSERT INTO job_occurrences (id, job_id, due_at, fired_at, status, item_id) VALUES ('o', 'j', 1, 1, 'fired', '{item}')"
            ),
        ),
        (
            "a watch",
            format!(
                "UPDATE pipeline_steps SET watch_every_minutes = 5, watch_give_up_hours = 1 WHERE id = '{build}'; \
                 INSERT INTO item_watches (id, item_id, step_id, started_at, next_check_at) VALUES ('w', '{item}', '{build}', 1, 2)"
            ),
        ),
    ] {
        let connection = common::migrated();
        common::load(&connection, &board["tables"]);
        connection.execute_batch(&statement).expect(what);
        let router = ported::items::register(
            Router::default(),
            Arc::new(Store::from_connection(connection).expect("a store")),
        );
        let fallback = Recorded(Mutex::new(Vec::new()));
        for channel in ported::items::BOARD_CHANNELS {
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.into(),
                        payload: None,
                    },
                    &fallback,
                )
                .await;
            let forwarded = channel == "items:list";
            assert_eq!(
                answer["data"] == "backend",
                forwarded,
                "{what}: {channel} {answer}"
            );
        }
    }
}

/// What the item page hands back to the backend rather than answering where one runs: the page of
/// an item a job filed, of one watching its step, of one declaring `touches`, and of one on a
/// project whose Jira binding has transition fields `JiraTransitionFieldConfigSchema` refuses
/// (items.rs says why). A part of the item that reads none of those is still answered.
#[tokio::test]
async fn the_item_page_hands_back_what_it_cannot_answer() {
    use eo_shell::ported::store::Store;
    use eo_shell::router::{Answer, Fallback, Request, Router};
    use serde_json::json;
    use std::sync::Arc;

    struct Backend;
    impl Fallback for Backend {
        fn forward(&self, _request: Request) -> Answer {
            Box::pin(std::future::ready(
                serde_json::json!({ "ok": true, "data": "backend" }),
            ))
        }
    }

    let recorded = common::fixture("ported-items-detail.json");
    let full = recorded["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|case| case["what"] == "an item with everything on it")
        .expect("the full item");
    let item = "01900000-0000-7000-8000-00000000d002";
    let approve = "01900000-0000-7000-8000-0000000009c4";
    let project = "01900000-0000-7000-8000-000000000091";
    for (what, statement) in [
        (
            "touches",
            format!("UPDATE items SET spec = '{{\"touches\":[\"src/a.ts\"]}}' WHERE id = '{item}'"),
        ),
        (
            "a job's item",
            format!(
                "INSERT INTO job_occurrences (id, job_id, due_at, fired_at, status, item_id) VALUES ('o', 'j', 1, 1, 'fired', '{item}')"
            ),
        ),
        (
            "a watch",
            format!(
                "UPDATE pipeline_steps SET watch_every_minutes = 5, watch_give_up_hours = 1 WHERE id = '{approve}'; \
                 INSERT INTO item_watches (id, item_id, step_id, started_at, next_check_at) VALUES ('w', '{item}', '{approve}', 1, 2)"
            ),
        ),
        (
            "a binding with transition fields",
            format!(
                "INSERT INTO connector_bindings (id, project_id, connector, config, created_at, updated_at) \
                 VALUES ('b', '{project}', 'jira', '{{\"connectionId\":\"c\",\"projectKey\":\"P\",\"transitionFields\":{{\"Done\":{{}}}}}}', 1, 1)"
            ),
        ),
    ] {
        let connection = common::migrated();
        common::load(&connection, &full["tables"]);
        connection.execute_batch(&statement).expect(what);
        let router = ported::items::register(
            Router::default(),
            Arc::new(Store::from_connection(connection).expect("a store")),
        );
        for (channel, payload, forwarded) in [
            ("items:get", json!({ "itemId": item }), true),
            ("items:getSections", json!({ "itemId": item }), true),
            (
                "items:getSections",
                json!({ "itemId": item, "include": ["ticket"] }),
                true,
            ),
            (
                "items:getSections",
                json!({ "itemId": item, "include": ["runs", "comments", "decision", "dependsOn", "transitions"] }),
                false,
            ),
        ] {
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.into(),
                        payload: Some(payload.clone()),
                    },
                    &Backend,
                )
                .await;
            assert_eq!(
                answer["data"] == "backend",
                forwarded,
                "{what}: {channel} {payload} {answer}"
            );
            assert_eq!(answer["ok"], true, "{what}: {channel} {payload} {answer}");
        }
    }
}

/// The board and the item page past their own rows, where no backend was spawned and the core
/// answers them whole (W8 LF-1): cards declaring `touches`, filed by a job, on a step that keeps
/// checking, and a Jira binding whose transitions ask for fields. A database file, since the core's
/// reads beyond the rows go through the writer's connection as the shell's do.
#[tokio::test]
async fn the_board_and_the_item_page_past_their_own_rows_answer_as_the_typescript_backend_does() {
    use eo_shell::ported::store::Store;
    use eo_shell::ported::write::{Pusher, Writer};
    use eo_shell::router::{Request, Router};
    use std::sync::Arc;

    let name = "ported-items-beyond.json";
    let recorded = common::fixture(name);
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(!cases.is_empty(), "{name} records nothing");
    for case in cases {
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let writer = Arc::new(Writer::new(
            path.clone(),
            Arc::new(common::Frozen(0)),
            Arc::new(common::Pushes::default()) as Arc<dyn Pusher>,
        ));
        let router = ported::items::register_without_backend(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            writer,
        );
        for call in case["calls"].as_array().expect("calls") {
            let channel = call["channel"].as_str().expect("channel").to_owned();
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: channel.clone(),
                        payload: call.get("payload").cloned(),
                    },
                    &common::Unreachable,
                )
                .await;
            assert_eq!(
                answer,
                call["result"],
                "{name}, {}: {channel} {}",
                case["what"],
                call.get("payload")
                    .map(serde_json::Value::to_string)
                    .unwrap_or_default()
            );
        }
        let _ = std::fs::remove_file(&path);
    }
}
