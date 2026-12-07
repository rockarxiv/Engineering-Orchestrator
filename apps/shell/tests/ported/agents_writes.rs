//! The agents writes (rust/eo-core/src/ported/agents_writes.rs) against what the TypeScript backend writes,
//! answers and pushes, recorded by `apps/desktop/src/main/shell/ported.agentsWrites.test.ts`.
//!
//! What a solo desktop's recording cannot show is held here: a published section's lock refuses
//! before the payload is read, a role action save this cannot vouch ajv compiles goes to the
//! backend, and a JSON column that does not parse ends the write as the TypeScript's would.

use std::sync::{Arc, Mutex};

use super::common;

use eo_shell::ported;
use eo_shell::ported::store::Store;
use eo_shell::ported::write::{Asked, Pusher, Writer};
use eo_shell::router::{Fallback, Request, Router};
use serde_json::{Value, json};

/// Both halves of the group: the channels [`ported::agents_writes::register`] answers, and
/// `agents:customise`, which reads the role prompts the recording carries (`prompts`), written
/// where the replay can hand the directory in, as the recorder handed its own to the backend.
fn register_with_recorded_prompts(
    router: Router,
    store: Arc<Store>,
    writer: Arc<Writer>,
) -> Router {
    static PROMPTS: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let dir = PROMPTS.get_or_init(|| {
        let dir =
            std::env::temp_dir().join(format!("eo-ported-writes-prompts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a prompts directory");
        let recorded = common::fixture("ported-agents-writes.json");
        for (file, text) in recorded["prompts"].as_object().expect("prompts") {
            std::fs::write(dir.join(file), text.as_str().expect("a prompt"))
                .expect("a prompt file");
        }
        dir
    });
    let router = ported::agents_writes::register(router, Arc::clone(&store), Arc::clone(&writer));
    ported::agents_writes::register_prompted(router, store, writer, dir.clone())
}

#[tokio::test]
async fn the_agents_writes_write_answer_and_push_as_the_typescript_backend_does() {
    let channels: Vec<&str> = ported::agents_writes::CHANNELS
        .iter()
        .chain(ported::agents_writes::PROMPTED_CHANNELS.iter())
        .copied()
        .collect();
    common::replay_writes(
        "ported-agents-writes.json",
        &channels,
        register_with_recorded_prompts,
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
    /// The one channel `lock` refuses, where it refuses one alone.
    lock_channel: Option<&'static str>,
    asked: Mutex<Vec<(String, Value)>>,
    pushed: Mutex<Vec<String>>,
    handed: Mutex<Vec<Request>>,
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
            .push((question.to_owned(), args.clone()));
        let answer = match question {
            "sectionLock" => Ok(match self.lock_channel {
                Some(only) if args["channel"] != only => Value::Null,
                _ => self.lock.clone().unwrap_or(Value::Null),
            }),
            "isReplica" | "isProjectReplica" => Ok(Value::Bool(false)),
            other => Err(format!("no answer to {other}")),
        };
        Box::pin(std::future::ready(answer))
    }

    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        self.handed.lock().expect("handed").push(request);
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
        Self::locking(lock, None, rows)
    }

    fn locking(lock: Option<Value>, lock_channel: Option<&'static str>, rows: &str) -> Self {
        let path = common::migrated_file();
        let connection = rusqlite::Connection::open(&path).expect("the file");
        connection
            .execute_batch(&format!("PRAGMA foreign_keys = OFF; {rows}"))
            .expect("rows");
        drop(connection);
        let backend = Arc::new(Backend {
            lock,
            lock_channel,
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
            Arc::clone(&writer),
        );
        let prompts = std::env::temp_dir().join(format!(
            "eo-ported-writes-own-prompts-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&prompts).expect("a prompts directory");
        for file in ["implementer.md", "reviewer.md", "system-agent.md"] {
            std::fs::write(prompts.join(file), "A prompt.").expect("a prompt file");
        }
        // The router's door asks the lock before a handler runs, as the shell builds it (W8 M1a).
        let door = Arc::new(eo_shell::core::door::Locks(Arc::clone(&writer)));
        let router = ported::agents_writes::register_prompted(
            router,
            Arc::new(Store::new(path.clone())),
            writer,
            prompts,
        )
        .with_door(door);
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
    let asks: [(&str, Option<Value>); 11] = [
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
        (
            "skills:setLocked",
            Some(json!({ "id": REVIEW, "locked": false })),
        ),
        ("skills:save", Some(json!({ "name": 1 }))),
        (
            "roleActions:save",
            Some(
                json!({ "role": "qa", "action": "check", "results": [{ "key": "done" }], "fields": { "properties": { "a": { "pattern": "[" } } } }),
            ),
        ),
        ("roleActions:delete", None),
        ("agents:customise", Some(json!({ "agentId": AGENT }))),
    ];
    for (channel, payload) in asks {
        assert_eq!(
            setup.call(channel, payload, &unreachable).await,
            refusal(),
            "{channel}"
        );
    }
    let asked = setup.backend.asked.lock().expect("asked").clone();
    assert_eq!(asked.len(), 11);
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
    assert!(setup.backend.handed.lock().expect("handed").is_empty());
    assert_eq!(setup.count("SELECT count(*) FROM skill_versions"), 0);
    assert_eq!(setup.count("SELECT count(*) FROM agent_skills"), 0);
    assert_eq!(
        setup.count(&format!("SELECT enabled FROM skills WHERE id = '{REVIEW}'")),
        1
    );
}

#[tokio::test]
async fn an_unlock_and_a_lock_are_both_answered_here() {
    let setup = Setup::new(None, &skill(REVIEW, "review", "[]"));
    let unreachable = common::Unreachable;
    for (locked, action) in [(true, "lock"), (false, "unlock")] {
        let answer = setup
            .call(
                "skills:setLocked",
                Some(json!({ "id": REVIEW, "locked": locked, "actingAgentId": AGENT })),
                &unreachable,
            )
            .await;
        assert_eq!(answer["ok"], json!(true));
        assert_eq!(answer["data"]["skill"]["locked"], json!(locked));
        assert_eq!(
            setup.count(&format!(
                "SELECT count(*) FROM skill_versions WHERE action = '{action}' AND author_kind = 'person'"
            )),
            1
        );
    }
    assert!(setup.backend.handed.lock().expect("handed").is_empty());
}

#[tokio::test]
async fn a_held_copy_that_does_not_parse_ends_an_unlock_after_it_is_written() {
    // `releaseHeldSkillCopies` reads the held copies after the unlock committed: the unlock stays,
    // the answer is the error, and nothing is announced.
    let setup = Setup::new(
        None,
        &format!(
            "{}UPDATE skills SET locked = 1; INSERT INTO held_skill_copies (skill_id, copy, project_id, problem, held_at) VALUES ('{BAD}', '{{nope', NULL, 'Held.', 1);",
            skill(REVIEW, "review", "[]")
        ),
    );
    let answer = setup
        .call(
            "skills:setLocked",
            Some(json!({ "id": REVIEW, "locked": false })),
            &common::Unreachable,
        )
        .await;
    assert_eq!(
        answer,
        json!({ "ok": false, "error": { "message": INTERNAL } })
    );
    assert!(setup.backend.pushed.lock().expect("pushes").is_empty());
    assert_eq!(setup.count("SELECT locked FROM skills"), 0);
    assert_eq!(setup.count("SELECT count(*) FROM held_skill_copies"), 1);
}

#[tokio::test]
async fn a_role_action_save_ajv_must_judge_goes_to_the_backend() {
    let setup = Setup::new(
        None,
        "INSERT INTO action_definitions (id, role, action, description, results, fields, created_at, updated_at) \
         VALUES ('01970000-0000-7000-8000-00000000f001', 'qa', 'check', 'Checks.', '[{\"key\":\"done\",\"label\":\"Done\",\"meaning\":\"\"}]', \
         '{\"properties\":{\"code\":{\"type\":\"string\",\"pattern\":\"^(?=A)\"}}}', 1, 2);",
    );
    let unreachable = common::Unreachable;
    let handed_back = [
        // Fields the core's judge does not read (W8 LD-3): whether ajv compiles them is ajv's to
        // say. What it reads — a pattern, a `$ref`, ajv's refusals — is recorded.
        json!({ "role": "qa", "action": "audit", "results": [{ "key": "done" }], "fields": { "properties": { "code": { "type": "string", "pattern": "(?<=a)b" } } } }),
        json!({ "role": "qa", "action": "audit", "results": [], "fields": { "$schema": "http://json-schema.org/draft-07/schema#" } }),
        json!({ "role": "qa", "action": "audit", "results": [{ "key": "done" }], "fields": { "$id": "https://example.com/fields" } }),
        json!({ "role": "qa", "action": "audit", "results": [{ "key": "done" }], "fields": { "unevaluatedProperties": false } }),
        // A setting alone, for a pair only the role's own definition makes an action, whose
        // answer document only ajv can say compiles.
        json!({ "role": " qa ", "action": "check", "learningReview": false }),
    ];
    for payload in &handed_back {
        assert_eq!(
            setup
                .call("roleActions:save", Some(payload.clone()), &unreachable)
                .await,
            json!({ "ok": true, "data": "the backend's" }),
            "{payload}"
        );
    }
    let handed = setup.backend.handed.lock().expect("handed").clone();
    assert_eq!(handed.len(), handed_back.len());
    assert!(
        handed
            .iter()
            .all(|request| request.channel == "roleActions:save")
    );
    // Asked the lock first, as the backend will ask it again.
    assert_eq!(
        setup.backend.asked.lock().expect("asked").len(),
        handed_back.len()
    );
    assert!(setup.backend.pushed.lock().expect("pushes").is_empty());
    assert_eq!(setup.count("SELECT count(*) FROM action_definitions"), 1);
    assert_eq!(setup.count("SELECT count(*) FROM action_settings"), 0);

    // A pair a pack ships is an action whatever the role defines, and is answered here.
    let answer = setup
        .call(
            "roleActions:save",
            Some(json!({ "role": "qa", "action": "review", "learningReview": false })),
            &unreachable,
        )
        .await;
    assert_eq!(answer["data"]["saved"], json!(true));
    assert_eq!(answer["data"]["learningReview"], json!(false));
    assert_eq!(
        setup.backend.handed.lock().expect("handed").len(),
        handed_back.len()
    );
}

#[tokio::test]
async fn another_definitions_json_ends_a_role_action_save() {
    // `registryForProject` reads every definition: one that does not parse throws, before a
    // setting alone is written and after a definition is.
    let setup = Setup::new(
        None,
        "INSERT INTO action_definitions (id, role, action, description, results, fields, created_at, updated_at) \
         VALUES ('01970000-0000-7000-8000-00000000f001', 'qa', 'broken', '', '[nope', '{}', 1, 2);",
    );
    let unreachable = common::Unreachable;
    for payload in [
        json!({ "role": "qa", "action": "review", "learningReview": false }),
        json!({ "role": "qa", "action": "check", "results": [{ "key": "done" }] }),
    ] {
        assert_eq!(
            setup
                .call("roleActions:save", Some(payload), &unreachable)
                .await,
            json!({ "ok": false, "error": { "message": INTERNAL } })
        );
    }
    assert!(setup.backend.pushed.lock().expect("pushes").is_empty());
    assert_eq!(setup.count("SELECT count(*) FROM action_settings"), 0);
    assert_eq!(
        setup.count("SELECT count(*) FROM action_definitions WHERE action = 'check'"),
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

const PROJECT: &str = "01970000-0000-7000-8000-00000000f010";
const PIPELINE: &str = "01970000-0000-7000-8000-00000000f020";

/// A global implementer, a project, and a step of the project's pipeline naming the agent.
fn staffed() -> String {
    format!(
        "{}INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES ('{PROJECT}', 'Alpha', 'ALPHA', 1, 1); \
         INSERT INTO pipelines (id, name, position, project_id, created_at, updated_at) VALUES ('{PIPELINE}', 'Delivery', 0, '{PROJECT}', 1, 1); \
         INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, is_terminal) \
         VALUES ('01970000-0000-7000-8000-00000000f030', '{PIPELINE}', 0, 'Build', 'agent', '{AGENT}', 'implement', 0);",
        agent()
    )
}

#[tokio::test]
async fn a_copy_that_would_rewrite_a_managed_pipeline_is_refused_with_its_lock() {
    let setup = Setup::locking(Some(refusal()), Some("pipeline:save"), &staffed());
    let answer = setup
        .call(
            "agents:customise",
            Some(json!({ "agentId": AGENT, "projectId": PROJECT })),
            &common::Unreachable,
        )
        .await;
    assert_eq!(
        answer,
        json!({
            "ok": true,
            "data": {
                "saved": false,
                "agent": null,
                "problem": "The packs section is managed by your organisation. Ada published it. A copy of Implementer for Alpha would change \"Build\" on Delivery to name the copy, and that step's pipeline is your administrator's to change, so nothing was copied.",
                "changedSteps": [],
                "locked": { "locked": true, "section": "packs", "publishedBy": "Ada" },
            },
        })
    );
    let asked = setup.backend.asked.lock().expect("asked").clone();
    assert_eq!(
        asked
            .iter()
            .map(|(_, args)| args["channel"].clone())
            .collect::<Vec<_>>(),
        [json!("agents:customise"), json!("pipeline:save")]
    );
    assert_eq!(asked[1].1["payload"], json!({ "pipelineId": PIPELINE }));
    assert!(setup.backend.pushed.lock().expect("pushes").is_empty());
    assert_eq!(
        setup.count("SELECT count(*) FROM agents WHERE project_id IS NOT NULL"),
        0
    );
}

#[tokio::test]
async fn a_policy_whose_servers_this_cannot_read_leaves_the_copy_to_the_backend() {
    // Whether `OrganisationPolicySchema` reads the policy at all turns on its MCP server
    // definitions, read as the connectors read them; a URL whose host is not ASCII turns on
    // UTS 46, which only the backend's `URL` judges (rust/W8.md LE-1 left that one).
    let setup = Setup::new(
        None,
        &format!(
            "{}INSERT INTO app_settings (key, value, updated_at) VALUES ('policy.published', \
             '{{\"allowedBackends\":[\"codex\"],\"mcpServers\":[{{\"id\":\"s\",\"name\":\"S\",\
             \"config\":{{\"transport\":\"http\",\"url\":\"https://b\u{fc}cher.example/mcp\",\
             \"headers\":{{}},\"auth\":{{\"kind\":\"none\"}}}}}}]}}', 0);",
            staffed()
        ),
    );
    let payload = json!({ "agentId": AGENT, "projectId": PROJECT });
    assert_eq!(
        setup
            .call(
                "agents:customise",
                Some(payload.clone()),
                &common::Unreachable
            )
            .await,
        json!({ "ok": true, "data": "the backend's" })
    );
    let handed = setup.backend.handed.lock().expect("handed").clone();
    assert_eq!(handed.len(), 1);
    assert_eq!(handed[0].payload, Some(payload));
    assert!(setup.backend.pushed.lock().expect("pushes").is_empty());
    assert_eq!(
        setup.count("SELECT count(*) FROM agents WHERE project_id IS NOT NULL"),
        0
    );
    assert_eq!(
        setup.count("SELECT count(*) FROM pipeline_steps WHERE agent_id = '01970000-0000-7000-8000-00000000a001'"),
        1
    );
}
