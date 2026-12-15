//! The MCP hosts' own rules, beside `apps/shell/tests/ported/mcp.rs`'s replay of what the TypeScript served:
//! what `mcpHost/invariants.test.ts` holds of the TypeScript, lifted (the host writes no domain
//! data and moves no item), and invariant 11's half that is the host's: the administrative host
//! answers a bearer only while a lease names it, a lease is made only by `core.mcp.adminLease`,
//! letting it go closes what it opened, and neither listener offers the other's tools.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::catalog::{Audience, catalog};
use super::{Config, NAME, Routed, install};
use crate::core::actor::{self, Config as CoreConfig, Core, CoreHandle};
use crate::core::bus::Relay;
use crate::core::clock::{Clock, ManualClock};
use crate::core::ids::Sequential;
use crate::core::owns::RustOwns;
use crate::link::Keychain;
use crate::ported::store::Store;
use crate::ported::write::{Asked, Pusher, Writer};
use crate::router::{Answer, Request};

// ── What invariants.test.ts holds, over this directory ───────────────────

/// Source with its comments taken out, so explaining a rule is not breaking it.
fn without_comments(source: &str) -> String {
    // Line comments first: a doc comment may name `prompts/*` without opening a block.
    let lines: String = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = String::new();
    let mut rest = lines.as_str();
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start..]
            .find("*/")
            .map_or("", |end| &rest[start + end + 2..]);
    }
    out.push_str(rest);
    out
}

/// A write to the database, or the one function only the engine may call.
fn writes(code: &str) -> bool {
    let upper = code.to_ascii_uppercase();
    ["INSERT INTO", "UPDATE ", "DELETE FROM", "REPLACE INTO"]
        .iter()
        .any(|verb| upper.contains(verb))
        || code.contains("transition_item")
        || code.contains("transitionItem")
        || code.contains(".write(|")
        || code.contains("set_setting(")
        || code.contains("ported::items_writes")
        || code.contains("ported::agents_writes")
}

/// The files under `dir` that write, `allowed` apart: `mod.rs`, which stores the server's own
/// switches and port (`gate.ts`'s row, which no handler owns), and `alias_use.rs`, which stores
/// which name each outside client last called (`aliasUse.ts`'s, allowed by `invariants.test.ts` on
/// the same grounds), and nothing else.
fn direct_writers(dir: &Path, allowed: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("the directory")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        if !name.ends_with(".rs") || name == "tests.rs" || allowed.contains(&name.as_str()) {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("the source");
        if writes(&without_comments(&source)) {
            found.push(name);
        }
    }
    found
}

#[test]
fn no_file_of_the_mcp_host_writes_to_the_database_but_the_gates_own_settings() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/core/mcp");
    assert_eq!(
        direct_writers(&dir, &["mod.rs", "alias_use.rs"]),
        Vec::<String>::new()
    );
    // And `alias_use.rs` writes only its own setting.
    let alias_use =
        without_comments(&std::fs::read_to_string(dir.join("alias_use.rs")).expect("alias_use.rs"));
    assert!(!alias_use.contains("INSERT") && !alias_use.contains("transition_item"));
    assert_eq!(alias_use.matches("set_setting(").count(), 1);
    assert_eq!(alias_use.matches("ALIAS_USE_KEY, &next").count(), 1);
    // And the one that may writes only the server's own three settings.
    let module = without_comments(&std::fs::read_to_string(dir.join("mod.rs")).expect("mod.rs"));
    assert!(
        !module.contains("INSERT")
            && !module.contains("UPDATE ")
            && !module.contains("transition_item")
    );
    assert_eq!(
        module.matches("set_setting(").count(),
        1,
        "one place stores a setting: `writeMcpConfig`'s"
    );
}

#[test]
fn the_scanner_catches_a_write_and_leaves_one_that_is_only_described() {
    let dir = std::env::temp_dir().join(format!("eo-mcp-invariant-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory");
    for (name, text) in [
        (
            "sneaky.rs",
            "fn f(c: &Connection) { c.execute(\"UPDATE items SET step_id = 'x'\", []); }",
        ),
        (
            "transition.rs",
            "fn f() { transition_item(&db, item, step); }",
        ),
        ("writer.rs", "fn f(w: &Writer) { w.write(|t| Ok(())); }"),
        (
            "reads.rs",
            "fn f(c: &Connection) { c.query_row(\"SELECT id FROM items\", [], |r| r.get(0)); }",
        ),
        (
            "documented.rs",
            "// This module never runs UPDATE items or calls transition_item.\nfn f() {}\n",
        ),
        (
            "maps.rs",
            "fn f() { sessions.remove(id); leases.borrow_mut().remove(token); }",
        ),
    ] {
        std::fs::write(dir.join(name), text).expect("written");
    }
    assert_eq!(
        direct_writers(&dir, &[]),
        ["sneaky.rs", "transition.rs", "writer.rs"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ── The two audiences ───────────────────────────────────────────────────

#[test]
fn neither_listener_offers_the_others_tools() {
    let catalog = catalog();
    assert!(!catalog.tools.is_empty(), "catalog.json is read");
    for dangerous in [false, true] {
        let external: Vec<&str> = catalog
            .tools_for(dangerous, Audience::External)
            .map(|tool| tool.name.as_str())
            .collect();
        let admin: Vec<&str> = catalog
            .tools_for(dangerous, Audience::Admin)
            .map(|tool| tool.name.as_str())
            .collect();
        for tool in &catalog.tools {
            if tool.admin_only {
                assert!(
                    !external.contains(&tool.name.as_str()),
                    "{} is the admin host's only",
                    tool.name
                );
            }
            if tool.person_only || tool.external_only {
                assert!(
                    !admin.contains(&tool.name.as_str()),
                    "{} is not the admin host's",
                    tool.name
                );
            }
        }
        assert!(admin.contains(&"view_current") && !external.contains(&"view_current"));
    }
    // The admin host is ungated: every destructive tool it may offer, it offers.
    let gated = catalog
        .tools
        .iter()
        .filter(|tool| tool.dangerous && tool.offered(Audience::Admin))
        .count();
    assert!(gated > 0);
    assert_eq!(
        catalog.tools_for(true, Audience::Admin).count(),
        catalog
            .tools
            .iter()
            .filter(|tool| tool.offered(Audience::Admin))
            .count()
    );
    assert_eq!(catalog.admin_name, "eo_admin");
    assert_eq!(catalog.external_name, "eo");
}

// ── The administrative host's leases ────────────────────────────────────

struct Nowhere;

impl Pusher for Nowhere {
    fn push(&self, _: &str, _: Value) {}
    fn effect(&self, _: Value) {}
    fn ask(&self, question: &str, args: Value) -> Asked {
        let echoed = json!({ "content": [{ "type": "text", "text": format!("{question} {args}") }], "isError": false });
        Box::pin(async move { Ok(echoed) })
    }
    fn forward(&self, request: Request) -> Answer {
        panic!("{} reached the backend", request.channel);
    }
}

impl Relay for Nowhere {
    fn effect(&self, _: Value) {}
}

struct Hosted {
    handle: CoreHandle,
    core: Rc<Core>,
    data: PathBuf,
}

fn hosted(name: &str) -> (Hosted, actor::Inbox) {
    let data = std::env::temp_dir().join(format!("eo-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).expect("a data directory");
    let database = data.join("eo.db");
    rusqlite::Connection::open(&database)
        .and_then(|connection| {
            connection.execute_batch(
                "CREATE TABLE app_settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL, updated_at INTEGER NOT NULL);",
            )
        })
        .expect("the settings table");
    let clock = Arc::new(ManualClock::new(1_800_000_000_000));
    let core = Core::new(CoreConfig {
        owns: RustOwns::of([NAME]),
        ids: Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>)),
        relay: Arc::new(Nowhere),
        subsystems: vec![install(Config {
            store: Arc::new(Store::new(database.clone())),
            writer: Arc::new(Writer::new(
                database,
                Arc::clone(&clock) as Arc<dyn Clock>,
                Arc::new(Nowhere),
            )),
            user_data: data.clone(),
            keychain: Keychain {
                scheme: "linux",
                v10: None,
                v11: None,
                backend: "basic_text".into(),
                available: false,
            },
            version: "1.2.3".into(),
            dispatch: Arc::new(Routed::default()),
        })],
        clock,
    });
    let (handle, inbox) = actor::channel();
    (Hosted { handle, core, data }, inbox)
}

/// One POST to `/mcp`: its status and body.
async fn post(
    port: u16,
    bearer: Option<&str>,
    session: Option<&str>,
    body: &Value,
) -> (u16, String, Option<String>) {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("the listener");
    let body = body.to_string();
    let mut head = format!(
        "POST /mcp HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\naccept: application/json, text/event-stream\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n",
        body.len()
    );
    if let Some(bearer) = bearer {
        head.push_str(&format!("authorization: Bearer {bearer}\r\n"));
    }
    if let Some(session) = session {
        head.push_str(&format!("mcp-session-id: {session}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.expect("sent");
    stream.write_all(body.as_bytes()).await.expect("sent");
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.expect("read");
    let text = String::from_utf8_lossy(&answer).into_owned();
    let status = text
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("a status");
    let session = text
        .lines()
        .find_map(|line| line.strip_prefix("mcp-session-id: "))
        .map(str::to_owned);
    (status, text, session)
}

fn initialize() -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "1" } } })
}

#[tokio::test(flavor = "current_thread")]
async fn a_bearer_is_answered_only_while_a_lease_names_it() {
    let (hosted, inbox) = hosted("leases");
    let local = tokio::task::LocalSet::new();
    let served = local.spawn_local(actor::serve(Rc::clone(&hosted.core), inbox));
    let handle = hosted.handle.clone();
    local
        .run_until(async {
            let endpoint = handle.call("core.mcp.adminEndpoint", json!({})).await.expect("bound");
            // Asking where the host is mints nothing (`endpoint()`).
            assert_eq!(endpoint["problem"], Value::Null);
            let port: u16 = endpoint["url"]
                .as_str()
                .and_then(|url| url.strip_prefix("http://127.0.0.1:"))
                .and_then(|rest| rest.strip_suffix("/mcp"))
                .and_then(|port| port.parse().ok())
                .expect("a port");
            let again = handle.call("core.mcp.adminEndpoint", json!({})).await.expect("bound");
            assert_eq!(again, endpoint, "one listener, bound once");

            let token = super::token::new_token();
            // No lease names it yet: nothing it presents is answered.
            assert_eq!(post(port, Some(&token), None, &initialize()).await.0, 401);
            assert_eq!(post(port, None, None, &initialize()).await.0, 401);

            handle
                .call("core.mcp.adminLease", json!({ "token": token, "agentId": "agent-a", "directory": "/work/a" }))
                .await
                .expect("leased");
            let (status, text, session) = post(port, Some(&token), None, &initialize()).await;
            assert_eq!(status, 200, "{text}");
            assert!(text.contains("\"name\":\"eo_admin\""), "{text}");
            let session = session.expect("a session");
            // The turn's agent and directory reach the backend with the call, and nothing else does.
            let (_, called, _) = post(
                port,
                Some(&token),
                Some(&session),
                &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "eo_guide" } }),
            )
            .await;
            assert!(called.contains(r#"\"actingAgentId\":\"agent-a\""#), "{called}");
            assert!(called.contains(r#"\"pathsFrom\":{\"kind\":\"directory\",\"directory\":\"/work/a\"}"#), "{called}");
            assert!(called.contains(r#"\"audience\":\"admin\""#) && called.contains(r#"\"dangerousOperations\":true"#), "{called}");

            // Let go: its sessions closed, and the bearer refused, idempotently.
            handle.call("core.mcp.adminRelease", json!({ "token": token })).await.expect("released");
            handle.call("core.mcp.adminRelease", json!({ "token": token })).await.expect("released twice");
            assert_eq!(post(port, Some(&token), Some(&session), &json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" })).await.0, 401);
            assert_eq!(post(port, Some(&token), None, &initialize()).await.0, 401);

            // A lease needs its bearer: there is no lease for nothing.
            assert!(handle.call("core.mcp.adminLease", json!({ "agentId": "agent-a" })).await.is_err());
            assert!(handle.call("core.mcp.adminLease", json!({ "token": "" })).await.is_err());
        })
        .await;
    drop(handle);
    drop(hosted.handle);
    let _ = local.run_until(served).await;
    let _ = std::fs::remove_dir_all(&hosted.data);
}

#[tokio::test(flavor = "current_thread")]
async fn the_external_host_stays_off_without_a_keychain_worth_the_name() {
    let (hosted, inbox) = hosted("external");
    let local = tokio::task::LocalSet::new();
    let served = local.spawn_local(actor::serve(Rc::clone(&hosted.core), inbox));
    let handle = hosted.handle.clone();
    local
        .run_until(async {
            let off = handle
                .call("core.mcp.reconcile", json!({}))
                .await
                .expect("reconciled");
            assert_eq!(off["listeningPort"], Value::Null);
            assert_eq!(off["problem"], Value::Null, "off is not a problem");
            let on = handle
                .call("core.mcp.setConfig", json!({ "enabled": true, "port": 0 }))
                .await
                .expect("set");
            assert_eq!(on["enabled"], true);
            assert_eq!(on["listeningPort"], Value::Null);
            assert!(
                on["problem"].as_str().is_some_and(
                    |problem| problem.starts_with("This machine has no OS keychain available")
                ),
                "{on}"
            );
            assert_eq!(on["token"], Value::Null);
        })
        .await;
    drop(handle);
    drop(hosted.handle);
    let _ = local.run_until(served).await;
    let _ = std::fs::remove_dir_all(&hosted.data);
}

// ── Where a tool's channel goes (`dispatchAs`, rust/W8.md M1a) ──

/// A door that refuses whatever a section locks, and counts the channels it was asked of.
struct Locked(std::sync::Mutex<Vec<String>>);

impl crate::router::Door for Locked {
    fn section_lock(&self, channel: &str, _: Option<&Value>) -> crate::router::Locked {
        if let Ok(mut asked) = self.0.lock() {
            asked.push(channel.to_owned());
        }
        Box::pin(async {
            Ok(Some(
                json!({ "ok": false, "error": { "code": "section-locked" } }),
            ))
        })
    }
}

/// A router holding a ported channel, a core channel and a locked one, each answering with the
/// payload it was handed (`undefined` as an absent `data`).
fn routed(door: Arc<Locked>) -> Routed {
    let echo = |request: Request| -> Answer {
        Box::pin(async move {
            match request.payload {
                Some(payload) => json!({ "ok": true, "data": payload }),
                None => json!({ "ok": true }),
            }
        })
    };
    let router = crate::router::Router::default()
        .with("items:list", echo)
        .with("items:decide", echo)
        .with("pipeline:save", echo)
        .with_door(door);
    let routed = Routed::default();
    let _ = routed.0.set(router);
    routed
}

fn answered(answer: Option<Answer>) -> Option<Value> {
    answer.map(|answer| {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime")
            .block_on(answer)
    })
}

#[test]
fn a_tools_channel_no_rust_handler_holds_is_the_backends() {
    let routed = routed(Arc::new(Locked(Default::default())));
    assert!(super::ChannelDispatch::dispatch(&routed, "projects:list", None).is_none());
    assert!(super::ChannelDispatch::dispatch(&Routed::default(), "items:list", None).is_none());
}

#[test]
fn a_tool_sends_undefined_not_an_empty_object_to_a_channel_that_takes_nothing() {
    let routed = routed(Arc::new(Locked(Default::default())));
    assert_eq!(
        answered(super::ChannelDispatch::dispatch(
            &routed,
            "items:list",
            None
        )),
        Some(json!({ "ok": true }))
    );
    assert_eq!(
        answered(super::ChannelDispatch::dispatch(
            &routed,
            "items:list",
            Some(json!({}))
        )),
        Some(json!({ "ok": true, "data": {} }))
    );
}

/// Invariant 11: a stamp is read only by a handler that reads it as the backend's handler would.
#[test]
fn a_stamped_call_reaches_only_a_handler_that_reads_the_stamp() {
    let routed = routed(Arc::new(Locked(Default::default())));
    let stamped = json!({ "itemId": "i", "resultKey": "done", "actingAgentId": "agent" });
    // A core channel reads `actingAgentId` as its contract declares, so it keeps it.
    assert_eq!(
        answered(super::ChannelDispatch::dispatch(
            &routed,
            "items:decide",
            Some(stamped.clone())
        )),
        Some(json!({ "ok": true, "data": stamped }))
    );
    // A ported handler would read the call as the person's, so the backend answers it.
    for stamp in ["actingAgentId", "pathsFrom", "actingMcpClient"] {
        assert!(
            super::ChannelDispatch::dispatch(
                &routed,
                "items:list",
                Some(json!({ "projectId": "p", (stamp): true }))
            )
            .is_none(),
            "{stamp}"
        );
    }
}

#[test]
fn a_tools_write_to_a_locked_section_is_refused_by_the_routers_door() {
    let door = Arc::new(Locked(Default::default()));
    let routed = routed(Arc::clone(&door));
    assert_eq!(
        answered(super::ChannelDispatch::dispatch(
            &routed,
            "pipeline:save",
            Some(json!({ "pipelineId": "p" }))
        )),
        Some(json!({ "ok": false, "error": { "code": "section-locked" } }))
    );
    assert_eq!(
        answered(super::ChannelDispatch::dispatch(
            &routed,
            "items:list",
            None
        )),
        Some(json!({ "ok": true }))
    );
    assert_eq!(
        door.0.lock().expect("asked").as_slice(),
        &["pipeline:save".to_owned()]
    );
}
