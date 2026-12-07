//! The item writes (rust/eo-core/src/ported/items_writes.rs) against what the TypeScript backend answers,
//! writes, pushes and announces, recorded by
//! `apps/desktop/src/main/shell/ported.itemsWrites.test.ts`. The recording also holds every
//! candidate of these groups, sorted into ported, left and reads, so a write added to one of them
//! fails here until the module says what becomes of it.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use super::common;

use eo_shell::ported;
use eo_shell::ported::store::{Store, register_functions};
use eo_shell::ported::write::{Pusher, Writer};
use eo_shell::router::{Answer, Fallback, Request, Router};
use serde_json::{Value, json};

/// The module's own source, whose doc comment gives each candidate's reason.
const MODULE: &str = include_str!("../../../../rust/eo-core/src/ported/items_writes.rs");

const FIXTURE: &str = "ported-items-writes.json";

#[tokio::test]
async fn the_item_writes_write_answer_push_and_announce_as_the_typescript_backend_does() {
    common::replay_writes(
        FIXTURE,
        &ported::items_writes::CHANNELS,
        ported::items_writes::register,
    )
    .await;
}

fn channels(recorded: &Value, key: &str) -> Vec<String> {
    recorded[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key}"))
        .iter()
        .map(|channel| channel.as_str().expect("a channel").to_owned())
        .collect()
}

#[test]
fn every_item_write_is_ported_or_says_why_it_is_not() {
    let recorded = common::fixture(FIXTURE);
    let ported_channels = channels(&recorded, "ported");
    let left = channels(&recorded, "left");
    let reads = channels(&recorded, "reads");
    assert!(!left.is_empty(), "the contract has no item writes left");

    let mut ours: Vec<String> = ported::items_writes::CHANNELS
        .iter()
        .map(|channel| (*channel).to_owned())
        .collect();
    ours.sort_unstable();
    assert_eq!(
        ours, ported_channels,
        "items_writes.rs ports what the recording says"
    );

    let router = ported::items_writes::register(
        Router::default(),
        Arc::new(Store::new("/nonexistent/eo.db".into())),
        Arc::new(Writer::new(
            "/nonexistent/eo.db".into(),
            Arc::new(common::Frozen(0)),
            Arc::new(common::Pushes::default()),
        )),
    );
    assert_eq!(router.len(), ours.len());
    for channel in &ours {
        assert!(router.holds(channel), "{channel} is not registered");
    }

    let doc: String = MODULE
        .lines()
        .take_while(|line| line.starts_with("//!"))
        .collect::<Vec<_>>()
        .join("\n");
    for channel in left.iter().chain(&reads).chain(&ours) {
        assert!(
            doc.contains(&format!("`{channel}`")),
            "rust/eo-core/src/ported/items_writes.rs does not say what becomes of {channel}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The cases whose rows hold a minted id inside a JSON text: the Jira outbox entry's payload names
// the comment it carries. `replay_writes` renames whole ids only, so these are replayed here the
// same way with an id inside a string renamed too.

fn is_uuid(text: &[u8]) -> bool {
    text.len() == 36
        && text.iter().enumerate().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Every id in `text`, whole or inside it, as the recorder's `UUIDS` pattern finds them.
fn ids_in(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at + 36 <= bytes.len() {
        if is_uuid(&bytes[at..at + 36]) {
            found.push(&text[at..at + 36]);
            at += 36;
        } else {
            at += 1;
        }
    }
    found
}

fn known_strings(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            into.insert(text.clone());
            for id in ids_in(text) {
                into.insert(id.to_owned());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| known_strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| known_strings(item, into)),
        _ => {}
    }
}

/// Minted ids, whole or inside a string, named by their order of first appearance.
fn minted(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
    match value {
        Value::String(text) if known.contains(text) => value.clone(),
        Value::String(text) => {
            let mut out = text.clone();
            for id in ids_in(text) {
                if !known.contains(id) {
                    let index = names.iter().position(|name| name == id).unwrap_or_else(|| {
                        names.push(id.to_owned());
                        names.len() - 1
                    });
                    out = out.replacen(id, &format!("<minted {index}>"), 1);
                }
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| minted(item, known, names))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), minted(item, known, names)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The pushes and effects a write made, with `isReplica` answered as `replica` says: a solo
/// desktop's answer, or a signed-in desktop's for every item.
#[derive(Default)]
struct Asked {
    replica: bool,
    made: common::Pushes,
}

impl Pusher for Asked {
    fn push(&self, channel: &str, payload: Value) {
        self.made.push(channel, payload);
    }

    fn effect(&self, effect: Value) {
        self.made.effect(effect);
    }

    fn ask(&self, question: &str, args: Value) -> eo_shell::ported::write::Asked {
        if question == "isReplica" {
            return Box::pin(std::future::ready(Ok(Value::Bool(self.replica))));
        }
        self.made.ask(question, args)
    }

    fn forward(&self, request: Request) -> Answer {
        self.made.forward(request)
    }
}

/// Replays recorded cases the way `replay_writes` does, with an id inside a string renamed too,
/// and `isReplica` answered as `replica` says.
async fn replay(cases: &[Value], replica: bool) {
    for case in cases {
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            register_functions(&connection).expect("functions");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let asked = Arc::new(Asked {
            replica,
            made: common::Pushes::default(),
        });
        let router = ported::items_writes::register(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            Arc::new(Writer::new(
                path.clone(),
                Arc::new(common::Frozen(case["now"].as_i64().expect("now"))),
                Arc::clone(&asked) as Arc<dyn Pusher>,
            )),
        );
        let mut known = HashSet::new();
        known_strings(&case["tables"], &mut known);
        let mut got = Vec::new();
        let mut want = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            known_strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: call["channel"].as_str().expect("channel").into(),
                        payload: call.get("payload").cloned(),
                    },
                    &common::Unreachable,
                )
                .await;
            let made: Vec<Value> = std::mem::take(&mut *asked.made.0.lock().expect("pushes"));
            let announced: Vec<Value> = std::mem::take(&mut *asked.made.1.lock().expect("effects"));
            got.push(json!({ "result": answer, "pushes": made, "effects": announced }));
            want.push(json!({ "result": call["result"], "pushes": call["pushes"], "effects": call["effects"] }));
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
        let _ = std::fs::remove_file(&path);
        let got = minted(
            &json!({ "calls": got, "after": after }),
            &known,
            &mut Vec::new(),
        );
        let want = minted(
            &json!({ "calls": want, "after": case["after"] }),
            &known,
            &mut Vec::new(),
        );
        assert_eq!(got, want, "{FIXTURE}, {}", case["what"]);
    }
}

#[tokio::test]
async fn a_write_whose_rows_name_a_minted_id_inside_a_json_text_is_the_typescript_backends() {
    let recorded = common::fixture(FIXTURE);
    let cases = recorded["embedded"].as_array().expect("embedded");
    assert!(!cases.is_empty(), "the Jira case is recorded");
    replay(cases, false).await;
}

#[tokio::test]
async fn a_claim_takeover_or_assignment_on_a_replica_is_asked_of_the_record_as_the_typescript_asks_it()
 {
    let recorded = common::fixture(FIXTURE);
    let cases = recorded["replica"].as_array().expect("replica");
    assert!(!cases.is_empty(), "the replica's cases are recorded");
    replay(cases, true).await;
}

// ---------------------------------------------------------------------------------------------
// What the backend answers instead.

/// A fallback standing in for the backend: what reached it.
#[derive(Default)]
struct Backend(Mutex<Vec<Request>>);

impl Fallback for Backend {
    fn forward(&self, request: Request) -> Answer {
        if let Ok(mut seen) = self.0.lock() {
            seen.push(request);
        }
        Box::pin(async { json!({ "ok": true, "data": "the backend's" }) })
    }
}

#[tokio::test]
async fn a_message_the_record_holds_or_whose_answer_sets_something_off_is_handed_to_the_backend() {
    let path = common::migrated_file();
    {
        let connection = rusqlite::Connection::open(&path).expect("the file");
        connection
            .execute_batch(
                "PRAGMA foreign_keys = OFF;
                 DELETE FROM messages;
                 INSERT OR IGNORE INTO people (id, name, created_at, is_admin) VALUES ('01a0a0af-6d78-73d8-9954-953391d30f68', 'you', 1, 0);
                 INSERT INTO messages (id, recipient_id, source, body, options, created_at, from_record) VALUES
                   ('m-record', '01a0a0af-6d78-73d8-9954-953391d30f68', 'template_conflict', 'b', '[\"Yes\"]', 1, 1),
                   ('m-skipped', '01a0a0af-6d78-73d8-9954-953391d30f68', 'job_skipped', 'b', '[\"Run it now\"]', 1, 0),
                   ('m-choice', '01a0a0af-6d78-73d8-9954-953391d30f68', 'template_update_agent_choice', 'b', '[\"Reviewer\"]', 1, 0),
                   ('m-plain', '01a0a0af-6d78-73d8-9954-953391d30f68', 'job_failed', 'b', '[\"Yes\"]', 1, 0),
                   ('m-text', '01a0a0af-6d78-73d8-9954-953391d30f68', 'job_failed', 'b', '[\"Yes\"]', 1, '1');",
            )
            .expect("messages");
    }
    let router = ported::items_writes::register(
        Router::default(),
        Arc::new(Store::new(path.clone())),
        Arc::new(Writer::new(
            path.clone(),
            Arc::new(common::Frozen(5)),
            Arc::new(common::Pushes::default()),
        )),
    );
    let backend = Backend::default();
    let ask = |channel: &str, payload: Value| Request {
        window: "main".into(),
        channel: channel.into(),
        payload: Some(payload),
    };
    let handed = [
        ask("messages:dismiss", json!({ "messageId": "m-record" })),
        ask(
            "messages:answer",
            json!({ "messageId": "m-record", "answer": "Yes" }),
        ),
        ask(
            "messages:answer",
            json!({ "messageId": "m-skipped", "answer": "Run it now" }),
        ),
        ask(
            "messages:answer",
            json!({ "messageId": "m-choice", "answer": "Not offered" }),
        ),
        ask(
            "messages:dismiss",
            json!({ "messageId": "m-text", "actingAgentId": "a" }),
        ),
    ];
    for request in &handed {
        let answer = router.dispatch(request.clone(), &backend).await;
        assert_eq!(answer["data"], "the backend's", "{request:?}");
    }
    assert_eq!(
        backend.0.lock().expect("lock").as_slice(),
        &handed,
        "handed back unchanged"
    );

    // Dismissing a skip or a choice sets nothing off, a plain answer neither, and a refusal is
    // the contract's whatever the message: all answered here.
    for request in [
        ask("messages:dismiss", json!({ "messageId": "m-skipped" })),
        ask("messages:dismiss", json!({ "messageId": "m-choice" })),
        ask(
            "messages:answer",
            json!({ "messageId": "m-plain", "answer": "Yes" }),
        ),
        ask("messages:answer", json!({ "messageId": "m-record" })),
        ask(
            "messages:answer",
            json!({ "messageId": "missing", "answer": "Yes" }),
        ),
    ] {
        let answer = router.dispatch(request.clone(), &backend).await;
        assert_ne!(answer["data"], "the backend's", "{request:?}");
    }
    assert_eq!(backend.0.lock().expect("lock").len(), handed.len());
    let _ = std::fs::remove_file(&path);
}

/// A press on a message copied from the organisation's record, where no backend was spawned and
/// the core's device record sends it there (W8 LF-1, `register_without_backend` over `register`,
/// as `routes.rs` composes them): asked of the core through the writer's reach
/// as `handleMessage` is asked (`{ messageId, how, answer, actingDeviceId, by }`, the person the
/// handler), the record's message or its problem answered as the handler's, and nothing written
/// here, which is the device record's to write.
#[tokio::test]
async fn a_message_the_record_holds_is_sent_to_the_record_by_the_core_where_it_holds_the_sign_in() {
    use std::sync::Mutex;

    struct Record(Mutex<Vec<(String, Value)>>);
    impl eo_shell::ported::write::Reach for Record {
        fn answers(&self, method: &str) -> bool {
            method == "supervisor.handleRecordMessage"
        }
        fn ask(&self, method: &str, args: Value) -> eo_shell::ported::write::Asked {
            self.0
                .lock()
                .expect("asked")
                .push((method.to_owned(), args.clone()));
            Box::pin(std::future::ready(match args["answer"].as_str() {
                Some("Unreachable") => Err("the record went away".to_owned()),
                Some("No") => {
                    Ok(json!({ "ok": false, "problem": "That message was already answered." }))
                }
                _ => Ok(
                    json!({ "ok": true, "message": { "id": args["messageId"], "handledHow": args["how"] } }),
                ),
            }))
        }
    }

    let path = common::migrated_file();
    {
        let connection = rusqlite::Connection::open(&path).expect("the file");
        connection
            .execute_batch(
                "PRAGMA foreign_keys = OFF;
                 DELETE FROM messages;
                 INSERT OR IGNORE INTO people (id, name, created_at, is_admin) VALUES ('01a0a0af-6d78-73d8-9954-953391d30f68', 'you', 1, 0);
                 INSERT INTO messages (id, recipient_id, source, body, options, created_at, from_record) VALUES
                   ('m-record', '01a0a0af-6d78-73d8-9954-953391d30f68', 'job_skipped', 'b', '[\"Yes\",\"No\"]', 1, 1);",
            )
            .expect("messages");
    }
    let pushes = Arc::new(common::Pushes::default());
    let writer = Arc::new(Writer::new(
        path.clone(),
        Arc::new(common::Frozen(5)),
        Arc::clone(&pushes) as Arc<dyn Pusher>,
    ));
    let record = Arc::new(Record(Mutex::default()));
    writer.on_reach(Arc::clone(&record) as Arc<dyn eo_shell::ported::write::Reach>);
    let store = Arc::new(Store::new(path.clone()));
    let router = ported::items_writes::register_without_backend(
        ported::items_writes::register(Router::default(), Arc::clone(&store), Arc::clone(&writer)),
        store,
        writer,
    );
    for (request, answer) in [
        (
            ask("messages:dismiss", json!({ "messageId": "m-record" })),
            json!({ "ok": true, "data": { "message": { "id": "m-record", "handledHow": "dismissed" }, "problem": null } }),
        ),
        (
            ask(
                "messages:answer",
                json!({ "messageId": "m-record", "answer": "Yes", "actingDeviceId": "d-1", "actingAgentId": "a" }),
            ),
            json!({ "ok": true, "data": { "message": { "id": "m-record", "handledHow": "answered" }, "problem": null } }),
        ),
        (
            ask(
                "messages:answer",
                json!({ "messageId": "m-record", "answer": "No" }),
            ),
            json!({ "ok": true, "data": { "message": null, "problem": "That message was already answered." } }),
        ),
    ] {
        let answered = router.dispatch(request.clone(), &common::Unreachable).await;
        assert_eq!(answered, answer, "{request:?}");
    }
    let failed = router
        .dispatch(
            ask(
                "messages:answer",
                json!({ "messageId": "m-record", "answer": "Unreachable" }),
            ),
            &common::Unreachable,
        )
        .await;
    assert_eq!(failed["ok"], false, "{failed}");
    assert_eq!(
        record.0.lock().expect("asked").as_slice(),
        &[
            (
                "supervisor.handleRecordMessage".to_owned(),
                json!({ "messageId": "m-record", "how": "dismissed", "answer": null, "by": { "kind": "person" } }),
            ),
            (
                "supervisor.handleRecordMessage".to_owned(),
                json!({ "messageId": "m-record", "how": "answered", "answer": "Yes", "actingDeviceId": "d-1", "by": { "kind": "person" } }),
            ),
            (
                "supervisor.handleRecordMessage".to_owned(),
                json!({ "messageId": "m-record", "how": "answered", "answer": "No", "by": { "kind": "person" } }),
            ),
            (
                "supervisor.handleRecordMessage".to_owned(),
                json!({ "messageId": "m-record", "how": "answered", "answer": "Unreachable", "by": { "kind": "person" } }),
            ),
        ]
    );
    assert!(pushes.0.lock().expect("pushes").is_empty());
    let handled: Option<i64> = rusqlite::Connection::open(&path)
        .expect("the file")
        .query_row(
            "SELECT handled_at FROM messages WHERE id = 'm-record'",
            [],
            |row| row.get(0),
        )
        .expect("the message");
    assert_eq!(handled, None, "the copy is the device record's to write");
    let _ = std::fs::remove_file(&path);
}

// ---------------------------------------------------------------------------------------------
// What reaches the network or asks the engine about: handed back to the backend unchanged, before
// anything is written. What the TypeScript throws on is answered in its words, and recorded
// (`ported-items-writes.json`, rust/W8.md LE-1).

/// The rows of a recorded case, by what it is called.
fn rows_of(what: &str) -> Value {
    let recorded = common::fixture(FIXTURE);
    recorded["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|case| case["what"] == what)
        .unwrap_or_else(|| panic!("no case {what}"))["tables"]
        .clone()
}

/// Each request, on the rows given and with `isReplica` answered as `replica` says, handed back
/// unchanged: the replay's marker, no push, no effect, and every table as it was.
async fn handed_back(tables: &Value, setup: &str, replica: bool, requests: &[Request]) {
    for request in requests {
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            register_functions(&connection).expect("functions");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, tables);
            connection.execute_batch(setup).expect("setup");
        }
        let names: Vec<String> = tables
            .as_object()
            .expect("tables")
            .keys()
            .cloned()
            .collect();
        let before = common::snapshot(
            &rusqlite::Connection::open(&path).expect("the file"),
            &names,
        );
        let asked = Arc::new(Asked {
            replica,
            made: common::Pushes::default(),
        });
        let router = ported::items_writes::register(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            Arc::new(Writer::new(
                path.clone(),
                Arc::new(common::Frozen(5)),
                Arc::clone(&asked) as Arc<dyn Pusher>,
            )),
        );
        let answer = router.dispatch(request.clone(), &common::Unreachable).await;
        assert_eq!(
            answer,
            json!({ "handedBackToTheBackend": request.channel }),
            "{request:?}"
        );
        assert!(
            asked.made.0.lock().expect("pushes").is_empty(),
            "{request:?}"
        );
        assert!(
            asked.made.1.lock().expect("effects").is_empty(),
            "{request:?}"
        );
        let after = common::snapshot(
            &rusqlite::Connection::open(&path).expect("the file"),
            &names,
        );
        let _ = std::fs::remove_file(&path);
        assert_eq!(before, after, "{request:?} wrote something");
    }
}

fn ask(channel: &str, payload: Value) -> Request {
    Request {
        window: "main".into(),
        channel: channel.into(),
        payload: Some(payload),
    }
}

const ITEM_1: &str = "01900000-0000-7000-8000-000000001001";
const ITEM_2: &str = "01900000-0000-7000-8000-000000001002";
const ITEM_4: &str = "01900000-0000-7000-8000-000000001004";
const TYPELESS: &str = "01900000-0000-7000-8000-000000001005";
const ITEM_12: &str = "01900000-0000-7000-8000-000000001012";
const GONE: &str = "01900000-0000-7000-8000-000000001fff";
const ANNA: &str = "01900000-0000-7000-8000-0000000000a1";
const NOBODY: &str = "01900000-0000-7000-8000-0000000000ff";

#[tokio::test]
async fn what_a_replica_asks_the_network_or_cannot_say_is_handed_back() {
    let desk = rows_of("an item claimed on a desktop");
    handed_back(
        &desk,
        "",
        true,
        &[
            // `knowAssignee` asks the organisation's list for a colleague with no row here.
            ask(
                "items:assign",
                json!({ "itemId": ITEM_1, "personId": NOBODY }),
            ),
            // `askTheRecord`'s `getItem` throws.
            ask("items:claim", json!({ "itemId": GONE })),
            ask(
                "items:takeOver",
                json!({ "itemId": TYPELESS, "fromPersonId": ANNA }),
            ),
            // `refusedEditOnReplica` judges an edit by the step's group and the record's hold.
            ask("items:update", json!({ "itemId": ITEM_1, "title": "x" })),
            ask("items:update", json!({ "itemId": ITEM_1 })),
        ],
    )
    .await;
    // A sign-in setting that is not a string is a value `getSetting` hands on uncast.
    for setting in [
        r#"INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES ('managed.personId', '7', 0);"#,
        r#"INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES ('managed.personId', 'null', 0);"#,
        r#"INSERT OR REPLACE INTO app_settings (key, value, updated_at) VALUES ('managed.personName', '{"a":1}', 0);"#,
    ] {
        handed_back(
            &desk,
            setting,
            true,
            &[
                ask("items:claim", json!({ "itemId": ITEM_1 })),
                ask(
                    "items:takeOver",
                    json!({ "itemId": ITEM_2, "fromPersonId": ANNA }),
                ),
            ],
        )
        .await;
    }
}

#[tokio::test]
async fn a_version_move_the_engine_must_judge_is_handed_back() {
    let desk = rows_of("an item claimed on a desktop");
    handed_back(
        &desk,
        "",
        false,
        &[
            // On a pipeline: `planVersionMove` files a version, and the engine is asked whether
            // a run is on the item.
            ask(
                "items:moveToVersion",
                json!({ "itemId": ITEM_1, "version": 1 }),
            ),
            ask(
                "items:moveToVersion",
                json!({ "itemId": ITEM_2, "version": 2, "comment": "go" }),
            ),
            // `getItem` finds none, and the handler throws.
            ask(
                "items:moveToVersion",
                json!({ "itemId": GONE, "version": 1 }),
            ),
            ask(
                "items:moveToVersion",
                json!({ "itemId": TYPELESS, "version": 1 }),
            ),
            // A version past a safe integer is the backend's zod to refuse.
            ask(
                "items:moveToVersion",
                json!({ "itemId": ITEM_12, "version": 1e300 }),
            ),
        ],
    )
    .await;
}

#[tokio::test]
async fn an_edit_of_anything_but_an_items_text_and_priority_is_handed_back() {
    let desk = rows_of("an item claimed on a desktop");
    handed_back(
        &desk,
        "",
        false,
        &[
            ask("items:update", json!({ "itemId": ITEM_1, "type": "bug" })),
            ask(
                "items:update",
                json!({ "itemId": ITEM_1, "title": "x", "jiraKey": null }),
            ),
            ask(
                "items:update",
                json!({ "itemId": ITEM_1, "acceptanceCriteria": ["a"] }),
            ),
            ask("items:update", json!({ "itemId": ITEM_1, "spec": {} })),
            ask(
                "items:update",
                json!({ "itemId": ITEM_1, "paths": ["/tmp/a"] }),
            ),
            ask(
                "items:update",
                json!({ "itemId": ITEM_1, "removeAttachmentIds": [] }),
            ),
            ask(
                "items:update",
                json!({ "itemId": ITEM_1, "addDependsOn": ["SHOP-2"] }),
            ),
            ask(
                "items:update",
                json!({ "itemId": ITEM_1, "baseBranch": "main" }),
            ),
            ask("items:update", json!({ "itemId": ITEM_1, "unknown": 1 })),
            // Who is asking is the door's: the record judges a browser's edit.
            ask(
                "items:update",
                json!({ "itemId": ITEM_1, "title": "x", "actingDeviceId": null }),
            ),
            // A payload the contract refuses, whose issues are the backend's zod's to list.
            ask("items:update", json!({})),
            ask("items:update", json!({ "itemId": 1 })),
            ask("items:update", json!({ "itemId": ITEM_1, "title": "" })),
            ask("items:update", json!({ "itemId": ITEM_1, "body": null })),
            ask("items:update", json!({ "itemId": ITEM_1, "priority": -1 })),
            ask("items:update", json!({ "itemId": ITEM_1, "priority": 1.5 })),
            ask("items:update", json!({ "itemId": ITEM_1, "priority": "1" })),
            ask(
                "items:update",
                json!({ "itemId": ITEM_4, "priority": 1e300 }),
            ),
        ],
    )
    .await;
}
