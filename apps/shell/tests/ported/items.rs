//! The item reads against what the TypeScript backend answers (src/ported/items.rs).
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
