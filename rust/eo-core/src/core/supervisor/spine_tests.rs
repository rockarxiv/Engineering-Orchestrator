//! The spine's own tests (S5): the one owner of concurrency, the record's claims, the seams'
//! words and the pack call's cancel. What the spine does end to end is held by the scenario
//! harness in `mixed:…,core` (`apps/desktop/src/main/testing/scenarios.test.ts`), against the
//! TypeScript's recordings.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::install::provider_host_binary;
use super::run_supervisor::{
    Cancellation, is_guard_placeholder, is_out_of_memory_stop, is_sign_in_stop,
};
use super::seams::{NodePack, PACK_QUESTION, Pack, Seams, Unwired};
use super::side_call_slots::AbortController;
use super::slots::Slots;
use super::stream::attached_servers_missing;
use crate::core::record::local_record::LocalRecord;
use crate::core::store::{Recorder, Store};
use crate::ported::write::{Asked, Pusher, Writer};

struct Nowhere;

impl Pusher for Nowhere {
    fn push(&self, _: &str, _: Value) {}
    fn effect(&self, _: Value) {}
    fn ask(&self, question: &str, _: Value) -> Asked {
        panic!("{question} was asked")
    }
    fn forward(&self, request: crate::router::Request) -> crate::router::Answer {
        panic!("{} was handed back", request.channel)
    }
}

/// A store on a database of its own, with the tables the slots and the record read.
struct Database(std::path::PathBuf);

impl Database {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("eo-spine-{}-{name}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        rusqlite::Connection::open(&path)
            .and_then(|connection| {
                connection.execute_batch(
                    "CREATE TABLE dispatch_leases (item_id TEXT PRIMARY KEY, device_id TEXT NOT NULL, granted_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);",
                )
            })
            .expect("the schema");
        Self(path)
    }

    fn store(&self, now: i64) -> Store {
        let connection = rusqlite::Connection::open(&self.0).expect("the database");
        let writer = Writer::from_connection(
            connection,
            Arc::new(crate::core::ManualClock::new(now)),
            Arc::new(Nowhere),
        )
        .expect("a writer");
        Store::new(Arc::new(writer), Rc::new(Recorder::default()))
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn lease(item: &str) -> Value {
    json!({ "itemId": item, "deviceId": "local", "grantedAt": 0, "expiresAt": 300_000 })
}

#[test]
fn one_owner_counts_the_claims_against_the_cap() {
    let database = Database::new("slots");
    let store = database.store(0);
    let slots = Slots::new();
    assert_eq!(slots.capacity_for(&store, 1, true), Ok(Some(1)));
    slots.adopt(lease("a"));
    assert!(slots.holds("a"));
    assert_eq!(slots.capacity_for(&store, 1, true), Ok(Some(0)));
    // Never below nought, and a cap of two leaves one.
    slots.adopt(lease("b"));
    assert_eq!(slots.capacity_for(&store, 1, true), Ok(Some(0)));
    assert_eq!(slots.capacity_for(&store, 3, true), Ok(Some(1)));
    // A process that is not a device asks for nothing, and still asks.
    assert_eq!(slots.capacity_for(&store, 3, false), Ok(None));
    // The record's renewal is the truth: a claim it did not renew is let go.
    slots.standing(&[lease("b")]);
    assert_eq!(slots.held_items(), ["b"]);
    slots.forget_lease("b");
    assert_eq!(slots.lease_count(), 0);
    // A quiet chat's review holds a slot too (EO-788).
    slots.set_quiet_chats(Rc::new(|| 1));
    assert_eq!(slots.capacity_for(&store, 1, true), Ok(Some(0)));
    assert_eq!(slots.reserved_slots(&store), Ok(1));
}

#[test]
fn a_driven_run_is_counted_once() {
    let slots = Slots::new();
    slots.drive("run", "item");
    slots.drive("run", "item");
    assert!(slots.drives("run"));
    slots.driven("run");
    assert!(!slots.drives("run"));
}

#[test]
fn the_record_claims_with_the_offer_and_renews_only_its_own() {
    let database = Database::new("record");
    let store = database.store(1_000);
    let record = LocalRecord::new(60_000);
    let claimed = record.claim(&store, "item", "local").expect("a claim");
    assert_eq!(claimed["expiresAt"], json!(61_000));
    // Another device cannot take a live claim.
    assert_eq!(record.claim(&store, "item", "laptop"), Ok(Value::Null));
    let renewed = record
        .renew_claims(&store, "laptop", &["item".to_owned()])
        .expect("renewed");
    assert!(renewed.is_empty());
    let renewed = record
        .renew_claims(&store, "local", &["item".to_owned()])
        .expect("renewed");
    assert_eq!(renewed.len(), 1);
    record.release_lease(&store, &claimed).expect("released");
    assert_eq!(
        record.release_leases_of(&store, "local", &[]),
        Ok(json!([]))
    );
}

#[test]
fn the_seams_name_what_reached_them() {
    let seams = Seams::unwired();
    let reached = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drop(
            seams
                .pack
                .call("registry", "outputSchemaFor", json!({}), None),
        );
    }));
    let message = reached
        .err()
        .and_then(|panic| panic.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    assert!(
        message.starts_with("pack.registry.outputSchemaFor is not wired"),
        "{message}"
    );
    let reached =
        std::panic::catch_unwind(|| super::seams::Guards::refuse_dispatch(&Unwired, json!({})));
    let message = reached
        .err()
        .and_then(|panic| panic.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    assert!(
        message.starts_with("refuseDispatch is not wired"),
        "{message}"
    );
}

#[test]
fn a_pack_call_carries_its_cancel() {
    let asked: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let pack = {
        let asked = Arc::clone(&asked);
        NodePack::new(Arc::new(move |question: &str, args: Value| -> Asked {
            asked
                .lock()
                .expect("the log")
                .push((question.to_owned(), args));
            Box::pin(std::future::ready(Ok(json!({ "value": 1 }))))
        }))
    };
    let controller = AbortController::new();
    drop(pack.call(
        "kinds",
        "prepare",
        json!({ "slug": "git" }),
        Some(controller.signal()),
    ));
    drop(pack.call("registry", "outputSchemaFor", json!({}), None));
    controller.abort();
    let asked = asked.lock().expect("the log").clone();
    assert_eq!(
        asked,
        [
            (
                PACK_QUESTION.to_owned(),
                json!({ "call": 1, "kind": "kinds", "method": "prepare", "args": { "slug": "git" } })
            ),
            (
                PACK_QUESTION.to_owned(),
                json!({ "call": 2, "kind": "registry", "method": "outputSchemaFor", "args": {} })
            ),
            (PACK_QUESTION.to_owned(), json!({ "cancel": 1 })),
        ]
    );
}

#[test]
fn the_runs_that_are_not_attempts_are_told_apart() {
    let placeholder = json!({ "status": "awaiting_input", "threadId": null });
    assert!(is_guard_placeholder(&placeholder));
    assert!(!is_guard_placeholder(
        &json!({ "status": "awaiting_input", "threadId": "t" })
    ));
    assert!(is_out_of_memory_stop(
        &json!({ "error": "Ran out of memory: 2 GB" })
    ));
    assert!(is_sign_in_stop(
        &json!({ "error": "Stopped for a sign-in: gone" })
    ));
    assert!(!is_sign_in_stop(&json!({ "error": null })));
    assert_eq!(Cancellation::of(None), Cancellation::AskedToStop);
    assert_eq!(
        Cancellation::of(Some("superseded")),
        Cancellation::Superseded
    );
    assert_eq!(
        Cancellation::of(Some("restart-on-resume")),
        Cancellation::RestartOnResume
    );
}

#[test]
fn a_server_that_did_not_start_is_named_with_the_backends_word() {
    let reported = json!([
        { "name": "eo", "status": "connected" },
        { "name": "plugin:eo-attachments:linear", "status": "connected" },
        { "name": "slack", "status": "needs-auth" },
    ]);
    let expected = [
        "eo".to_owned(),
        "linear".to_owned(),
        "slack".to_owned(),
        "jira".to_owned(),
    ];
    assert_eq!(
        attached_servers_missing(&expected, &reported),
        [
            (
                "slack".to_owned(),
                "the backend reported it as \"needs-auth\"".to_owned()
            ),
            (
                "jira".to_owned(),
                "the backend never reported it at all".to_owned()
            ),
        ]
    );
}

#[test]
fn the_provider_host_is_found_where_it_is_named() {
    // Nothing in the environment of a test names one that is not there.
    if let Some(found) = provider_host_binary() {
        assert!(found.exists());
    }
}
