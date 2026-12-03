//! The core's sweeps (rust/eo-core/src/core/outbound.rs, rust/CORE.md W2) against what the TypeScript's
//! `sweepArchive` and `sweepHandledMessages` did (`ported-sweeps.json`, recorded by
//! apps/desktop/src/main/shell/ported.sweeps.test.ts): each case's rows loaded, both sweeps run
//! at the recorded `now` with ids from the same counter, and every row after, as recorded.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use eo_shell::core::clock::ManualClock;
use eo_shell::core::ids::Ids;
use eo_shell::core::outbound;
use eo_shell::ported::store::Store;
use eo_shell::ported::write::{Asked, Pusher, Writer};
use eo_shell::router::{Answer, Request};
use serde_json::{Value, json};

use super::common;

/// `00000000-0000-7000-8000-<n>`, as the recording's `uuidv7` mints.
#[derive(Default)]
struct Counted(AtomicU64);

impl Ids for Counted {
    fn new_id(&self) -> String {
        let next = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        format!("00000000-0000-7000-8000-{next:012x}")
    }
}

struct Nobody;

impl Pusher for Nobody {
    fn push(&self, channel: &str, _: Value) {
        panic!("a sweep pushed {channel} by itself");
    }
    fn effect(&self, effect: Value) {
        panic!("a sweep announced {effect} by itself");
    }
    fn ask(&self, question: &str, _: Value) -> Asked {
        panic!("a sweep asked {question}");
    }
    fn forward(&self, request: Request) -> Answer {
        panic!("a sweep forwarded {}", request.channel);
    }
}

#[test]
fn the_sweeps_archive_and_delete_as_the_typescript_does() {
    let recorded = common::fixture("ported-sweeps.json");
    let tables: Vec<String> = recorded["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .map(|table| table.as_str().expect("a table").to_owned())
        .collect();
    for case in recorded["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().expect("what");
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the database");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let now = case["now"].as_i64().expect("now");
        let writer = Writer::new(
            path.clone(),
            Arc::new(ManualClock::new(now)),
            Arc::new(Nobody),
        )
        .with_ids(Arc::new(Counted::default()));
        let store = Store::new(path.clone());

        let (swept, posted) = outbound::sweep_archive(&store, &writer).expect("the archive sweep");
        assert_eq!(
            json!({ "archived": swept.archived, "disabled": swept.disabled }),
            case["archive"],
            "{what}"
        );
        assert_eq!(posted.len(), swept.archived, "{what}: one note each");
        let messages = outbound::sweep_handled_messages(&writer).expect("the message sweep");
        assert_eq!(json!(messages), case["messages"], "{what}");

        let connection = rusqlite::Connection::open(&path).expect("the database");
        assert_eq!(
            common::snapshot(&connection, &tables),
            case["after"],
            "{what}: the rows after"
        );
        drop(connection);
        let _ = std::fs::remove_file(&path);
    }
}
