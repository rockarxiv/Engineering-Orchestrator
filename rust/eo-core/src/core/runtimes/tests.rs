//! The runtime manager on the actor, against fake CLIs this test writes (scripts that print what
//! `claude auth status --json`, `codex login status` and `claude auth login` print), never a real
//! one. The channels' answers are held to the TypeScript's by `apps/shell/tests/ported/runtimes.rs` and the
//! harness's scenarios; these hold the parts only the core has: the cache's joining and
//! generations, and a sign-in's session.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::catalog::Runtime;
use super::{Config, NAME, install};
use crate::core::actor::{Config as CoreConfig, Core};
use crate::core::bus::Relay;
use crate::core::clock::ManualClock;
use crate::core::ids::Sequential;
use crate::core::machine::Machine;
use crate::core::owns::RustOwns;
use crate::link::Keychain;
use crate::ported::store::Store;
use crate::ported::write::{Asked, Pusher, Writer};
use crate::router::{Answer, Request};

#[derive(Default)]
struct Heard {
    pushes: Mutex<Vec<(String, Value)>>,
    effects: Mutex<Vec<Value>>,
    performed: Mutex<Vec<(String, Value)>>,
}

struct Told(Arc<Heard>);

impl Pusher for Told {
    fn push(&self, channel: &str, payload: Value) {
        self.0
            .pushes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((channel.to_owned(), payload));
    }
    fn effect(&self, effect: Value) {
        self.0
            .effects
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(effect);
    }
    fn ask(&self, question: &str, _: Value) -> Asked {
        let question = question.to_owned();
        Box::pin(async move { Err(format!("nobody answers {question} here")) })
    }
    fn forward(&self, request: Request) -> Answer {
        let channel = request.channel;
        Box::pin(async move { json!({ "ok": false, "error": { "message": channel } }) })
    }
}

impl Relay for Told {
    fn effect(&self, effect: Value) {
        Pusher::effect(self, effect);
    }
}

impl Machine for Told {
    fn perform(&self, method: &str, args: Value) {
        self.0
            .performed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((method.to_owned(), args));
    }
}

fn scratch(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("eo-runtimes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("a scratch directory");
    directory
}

/// A shell script at `path` that runs `body`, executable.
fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).expect("the script");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// A core owning `runtimes`, on a database built from the backend's migrations.
fn core(directory: &Path, heard: &Arc<Heard>) -> Rc<Core> {
    let database = directory.join("eo.db");
    {
        let connection = rusqlite::Connection::open(&database).expect("the database");
        connection
            .execute_batch(
                "CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE TABLE agents (id TEXT PRIMARY KEY, name TEXT, provider TEXT, enabled INTEGER, config TEXT);
                 CREATE TABLE runs (id TEXT PRIMARY KEY, agent_id TEXT, provider TEXT, runtime_source TEXT, status TEXT);",
            )
            .expect("the tables");
    }
    let clock = Arc::new(ManualClock::new(1_800_000_000_000));
    let store = Arc::new(Store::new(database.clone()));
    let writer = Arc::new(Writer::new(
        database,
        Arc::clone(&clock) as Arc<dyn crate::core::Clock>,
        Arc::new(Told(Arc::clone(heard))),
    ));
    Core::new(CoreConfig {
        owns: RustOwns::of([NAME]),
        ids: Arc::new(Sequential::new(
            Arc::clone(&clock) as Arc<dyn crate::core::Clock>
        )),
        clock,
        relay: Arc::new(Told(Arc::clone(heard))),
        subsystems: vec![install(Config {
            store,
            writer,
            machine: Arc::new(Told(Arc::clone(heard))),
            user_data: directory.to_path_buf(),
            keychain: Keychain {
                scheme: "linux",
                v10: None,
                v11: None,
                backend: "basic_text".into(),
                available: false,
            },
            registry: "http://127.0.0.1:9".into(),
            codex_home: None,
        })],
    })
}

#[tokio::test(flavor = "current_thread")]
async fn a_probe_is_asked_once_joined_and_forgotten_on_invalidation() {
    let directory = scratch("auth");
    let fake = directory.join("claude");
    let counted = directory.join("asked");
    script(
        &fake,
        &format!(
            "echo x >> '{}'\necho '{{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"email\":\"a@b.c\"}}'",
            counted.display()
        ),
    );
    let heard = Arc::new(Heard::default());
    let core = core(&directory, &heard);
    let local = tokio::task::LocalSet::new();
    local
        .run_until(async {
            let args = json!({ "provider": "claude", "executablePath": fake.to_string_lossy(), "storedKey": false });
            assert_eq!(
                core.call("core.runtimes.cached", args.clone()).await,
                Ok(json!({ "state": "unknown", "method": null, "kind": "unknown", "storedKey": false, "account": null, "problem": null }))
            );
            let (first, second) = tokio::join!(
                core.call("core.runtimes.auth", args.clone()),
                core.call("core.runtimes.auth", args.clone())
            );
            assert_eq!(first, second);
            assert_eq!(first.as_ref().map(|answer| answer["state"].clone()), Ok(json!("signed_in")));
            let asked = || std::fs::read_to_string(&counted).map(|text| text.lines().count()).unwrap_or(0);
            assert_eq!(asked(), 1, "one spawn for two questions");
            assert_eq!(core.call("core.runtimes.cached", args.clone()).await, first);
            let _ = core.call("core.runtimes.auth", args.clone()).await;
            assert_eq!(asked(), 1, "and the answer kept");
            let _ = core
                .call("core.runtimes.invalidate", json!({ "provider": "claude" }))
                .await;
            assert!(
                heard.pushes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty(),
                "the backend announces what it invalidates"
            );
            let _ = core.call("core.runtimes.auth", args.clone()).await;
            assert_eq!(asked(), 2, "asked again once forgotten");
            // A stored key is the answer without asking.
            let keyed = core
                .call("core.runtimes.auth", json!({ "provider": "claude", "executablePath": null, "storedKey": true }))
                .await;
            assert_eq!(keyed.map(|answer| answer["kind"].clone()), Ok(json!("api_key")));
        })
        .await;
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test(flavor = "current_thread")]
async fn a_claude_sign_in_takes_its_code_and_is_announced() {
    let directory = scratch("sign-in");
    let fake = directory.join("claude");
    script(
        &fake,
        "printf \"If the browser didn't open, visit: https://claude.ai/oauth/authorize?code=true\\n\"\nprintf 'Paste code here if prompted > '\nread code\necho \"got $code\"\nexit 0",
    );
    let heard = Arc::new(Heard::default());
    let core = core(&directory, &heard);
    let local = tokio::task::LocalSet::new();
    local
        .run_until(async {
            let started = core
                .call(
                    "core.runtimes.startSignIn",
                    json!({ "provider": "claude", "executablePath": fake.to_string_lossy(), "mode": "browser" }),
                )
                .await
                .expect("an answer");
            assert_eq!(started["ok"], true, "{started}");
            assert_eq!(started["url"], "https://claude.ai/oauth/authorize?code=true");
            assert_eq!(started["needsCode"], true);
            assert_eq!(started["opened"], false);
            let submitted = core
                .call(
                    "core.runtimes.submitSignInCode",
                    json!({ "sessionId": started["sessionId"], "code": " ABC " }),
                )
                .await
                .expect("an answer");
            assert_eq!(submitted["state"], "signed_in", "{submitted}");
            assert!(submitted["transcript"].as_str().is_some_and(|said| said.contains("got ABC")));
            let effects = heard.effects.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            assert_eq!(effects, [json!({ "kind": "runtimeSignedIn", "runtime": "claude" })]);
            let pushes: Vec<String> = heard
                .pushes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .map(|(channel, _)| channel.clone())
                .collect();
            assert_eq!(pushes, ["runtime:changed", "runtime:changed", "runtime:changed", "config:changed"]);
            let again = core
                .call("core.runtimes.submitSignInCode", json!({ "sessionId": started["sessionId"], "code": null }))
                .await
                .expect("an answer");
            assert_eq!(again["problem"], "That sign-in is no longer running. Start it again.");
            assert_eq!(
                core.call("core.runtimes.cancelSignIn", json!({ "sessionId": "nope" })).await,
                Ok(json!({ "cancelled": false }))
            );
        })
        .await;
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test(flavor = "current_thread")]
async fn a_codex_sign_in_is_opened_and_a_cancelled_one_says_so() {
    let directory = scratch("codex");
    let fake = directory.join("codex");
    script(
        &fake,
        "echo 'Starting local login server on http://localhost:1455.'\necho 'If your browser did not open, navigate to this URL to authenticate:'\necho\necho 'https://auth.openai.com/oauth/authorize?x=1'\nexec sleep 30",
    );
    let heard = Arc::new(Heard::default());
    let core = core(&directory, &heard);
    let local = tokio::task::LocalSet::new();
    local
        .run_until(async {
            let started = core
                .call(
                    "core.runtimes.startSignIn",
                    json!({ "provider": "codex", "executablePath": fake.to_string_lossy(), "mode": "browser" }),
                )
                .await
                .expect("an answer");
            assert_eq!(started["url"], "https://auth.openai.com/oauth/authorize?x=1", "{started}");
            assert_eq!(started["opened"], true);
            assert_eq!(
                heard.performed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone(),
                [("openExternal".to_owned(), json!({ "url": "https://auth.openai.com/oauth/authorize?x=1" }))]
            );
            // Begun now, as the actor begins every call it takes.
            let waiting = tokio::task::spawn_local(core.call(
                "core.runtimes.submitSignInCode",
                json!({ "sessionId": started["sessionId"], "code": null }),
            ));
            tokio::task::yield_now().await;
            let cancelled = core
                .call("core.runtimes.cancelSignIn", json!({ "sessionId": started["sessionId"] }))
                .await;
            assert_eq!(cancelled, Ok(json!({ "cancelled": true })));
            let waited = waiting.await.expect("joined").expect("an answer");
            assert_eq!(waited["state"], "cancelled");
            assert_eq!(waited["problem"], "Sign-in was cancelled, so Codex is still signed out.");
        })
        .await;
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test(flavor = "current_thread")]
async fn the_status_reads_the_disk_and_a_disable_is_refused_while_work_runs() {
    let directory = scratch("status");
    let heard = Arc::new(Heard::default());
    let core = core(&directory, &heard);
    let installed = directory
        .join("runtimes")
        .join(format!(
            "codex@{}",
            Runtime::Codex
                .version_for(super::catalog::node_platform(), super::catalog::node_arch())
                .unwrap_or_default()
        ))
        .join("vendor/bin");
    std::fs::create_dir_all(&installed).expect("the tree");
    script(&installed.join("codex"), "echo 'Not logged in'\nexit 1");
    {
        let connection = rusqlite::Connection::open(directory.join("eo.db")).expect("the database");
        connection
            .execute_batch(
                "INSERT INTO agents VALUES ('a1', 'Reviewer', 'codex', 1, '{}');
                 INSERT INTO runs VALUES ('r1', 'a1', 'codex', NULL, 'running');",
            )
            .expect("the rows");
    }
    let local = tokio::task::LocalSet::new();
    local
        .run_until(async {
            let status = core
                .call("core.runtimes.status", json!({ "provider": "codex" }))
                .await
                .expect("an answer");
            let runtime = &status["runtime"];
            assert_eq!(runtime["source"], "cache", "{status}");
            assert_eq!(runtime["state"], "ready");
            assert_eq!(runtime["auth"]["state"], "signed_out");
            assert_eq!(runtime["automaticUpdates"], true, "a managed copy is consent");
            assert_eq!(runtime["usedBy"], json!([{ "id": "a1", "name": "Reviewer", "enabled": true }]));
            let refused = core
                .call("core.runtimes.setEnabled", json!({ "provider": "codex", "enabled": false }))
                .await
                .expect("an answer");
            assert_eq!(
                refused["problem"],
                "Codex cannot be disabled while queued or running work is using EO's managed copy (Reviewer)."
            );
            let removed = core
                .call("core.runtimes.remove", json!({ "provider": "codex" }))
                .await
                .expect("an answer");
            assert_eq!(
                removed["problem"],
                "Codex cannot be removed while agents are configured for it (Reviewer). Point them at another backend, or delete them, and try again."
            );
            assert_eq!(
                core.call("core.runtimes.status", json!({ "provider": "fake" })).await,
                Ok(json!({ "runtime": null }))
            );
        })
        .await;
    let _ = std::fs::remove_dir_all(&directory);
}
