//! The agents writes (src/ported/agents_writes.rs) against what the TypeScript backend writes,
//! answers and pushes, recorded by `apps/desktop/src/main/shell/ported.agentsWrites.test.ts`.
//!
//! What a solo desktop's recording cannot show is held here: a published section's lock refuses
//! before the payload is read, an unlock goes to the backend, and a JSON column that does not
//! parse ends the write as the TypeScript's would.

use std::sync::{Arc, Mutex};

use super::common;

use eo_shell::ported;
use eo_shell::ported::store::Store;
use eo_shell::ported::write::{Asked, Pusher, Writer};
use eo_shell::router::{Answer, Fallback, Request, Router};
use serde_json::{Value, json};

#[tokio::test]
async fn the_agents_writes_write_answer_and_push_as_the_typescript_backend_does() {
    common::replay_writes(
        "ported-agents-writes.json",
        &ported::agents_writes::CHANNELS,
        ported::agents_writes::register,
    )
    .await;
}

const NOW: i64 = 1_750_000_000_000;
const AGENT: &str = "01970000-0000-7000-8000-00000000a001";
const REVIEW: &str = "01970000-0000-7000-8000-00000000e001";
const BAD: &str = "01970000-0000-7000-8000-00000000e004";

/// The refusal `sectionLockedRefusal` gives, as the backend would answer `sectionLock`.
fn refusal() -> Value {
    json!({
        "ok": false,
        "error": {
            "code": "section-locked",
            "message": "Your organisation manages this.",
            "lock": { "locked": true, "section": "packs", "publishedBy": "Ada" },
        },
    })
}

/// A backend that answers every `sectionLock` with `lock`, and keeps what it was asked and sent.
#[derive(Default)]
struct Backend {
    lock: Option<Value>,
    asked: Mutex<Vec<(String, Value)>>,
    pushed: Mutex<Vec<String>>,
}

impl Pusher for Backend {
    fn push(&self, channel: &str, _payload: Value) {
        self.pushed.lock().expect("pushes").push(channel.to_owned());
    }

    fn effect(&self, _effect: Value) {}

    fn ask(&self, question: &str, args: Value) -> Asked {
        self.asked
            .lock()
            .expect("asked")
            .push((question.to_owned(), args));
        let answer = match question {
            "sectionLock" => Ok(self.lock.clone().unwrap_or(Value::Null)),
            "isReplica" | "isProjectReplica" => Ok(Value::Bool(false)),
            other => Err(format!("no answer to {other}")),
        };
        Box::pin(std::future::ready(answer))
    }

    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        panic!("{} was handed back", request.channel)
    }
}

/// What reached the backend instead of being answered here.
#[derive(Default)]
struct Forwarded(Mutex<Vec<Request>>);

impl Fallback for Forwarded {
    fn forward(&self, request: Request) -> Answer {
        self.0.lock().expect("forwarded").push(request);
        Box::pin(std::future::ready(
            json!({ "ok": true, "data": "the backend's" }),
        ))
    }
}

/// A migrated database file holding `rows`, and the group's channels over it.
struct Setup {
    path: std::path::PathBuf,
    backend: Arc<Backend>,
    router: Router,
}

impl Setup {
    fn new(lock: Option<Value>, rows: &str) -> Self {
        let path = common::migrated_file();
        let connection = rusqlite::Connection::open(&path).expect("the file");
        connection
            .execute_batch(&format!("PRAGMA foreign_keys = OFF; {rows}"))
            .expect("rows");
        drop(connection);
        let backend = Arc::new(Backend {
            lock,
            ..Backend::default()
        });
        let writer = Arc::new(Writer::new(
            path.clone(),
            Arc::new(common::Frozen(NOW)),
            Arc::clone(&backend) as Arc<dyn Pusher>,
        ));
        let router = ported::agents_writes::register(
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

    async fn call(&self, channel: &str, payload: Option<Value>, fallback: &dyn Fallback) -> Value {
        self.router
            .dispatch(
                Request {
                    window: "main".into(),
                    channel: channel.into(),
                    payload,
                },
                fallback,
            )
            .await
    }

    fn count(&self, sql: &str) -> i64 {
        rusqlite::Connection::open(&self.path)
            .expect("the file")
            .query_row(sql, [], |row| row.get(0))
            .expect("a count")
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn skill(id: &str, slug: &str, files: &str) -> String {
    format!(
        "INSERT INTO skills (id, slug, name, description, body, files, scope, created_at, updated_at) \
         VALUES ('{id}', '{slug}', 'A skill', 'When.', 'Do it.', '{files}', 'global', 1000, 2000);"
    )
}

fn agent() -> String {
    format!(
        "INSERT INTO agents (id, name, role, provider, model, instructions, config, enabled) \
         VALUES ('{AGENT}', 'Implementer', 'implementer', 'test', 'a-model', 'Do the work.', '{{}}', 1);"
    )
}

const INTERNAL: &str = "Internal error";

#[tokio::test]
async fn a_published_section_refuses_before_the_payload_is_read() {
    let setup = Setup::new(
        Some(refusal()),
        &format!("{}{}", agent(), skill(REVIEW, "review", "[]")),
    );
    let unreachable = common::Unreachable;
    let asks: [(&str, Option<Value>); 6] = [
        ("skills:setEnabled", None),
        (
            "skills:setEnabled",
            Some(
                json!({ "id": REVIEW, "enabled": false, "actingAgentId": AGENT, "pathsFrom": "/", "keep": 1 }),
            ),
        ),
        ("skills:archive", Some(json!(null))),
        ("skills:setLocked", Some(json!({ "id": 5, "locked": true }))),
        ("agentAttachments:set", Some(json!({}))),
        (
            "agentAttachments:set",
            Some(json!({ "agentId": AGENT, "kind": "skill", "id": REVIEW, "attached": true })),
        ),
    ];
    for (channel, payload) in asks {
        assert_eq!(
            setup.call(channel, payload, &unreachable).await,
            refusal(),
            "{channel}"
        );
    }
    let asked = setup.backend.asked.lock().expect("asked").clone();
    assert_eq!(asked.len(), 6);
    assert!(asked.iter().all(|(question, _)| question == "sectionLock"));
    // Asked with the payload as the door hands it on: what only a door may stamp taken off.
    assert_eq!(
        asked[0].1,
        json!({ "channel": "skills:setEnabled", "payload": null })
    );
    assert_eq!(
        asked[1].1,
        json!({ "channel": "skills:setEnabled", "payload": { "id": REVIEW, "enabled": false, "keep": 1 } })
    );
    assert!(setup.backend.pushed.lock().expect("pushes").is_empty());
    assert_eq!(setup.count("SELECT count(*) FROM skill_versions"), 0);
    assert_eq!(setup.count("SELECT count(*) FROM agent_skills"), 0);
    assert_eq!(
        setup.count(&format!("SELECT enabled FROM skills WHERE id = '{REVIEW}'")),
        1
    );
}

#[tokio::test]
async fn an_unlock_is_the_backends_and_a_lock_is_answered_here() {
    let setup = Setup::new(None, &skill(REVIEW, "review", "[]"));
    let forwarded = Forwarded::default();
    let unlock = json!({ "id": REVIEW, "locked": false, "actingAgentId": AGENT });
    assert_eq!(
        setup
            .call("skills:setLocked", Some(unlock.clone()), &forwarded)
            .await,
        json!({ "ok": true, "data": "the backend's" })
    );
    // Handed on unchanged, for the backend's own door to read.
    let reached = forwarded.0.lock().expect("forwarded").clone();
    assert_eq!(reached.len(), 1);
    assert_eq!(reached[0].payload, Some(unlock));
    assert!(setup.backend.asked.lock().expect("asked").is_empty());

    let locked = setup
        .call(
            "skills:setLocked",
            Some(json!({ "id": REVIEW, "locked": true })),
            &forwarded,
        )
        .await;
    assert_eq!(locked["ok"], json!(true));
    assert_eq!(locked["data"]["skill"]["locked"], json!(true));
    assert_eq!(forwarded.0.lock().expect("forwarded").len(), 1);
    assert_eq!(
        setup.count("SELECT count(*) FROM skill_versions WHERE action = 'lock'"),
        1
    );
}

#[tokio::test]
async fn a_skill_whose_files_do_not_parse_is_not_written() {
    let setup = Setup::new(
        None,
        &format!("{}{}", agent(), skill(REVIEW, "review", "[nope")),
    );
    let unreachable = common::Unreachable;
    for (channel, payload) in [
        (
            "skills:setEnabled",
            json!({ "id": REVIEW, "enabled": false }),
        ),
        ("skills:archive", json!({ "id": REVIEW })),
        ("skills:setLocked", json!({ "id": REVIEW, "locked": true })),
        (
            "agentAttachments:set",
            json!({ "agentId": AGENT, "kind": "skill", "id": REVIEW, "attached": true }),
        ),
    ] {
        let answer = setup.call(channel, Some(payload), &unreachable).await;
        assert_eq!(
            answer,
            json!({ "ok": false, "error": { "message": INTERNAL } }),
            "{channel}"
        );
    }
    assert!(setup.backend.pushed.lock().expect("pushes").is_empty());
    assert_eq!(setup.count("SELECT count(*) FROM skill_versions"), 0);
    assert_eq!(setup.count("SELECT count(*) FROM agent_skills"), 0);
    assert_eq!(
        setup
            .count("SELECT revision FROM agents WHERE id = '01970000-0000-7000-8000-00000000a001'"),
        0
    );
    assert_eq!(
        setup.count(
            "SELECT count(*) FROM skills WHERE archived_at IS NULL AND enabled = 1 AND locked = 0 AND id = '01970000-0000-7000-8000-00000000e001'"
        ),
        1
    );
}

#[tokio::test]
async fn another_rows_json_ends_a_tick_after_it_is_written() {
    // `getAgentAttachments` reads every catalogue row after the tick, each statement of the
    // TypeScript its own: the tick stays, the answer is the error, and nothing is announced.
    let setup = Setup::new(
        None,
        &format!(
            "{}{}{}",
            agent(),
            skill(REVIEW, "review", "[]"),
            skill(BAD, "bad", "[nope")
        ),
    );
    let answer = setup
        .call(
            "agentAttachments:set",
            Some(json!({ "agentId": AGENT, "kind": "skill", "id": REVIEW, "attached": true })),
            &common::Unreachable,
        )
        .await;
    assert_eq!(
        answer,
        json!({ "ok": false, "error": { "message": INTERNAL } })
    );
    assert!(setup.backend.pushed.lock().expect("pushes").is_empty());
    assert_eq!(setup.count("SELECT count(*) FROM agent_skills"), 1);
    assert_eq!(
        setup
            .count("SELECT revision FROM agents WHERE id = '01970000-0000-7000-8000-00000000a001'"),
        1
    );

    let config = Setup::new(
        None,
        &format!(
            "{}{}UPDATE agents SET config = '{{nope';",
            agent(),
            skill(REVIEW, "review", "[]")
        ),
    );
    let answer = config
        .call(
            "agentAttachments:set",
            Some(json!({ "agentId": AGENT, "kind": "skill", "id": REVIEW, "attached": true })),
            &common::Unreachable,
        )
        .await;
    assert_eq!(
        answer,
        json!({ "ok": false, "error": { "message": INTERNAL } })
    );
    assert_eq!(config.count("SELECT count(*) FROM agent_skills"), 0);

    // A server's JSON columns are parsed as `getMcpServer` reads the row: before the tick when it
    // is the one ticked, after it when it is another.
    let servers = Setup::new(
        None,
        &format!(
            "{}INSERT INTO mcp_servers (id, name, transport, headers, created_at, updated_at) \
             VALUES ('{BAD}', 'bad', 'stdio', '{{nope', 1, 2), ('{REVIEW}', 'good', 'stdio', '{{}}', 1, 2);",
            agent()
        ),
    );
    for (server, ticked) in [(BAD, 0), (REVIEW, 1)] {
        let answer = servers
            .call(
                "agentAttachments:set",
                Some(json!({ "agentId": AGENT, "kind": "mcpServer", "id": server, "attached": true })),
                &common::Unreachable,
            )
            .await;
        assert_eq!(
            answer,
            json!({ "ok": false, "error": { "message": INTERNAL } })
        );
        assert_eq!(
            servers.count("SELECT count(*) FROM agent_mcp_servers"),
            ticked
        );
    }
    assert!(servers.backend.pushed.lock().expect("pushes").is_empty());
}
