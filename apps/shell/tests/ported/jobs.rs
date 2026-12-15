//! The jobs group (rust/eo-core/src/ported/jobs.rs) against what the TypeScript backend answers and writes
//! (`ported-jobs.json` and `ported-jobs-writes.json`, recorded by
//! apps/desktop/src/main/shell/ported.jobs.test.ts): every call made with the clock stopped where
//! the recording stopped it, since a job's next run is counted from `Date.now()` and a write
//! stamps it.
//!
//! The writes' recording renames what a write mints: ids, and the webhook secret
//! `jobs:regenerateSecret` draws (32 random bytes in hex), wherever either appears. The replay
//! renames the shell's the same way, so each is held to being fresh and to standing where the
//! TypeScript put its own. What a solo desktop's recording cannot show is held here: the requests
//! a writer the core has not reached hands back (a placement, a watch job's resume), and a
//! replica's saves. What the core answers for them is `ported-jobs-beyond.json`'s (jobs_beyond.rs).

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use eo_shell::ported;
use eo_shell::ported::store::Store;
use eo_shell::ported::write::{Asked, Pusher, Writer};
use eo_shell::router::{Answer, Request, Router};
use serde_json::{Value, json};

use super::common;

#[tokio::test]
async fn the_jobs_answer_and_pause_as_the_typescript_backend_does() {
    common::replay_writes(
        "ported-jobs.json",
        &ported::jobs::CHANNELS,
        ported::jobs::register,
    )
    .await;
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// The 64-hex runs in a string, as `/[0-9a-f]{64}/g` finds them.
fn secrets_in(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut start = 0;
    while start + 64 <= bytes.len() {
        if bytes[start..start + 64]
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
        {
            found.push((start, start + 64));
            start += 64;
        } else {
            start += 1;
        }
    }
    found
}

/// Every string a case started from or was asked with, and every secret inside one.
fn known(value: &Value, strings: &mut HashSet<String>, secrets: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            strings.insert(text.clone());
            for (from, to) in secrets_in(text) {
                secrets.insert(text[from..to].to_owned());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| known(item, strings, secrets)),
        Value::Object(fields) => fields
            .values()
            .for_each(|item| known(item, strings, secrets)),
        _ => {}
    }
}

/// What was minted, renamed by order of first appearance: an id whole, a secret wherever it is.
struct Minted<'a> {
    strings: &'a HashSet<String>,
    secrets: &'a HashSet<String>,
    ids: Vec<String>,
    drawn: Vec<String>,
}

impl Minted<'_> {
    fn rename(&mut self, value: &Value) -> Value {
        match value {
            Value::String(text) if is_uuid(text) && !self.strings.contains(text) => {
                let index = self
                    .ids
                    .iter()
                    .position(|id| id == text)
                    .unwrap_or_else(|| {
                        self.ids.push(text.clone());
                        self.ids.len() - 1
                    });
                Value::String(format!("<minted {index}>"))
            }
            Value::String(text) => {
                let mut out = String::with_capacity(text.len());
                let mut at = 0;
                for (from, to) in secrets_in(text) {
                    let secret = &text[from..to];
                    out.push_str(&text[at..from]);
                    if self.secrets.contains(secret) {
                        out.push_str(secret);
                    } else {
                        let index = self
                            .drawn
                            .iter()
                            .position(|drawn| drawn == secret)
                            .unwrap_or_else(|| {
                                self.drawn.push(secret.to_owned());
                                self.drawn.len() - 1
                            });
                        out.push_str(&format!("<secret {index}>"));
                    }
                    at = to;
                }
                out.push_str(&text[at..]);
                Value::String(out)
            }
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| self.rename(item)).collect())
            }
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, item)| (key.clone(), self.rename(item)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
}

#[tokio::test]
async fn the_jobs_writes_write_answer_and_push_as_the_typescript_backend_does() {
    let recorded = common::fixture("ported-jobs-writes.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(!cases.is_empty(), "the writes record nothing");
    let mut seen = std::collections::BTreeSet::new();
    let mut drawn = 0;
    for case in cases {
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let pushes = Arc::new(common::Pushes::default());
        let writer = Arc::new(Writer::new(
            path.clone(),
            Arc::new(common::Frozen(case["now"].as_i64().expect("now"))),
            Arc::clone(&pushes) as Arc<dyn Pusher>,
        ));
        let router = ported::jobs::register(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            writer,
        );
        let (mut strings, mut secrets) = (HashSet::new(), HashSet::new());
        known(&case["tables"], &mut strings, &mut secrets);
        let mut got = Vec::new();
        let mut want = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            known(
                call.get("payload").unwrap_or(&Value::Null),
                &mut strings,
                &mut secrets,
            );
            let channel = call["channel"].as_str().expect("channel").to_owned();
            seen.insert(channel.clone());
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel,
                        payload: call.get("payload").cloned(),
                    },
                    &common::Unreachable,
                )
                .await;
            let made: Vec<Value> = std::mem::take(&mut *pushes.0.lock().expect("pushes"));
            let announced: Vec<Value> = std::mem::take(&mut *pushes.1.lock().expect("effects"));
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
        let mut ours = Minted {
            strings: &strings,
            secrets: &secrets,
            ids: Vec::new(),
            drawn: Vec::new(),
        };
        let got = ours.rename(&json!({ "calls": got, "after": after }));
        let mut theirs = Minted {
            strings: &strings,
            secrets: &secrets,
            ids: Vec::new(),
            drawn: Vec::new(),
        };
        let want = theirs.rename(&json!({ "calls": want, "after": case["after"] }));
        assert_eq!(got, want, "ported-jobs-writes.json, {}", case["what"]);
        assert_eq!(ours.drawn.len(), theirs.drawn.len());
        drawn += ours.drawn.len();
    }
    // Both secrets the recording drew were drawn here too.
    assert_eq!(drawn, 2);
    let mut ported: Vec<&str> = ported::jobs::WRITES.to_vec();
    ported.sort_unstable();
    assert_eq!(
        seen.iter().map(String::as_str).collect::<Vec<_>>(),
        ported,
        "ported-jobs-writes.json must record every write the group ports, and only those"
    );
}

#[test]
fn a_drawn_secret_is_64_hex_digits() {
    assert_eq!(secrets_in(&"a".repeat(64)), vec![(0, 64)]);
    assert_eq!(secrets_in(&"A".repeat(64)), Vec::<(usize, usize)>::new());
    assert_eq!(secrets_in(&format!("x{}y", "0".repeat(65))), vec![(1, 65)]);
}

// ── What goes back to the backend ───────────────────────────────────

const NOW: i64 = 1_750_000_000_000;
const PROJECT: &str = "01900000-0000-7000-8000-0000000000a1";
const PIPE: &str = "01900000-0000-7000-8000-0000000000b1";
const RETIRED_PIPE: &str = "01900000-0000-7000-8000-0000000000b2";
const STEP: &str = "01900000-0000-7000-8000-000000000801";
const RETIRED_STEP: &str = "01900000-0000-7000-8000-000000000802";
const MANUAL: &str = "01900000-0000-7000-8000-000000000201";
const WATCH: &str = "01900000-0000-7000-8000-000000000202";
const HOOK: &str = "01900000-0000-7000-8000-000000000203";
const SERVER: &str = "01900000-0000-7000-8000-000000000204";
const LOCAL_PERSON: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// A backend that answers `isReplica` as told, and keeps what was handed to it.
struct Backend {
    replica: bool,
    asked: Mutex<Vec<String>>,
    forwarded: Mutex<Vec<Request>>,
    pushed: Mutex<Vec<String>>,
}

impl Pusher for Backend {
    fn push(&self, channel: &str, _payload: Value) {
        self.pushed.lock().expect("pushes").push(channel.to_owned());
    }

    fn effect(&self, _effect: Value) {}

    fn ask(&self, question: &str, _args: Value) -> Asked {
        self.asked.lock().expect("asked").push(question.to_owned());
        let answer = match question {
            "isReplica" | "isProjectReplica" => Ok(Value::Bool(self.replica)),
            other => Err(format!("no answer to {other}")),
        };
        Box::pin(std::future::ready(answer))
    }

    fn forward(&self, request: Request) -> Answer {
        self.forwarded.lock().expect("forwarded").push(request);
        Box::pin(std::future::ready(
            json!({ "ok": true, "data": "the backend's" }),
        ))
    }
}

struct Setup {
    path: std::path::PathBuf,
    backend: Arc<Backend>,
    router: Router,
}

impl Setup {
    fn new(replica: bool) -> Self {
        let path = common::migrated_file();
        let connection = rusqlite::Connection::open(&path).expect("the file");
        let template = r#"{"type":"task","title":"t","body":null}"#;
        connection
            .execute_batch(&format!(
                "PRAGMA foreign_keys = OFF;
                 INSERT OR IGNORE INTO people (id, name, created_at) VALUES ('{LOCAL_PERSON}', 'You', 1);
                 INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES ('{PROJECT}', 'EO', 'EO', 1, 1);
                 INSERT INTO app_settings (key, value, updated_at) VALUES ('ui.activeProjectId', '\"{PROJECT}\"', 0);
                 INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, created_at)
                   VALUES ('01900000-0000-7000-8000-000000000901', '{PROJECT}', 'core', 'task', 'Task', 'Tasks', 0, 1);
                 INSERT INTO pipelines (id, name, entry_step_id, created_at, updated_at, webhook_unattended)
                   VALUES ('{PIPE}', 'Delivery', '{STEP}', 1, 1, 1);
                 INSERT INTO pipeline_steps (id, pipeline_id, position, name) VALUES ('{STEP}', '{PIPE}', 0, 'Do');
                 INSERT INTO pipelines (id, name, entry_step_id, created_at, updated_at)
                   VALUES ('{RETIRED_PIPE}', 'Old', '{RETIRED_STEP}', 1, 1);
                 INSERT INTO pipeline_steps (id, pipeline_id, position, name, retired_version)
                   VALUES ('{RETIRED_STEP}', '{RETIRED_PIPE}', 0, 'Was', 2);
                 INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, template, owner_id, paused_at, paused_reason, created_at, updated_at)
                   VALUES ('{MANUAL}', '{PROJECT}', 'Manual', '{{\"kind\":\"manual\"}}', '{PIPE}', '{template}', '{LOCAL_PERSON}', NULL, NULL, 1, 1),
                          ('{WATCH}', '{PROJECT}', 'Watch', '{{\"kind\":\"watch\",\"moduleId\":\"m\",\"everyMinutes\":5}}', '{PIPE}', '{template}', '{LOCAL_PERSON}', 7, 'by hand', 2, 2),
                          ('{HOOK}', '{PROJECT}', 'Hook', '{{\"kind\":\"webhook\",\"path\":\"deploys\",\"secret\":\"{secret}\"}}', '{PIPE}', '{template}', '{LOCAL_PERSON}', NULL, NULL, 3, 3);
                 INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, template, owner_id, runs_on, created_at, updated_at)
                   VALUES ('{SERVER}', '{PROJECT}', 'Server', '{{\"kind\":\"manual\"}}', '{RETIRED_PIPE}', '{template}', '{LOCAL_PERSON}', 'server', 4, 4);",
                secret = "s".repeat(40),
            ))
            .expect("rows");
        drop(connection);
        let backend = Arc::new(Backend {
            replica,
            asked: Mutex::new(Vec::new()),
            forwarded: Mutex::new(Vec::new()),
            pushed: Mutex::new(Vec::new()),
        });
        let writer = Arc::new(Writer::new(
            path.clone(),
            Arc::new(common::Frozen(NOW)),
            Arc::clone(&backend) as Arc<dyn Pusher>,
        ));
        let router = ported::jobs::register(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            writer,
        );
        Self {
            path,
            backend,
            router,
        }
    }

    async fn call(&self, channel: &str, payload: Value) -> Value {
        self.router
            .dispatch(
                Request {
                    window: "main".into(),
                    channel: channel.into(),
                    payload: Some(payload),
                },
                &common::Unreachable,
            )
            .await
    }

    fn forwarded(&self) -> Vec<(String, Option<Value>)> {
        self.backend
            .forwarded
            .lock()
            .expect("forwarded")
            .iter()
            .map(|request| (request.channel.clone(), request.payload.clone()))
            .collect()
    }

    /// Every row of the tables a write could touch, to show a hand-back wrote nothing.
    fn rows(&self) -> Value {
        common::snapshot(
            &rusqlite::Connection::open(&self.path).expect("the file"),
            &[
                "jobs".into(),
                "job_watch_states".into(),
                "pipelines".into(),
                "items".into(),
            ],
        )
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

const HANDED_BACK: fn() -> Value = || json!({ "ok": true, "data": "the backend's" });

#[tokio::test]
async fn without_the_core_a_placement_or_a_watch_kick_is_the_backends() {
    let setup = Setup::new(false);
    let before = setup.rows();
    let manual = json!({ "kind": "manual" });
    let asks = [
        // A place on a create, and a move on an update: the sign-in probes are the core's
        // (`Writer::on_reach`), and a writer the core has not reached hands them back.
        (
            "jobs:create",
            json!({ "name": "a", "trigger": manual, "runsOn": "device" }),
        ),
        (
            "jobs:update",
            json!({ "jobId": MANUAL, "runsOn": "server" }),
        ),
        (
            "jobs:update",
            json!({ "jobId": SERVER, "runsOn": "device" }),
        ),
        // Resuming a watch job kicks the intake loop the core runs.
        ("jobs:resume", json!({ "jobId": WATCH })),
    ];
    for (channel, payload) in &asks {
        assert_eq!(
            setup.call(channel, payload.clone()).await,
            HANDED_BACK(),
            "{channel} {payload}"
        );
    }
    let forwarded = setup.forwarded();
    assert_eq!(forwarded.len(), asks.len());
    for ((channel, payload), (handed, unchanged)) in asks.iter().zip(&forwarded) {
        assert_eq!(
            (channel.to_string(), Some(payload.clone())),
            (handed.clone(), unchanged.clone())
        );
    }
    assert_eq!(
        setup.rows(),
        before,
        "nothing is written before a hand-back"
    );
    assert!(setup.backend.pushed.lock().expect("pushes").is_empty());

    // What is answered here all the same: a place refused by its payload, a place a job is
    // already in, a watch trigger refused in zod's words, a watch save, an entry step that is
    // retired, and a job that is not watched resumed.
    let moon = setup
        .call(
            "jobs:create",
            json!({ "name": "a", "trigger": manual, "runsOn": "moon" }),
        )
        .await;
    assert_eq!(moon["ok"], json!(false), "{moon}");
    let bare_watch = setup
        .call(
            "jobs:create",
            json!({ "name": "a", "trigger": { "kind": "watch" } }),
        )
        .await;
    assert_eq!(bare_watch["ok"], json!(false), "{bare_watch}");
    let same = setup
        .call(
            "jobs:update",
            json!({ "jobId": SERVER, "runsOn": "server", "pipelineId": PIPE }),
        )
        .await;
    assert_eq!(same["data"]["job"]["runsOn"], json!("server"));
    let watched = setup
        .call("jobs:update", json!({ "jobId": WATCH, "name": "Renamed" }))
        .await;
    assert_eq!(watched["ok"], json!(true), "{watched}");
    let retired = setup
        .call(
            "jobs:create",
            json!({ "name": "a", "trigger": manual, "pipelineId": RETIRED_PIPE, "template": { "type": "task", "title": "t" } }),
        )
        .await;
    assert_eq!(retired["data"]["problem"], Value::Null, "{retired}");
    assert_eq!(retired["data"]["job"]["pipelineId"], json!(RETIRED_PIPE));
    let resumed = setup.call("jobs:resume", json!({ "jobId": MANUAL })).await;
    assert_eq!(resumed["data"]["job"]["id"], json!(MANUAL));
    assert_eq!(setup.forwarded().len(), asks.len());
}

#[tokio::test]
async fn on_a_replica_a_save_and_a_delete_ask_and_are_answered_here() {
    let setup = Setup::new(true);
    let saves = [
        ("jobs:update", json!({ "jobId": MANUAL, "name": "Renamed" })),
        ("jobs:regenerateSecret", json!({ "jobId": HOOK })),
        (
            "jobs:delete",
            json!({ "jobId": HOOK, "archiveItems": true }),
        ),
    ];
    for (channel, payload) in &saves {
        let answer = setup.call(channel, payload.clone()).await;
        assert_eq!(answer["ok"], json!(true), "{channel}: {answer}");
        assert_ne!(answer, HANDED_BACK(), "{channel}");
    }
    assert!(setup.forwarded().is_empty());
    assert_eq!(
        *setup.backend.asked.lock().expect("asked"),
        vec!["isReplica", "isReplica", "isReplica"]
    );
    let jobs = setup.rows()["jobs"].clone();
    let job = |id: &str| {
        jobs.as_array()
            .expect("jobs")
            .iter()
            .find(|job| job["id"] == id)
            .cloned()
            .expect("the job")
    };
    assert_eq!(job(MANUAL)["name"], json!("Renamed"));
    assert_eq!(
        job(HOOK)["deleted_at"],
        json!(NOW),
        "the hook job is deleted"
    );
    // A refused payload is refused here, before anything is asked.
    let refused = setup.call("jobs:delete", json!({ "jobId": 5 })).await;
    assert_eq!(refused["ok"], json!(false));
    assert_eq!(setup.backend.asked.lock().expect("asked").len(), 3);
    // A create writes no waiver, and asks nothing.
    let created = setup
        .call(
            "jobs:create",
            json!({ "name": "New", "trigger": { "kind": "manual" }, "pipelineId": PIPE, "template": { "type": "task", "title": "t" } }),
        )
        .await;
    assert_eq!(created["data"]["problem"], Value::Null);
    assert_eq!(setup.backend.asked.lock().expect("asked").len(), 3);
}

#[tokio::test]
async fn a_regenerated_secret_replaces_the_old_one_and_stops_it_working() {
    let setup = Setup::new(false);
    let first = setup
        .call("jobs:regenerateSecret", json!({ "jobId": HOOK }))
        .await;
    let second = setup
        .call("jobs:regenerateSecret", json!({ "jobId": HOOK }))
        .await;
    let secret = |answer: &Value| {
        answer["data"]["job"]["trigger"]["secret"]
            .as_str()
            .map(str::to_owned)
    };
    let (first, second) = (
        secret(&first).expect("a secret"),
        secret(&second).expect("a secret"),
    );
    for drawn in [&first, &second] {
        assert_eq!(drawn.len(), 64);
        assert!(
            drawn
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
    }
    assert_ne!(first, second);
    let stored = setup.rows()["jobs"]
        .as_array()
        .expect("jobs")
        .iter()
        .find(|job| job["id"] == HOOK)
        .map(|job| job["trigger"].clone())
        .expect("the hook");
    assert_eq!(
        stored,
        json!(format!(
            r#"{{"kind":"webhook","path":"deploys","secret":"{second}","mapping":{{"title":null,"body":null,"eventKey":null,"spec":{{}}}}}}"#
        ))
    );
}
