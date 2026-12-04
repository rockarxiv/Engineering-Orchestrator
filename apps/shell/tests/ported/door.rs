//! W8 M1a's door (rust/eo-core/src/router.rs, "The door"; rust/eo-core/src/core/door.rs) against
//! `handleIpcRequest`, `shellAnswers` and `sectionLockFor`, recorded by
//! `apps/desktop/src/main/shell/ported.door.test.ts`.
//!
//! In each recorded state, a replica or a solo desktop:
//!
//! - every ask (`isReplica`, `isProjectReplica`, `sectionLock`) is answered by `door::answer` as
//!   the backend answered it, or refused where it threw;
//! - every call through a door reaches a router whose door is `door::section_lock_for` over the
//!   same rows: a window's by `Router::dispatch`, with what the caller sent; a tool's by
//!   `Router::dispatch_stamped`, stamped as EO's MCP host stamped it. It must be refused with the
//!   same refusal, or reach its handler with the payload `handleIpcRequest` was handed;
//! - the contract's verdict on a stamp's length (code points, not UTF-16 units) is the Rust check's
//!   for the channels the core holds.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::checks;
use eo_shell::core::door;
use eo_shell::core::record::record_role::{owned_on, project_moved_to_the_record};
use eo_shell::core::store::{Announce, Recorder, Replicas, Store};
use eo_shell::ported;
use eo_shell::ported::write::{Pusher, Writer};
use eo_shell::router::{Answer, Door, Locked, Request, Router};
use serde_json::{Value, json};

use super::common;

const FIXTURE: &str = "ported-door.json";

fn writer_for(tables: &Value) -> Arc<Writer> {
    let connection = common::migrated();
    common::load(&connection, tables);
    Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(ManualClock::new(0)) as _,
            Arc::new(common::Pushes::default()) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    )
}

/// The store the core's door reads, with the device record's predicates as `deviceRecord.ts`
/// marks a replica: a moved project's items are the record's, and while linked anything on none.
fn store_on(writer: &Arc<Writer>, linked: bool) -> Store {
    let reading = Arc::clone(writer);
    let replicas: Replicas = Rc::new(move |item| match item {
        None => linked,
        Some(item) => reading
            .read(|connection| owned_on(connection, false, linked, item))
            .expect("theRecordOwns"),
    });
    Store::new(
        Arc::clone(writer),
        Rc::new(Recorder::default()) as Rc<dyn Announce>,
    )
    .with_replicas(replicas)
}

/// The router's door over the recorded rows, as `core::door::Locks` asks the core.
struct Rows {
    writer: Arc<Writer>,
    linked: bool,
}

impl Door for Rows {
    fn section_lock(&self, channel: &str, payload: Option<&Value>) -> Locked {
        let store = store_on(&self.writer, self.linked);
        let lock = door::section_lock_for(&store, channel, payload)
            .and_then(|lock| {
                if lock.is_null() {
                    Ok(None)
                } else {
                    door::section_locked_refusal(lock).map(Some)
                }
            })
            .map_err(|thrown| thrown.0);
        Box::pin(std::future::ready(lock))
    }
}

/// A handler that answers with what it was handed.
fn delivered(request: Request) -> Answer {
    Box::pin(async move {
        match request.payload {
            Some(payload) => json!({ "ok": true, "data": { "delivered": payload } }),
            None => json!({ "ok": true, "data": {} }),
        }
    })
}

#[test]
fn the_core_answers_the_doors_asks_as_the_backend_does() {
    let recorded = common::fixture(FIXTURE);
    for case in recorded["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().expect("what");
        let linked = case["linked"].as_bool().expect("linked");
        let writer = writer_for(&case["tables"]);
        let store = store_on(&writer, linked);
        let projects = |project: Option<&str>| match project {
            None => linked,
            Some(project) => writer
                .read(|connection| project_moved_to_the_record(connection, project))
                .expect("projectMovedToTheRecord"),
        };
        for ask in case["asks"].as_array().expect("asks") {
            let question = ask["question"].as_str().expect("question");
            let answer = door::answer(&store, &projects, question, &ask["args"]);
            match ask.get("answered") {
                Some(answered) => assert_eq!(
                    answer.as_ref(),
                    Ok(answered),
                    "{what}: {question} {}",
                    ask["args"]
                ),
                None => assert!(
                    answer.is_err(),
                    "{what}: {question} {} threw, and the core answered {answer:?}",
                    ask["args"]
                ),
            }
        }
    }
}

#[tokio::test]
async fn every_door_refuses_stamps_and_strips_as_handle_ipc_request_does() {
    let recorded = common::fixture(FIXTURE);
    let mut refused = 0;
    let mut doors = BTreeSet::new();
    for case in recorded["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().expect("what");
        let writer = writer_for(&case["tables"]);
        let requests = case["requests"].as_array().expect("requests");
        let channels: BTreeSet<&str> = requests
            .iter()
            .map(|request| request["channel"].as_str().expect("channel"))
            .collect();
        let mut router = Router::default().with_door(Arc::new(Rows {
            writer: Arc::clone(&writer),
            linked: case["linked"].as_bool().expect("linked"),
        }));
        for channel in channels {
            router = router.with(channel, delivered);
        }
        for request in requests {
            let channel = request["channel"].as_str().expect("channel").to_owned();
            let by = request["door"].as_str().expect("door");
            doors.insert(by.to_owned());
            let answer = if by == "window" {
                router
                    .dispatch(
                        Request {
                            window: "main".into(),
                            channel: channel.clone(),
                            payload: request.get("payload").cloned(),
                        },
                        &common::Unreachable,
                    )
                    .await
            } else {
                router
                    .dispatch_stamped(
                        Request {
                            window: "main".into(),
                            channel: channel.clone(),
                            payload: request.get("delivered").cloned(),
                        },
                        &common::Unreachable,
                    )
                    .await
            };
            let expected = match (request.get("refused"), request.get("delivered")) {
                (Some(refusal), _) => {
                    refused += 1;
                    refusal.clone()
                }
                (None, Some(payload)) => json!({ "ok": true, "data": { "delivered": payload } }),
                (None, None) => json!({ "ok": true, "data": {} }),
            };
            assert_eq!(
                answer,
                expected,
                "{what}: {by} {channel} {}",
                request
                    .get("payload")
                    .map(Value::to_string)
                    .unwrap_or_default()
            );
        }
    }
    assert!(refused > 40, "only {refused} refusals recorded");
    assert_eq!(
        doors,
        BTreeSet::from(["mcp".to_owned(), "window".to_owned()])
    );
}

#[tokio::test]
async fn a_stamps_length_is_counted_in_code_points_as_zod_counts_it() {
    let recorded = common::fixture(FIXTURE);
    let writer = writer_for(&json!({}));
    let path = common::migrated_file();
    let items = ported::items_writes::register(
        Router::default(),
        Arc::new(ported::store::Store::new(path)),
        Arc::clone(&writer),
    );
    for case in recorded["zod"].as_array().expect("zod") {
        let channel = case["channel"].as_str().expect("channel");
        let payload = &case["payload"];
        let issues: Option<Vec<String>> = case["issues"].as_array().map(|issues| {
            issues
                .iter()
                .map(|issue| issue.as_str().expect("an issue").to_owned())
                .collect()
        });
        let ours = match channel {
            "items:move" => checks::move_item(Some(payload)).err(),
            "items:decide" => checks::decide(Some(payload)).err(),
            "items:claim" => {
                let answer = items
                    .dispatch(
                        Request {
                            window: "main".into(),
                            channel: channel.to_owned(),
                            payload: Some(payload.clone()),
                        },
                        &common::Unreachable,
                    )
                    .await;
                let invalid = answer["error"]["message"]
                    .as_str()
                    .is_some_and(|message| message.starts_with("Invalid request payload"));
                invalid.then(|| {
                    answer["error"]["issues"]
                        .as_array()
                        .expect("issues")
                        .iter()
                        .map(|issue| issue.as_str().expect("an issue").to_owned())
                        .collect()
                })
            }
            other => panic!("{other} is not a channel this replay checks"),
        };
        assert_eq!(ours, issues, "{channel} {payload}");
    }
}
