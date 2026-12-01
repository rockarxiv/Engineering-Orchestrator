//! W7d S4, the provider client (src/core/providers/client.rs) against `providers/rustProvider.ts`:
//! the lines each exchanges with a provider host for the same calls.
//!
//! `apps/desktop/src/main/shell/ported.dispatchPrep.test.ts` drove `rustProvider.ts` — through
//! `engine.ts`'s `providerForAgent`, and directly where a provider's functions are a caller's —
//! against two hosts that log every line they read and write: `testing/scriptedProviderHost.mjs`
//! (no CLI, no model) and `tests/fixtures/asking-provider-host.mjs` (a host that asks every
//! question the protocol has: `uuid`, the nudge in both spellings, the fence, `codexReads` with
//! the admin bearer, the hook's trust, the side calls' models, `dateParse`, `now`, the sweep's
//! `codexHomeKept`). Here the core's `ProviderHostClient` makes the same calls against the same
//! hosts, spawned as the shell spawns `eo-provider-host` (on `eo-process`, an uncontained tree),
//! and the host's log must be the TypeScript's, line for line, with the same results — events,
//! errors, steers, refusals and what each callback was told. What differs from run to run is
//! made the same on both sides: Node's context (`node`), minted ids, and the time `now` says.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::clock::SystemClock;
use eo_shell::core::ids::Uuidv7;
use eo_shell::core::providers::admin_delivery::{AdminHost, AdminLease, admin_dispatch_for};
use eo_shell::core::providers::client::{
    ClaudeOptions, CodexOptions, HostTurn, Launch, ProviderHostClient, Seams, TurnError,
    TurnOptions,
};
use eo_shell::core::providers::engine::{
    self, BuiltProvider, ProviderCache, ProviderContext, SecretStores, SecretsHome,
};
use eo_shell::core::providers::seams::{Fence, LocalFuture, NodeContext, SearchNudge, Unwired};
use eo_shell::core::providers::secrets::{SecretStore, SecretsAt};
use eo_shell::core::store::{Outcome, Thrown};
use eo_shell::core::supervisor::side_call_slots::AbortController;
use eo_shell::core::unported::Unported;
use serde_json::{Map, Value, json};

use super::common;
use super::dispatch_prep::{STORE, Scratch, Sealed, lay_out, with_root};

/// `node` on the PATH, which the hosts run on; `None` where there is none.
fn node() -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|directory| directory.join("node"))
            .find(|candidate| candidate.is_file())
    })
}

/// The questions the recording answered, by function and arguments.
struct Answers {
    questions: Vec<Value>,
    intelligence: String,
}

impl Unported for Answers {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        if function == "repositoryIntelligenceFingerprint" {
            return Ok(json!(self.intelligence));
        }
        let asked = json!(args);
        let found = self
            .questions
            .iter()
            .find(|question| question["fn"] == function && question["args"] == asked)
            .unwrap_or_else(|| {
                panic!("{function}({asked}) was asked, where the TypeScript asked no such thing")
            });
        if let Some(Value::String(message)) = found.get("threw") {
            return Err(Thrown(message.clone()));
        }
        Ok(found
            .get("returned")
            .cloned()
            .unwrap_or_else(eo_js::undefined_value))
    }
}

/// The administrative host `startMain` hands the engine, as the recording's stand-in was.
struct Admin(Cell<usize>);

impl AdminHost for Admin {
    fn url(&self) -> Option<String> {
        Some("http://127.0.0.1:4555/mcp".into())
    }
    fn lease(&self, _: Option<&str>, _: Option<&str>) -> AdminLease {
        self.0.set(self.0.get() + 1);
        AdminLease::new(format!("token-{}", self.0.get()), Rc::new(|| {}))
    }
}

/// The fence's own answers, as the recording took them from `callFence.ts`.
struct RecordedFence(Vec<Value>);

impl Fence for RecordedFence {
    fn fenced_call(
        &self,
        tool: &str,
        input: &Value,
        fence: &Value,
        cwd: Option<&str>,
    ) -> LocalFuture<Result<Option<Value>, String>> {
        let found = self
            .0
            .iter()
            .find(|entry| {
                entry["tool"] == tool
                    && &entry["input"] == input
                    && &entry["fence"] == fence
                    && entry["cwd"] == json!(cwd)
            })
            .cloned()
            .unwrap_or_else(|| {
                panic!("the fence was asked of {tool} {input}, which the recording never asked")
            });
        Box::pin(std::future::ready(match found.get("threw") {
            Some(message) => Err(message.as_str().unwrap_or_default().to_owned()),
            None => Ok(found
                .get("returned")
                .cloned()
                .filter(|refusal| !refusal.is_null())),
        }))
    }
}

struct Context;

impl NodeContext for Context {
    fn node(&self) -> Value {
        json!({ "env": {}, "execPath": "node", "cwd": "/", "home": "/", "spawnPath": null, "eoBinary": null, "supervisor": null })
    }
}

/// The recording's stand-in for the pack's nudge: what it was asked, the repository's tools in
/// the backend's own spelling (EO-198).
struct Nudge;

impl SearchNudge for Nudge {
    fn nudge(
        &self,
        server: &Value,
        tool: &str,
        input: &Value,
        root: &str,
        qualify: &dyn Fn(&str) -> String,
    ) -> Result<Value, String> {
        let suggest: Vec<String> = server["answers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(qualify)
            .collect();
        Ok(json!({ "tool": tool, "input": input, "root": root, "suggest": suggest }))
    }
}

/// A host's log, made the same from one run to the next (`normalisedLog`).
fn normalised(logged: &[Value], root: &str) -> Vec<Value> {
    let uuid =
        regex::Regex::new("[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}")
            .expect("a pattern");
    fn normal(value: &Value, key: Option<&str>, uuid: &regex::Regex, root: &str) -> Value {
        if key == Some("node") {
            return json!("<node>");
        }
        match value {
            Value::String(text) => {
                let text = uuid.replace_all(text, |found: &regex::Captures<'_>| {
                    let id = &found[0];
                    if id.starts_with("01900000-0000-7000-8000-") {
                        id.to_owned()
                    } else {
                        "<uuid>".to_owned()
                    }
                });
                Value::String(text.replace(root, "<scratch>"))
            }
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|item| normal(item, None, uuid, root))
                    .collect(),
            ),
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(name, item)| (name.clone(), normal(item, Some(name), uuid, root)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    let mut now_asks = Vec::new();
    logged
        .iter()
        .map(|entry| {
            let said = &entry["stdout"];
            if said["t"] == "ask" && said["q"] == "now" {
                now_asks.push(said["id"].clone());
            }
            let told = &entry["stdin"];
            if told["t"] == "answer" && now_asks.contains(&told["id"]) {
                let mut answered = told.as_object().cloned().unwrap_or_default();
                answered.insert("value".into(), json!("<now>"));
                return json!({ "stdin": answered });
            }
            normal(entry, None, &uuid, root)
        })
        .collect()
}

fn opts(step: &Value) -> TurnOptions {
    TurnOptions::of(step["opts"].clone())
}

/// A turn read to its end: `{ events, threw? }`, as the recording's `collect` says it.
async fn collect(turn: &HostTurn) -> Value {
    let mut events = Vec::new();
    loop {
        match turn.next_event().await {
            None => return json!({ "events": events }),
            Some(Ok(event)) => events.push(event),
            Some(Err(error)) => {
                return json!({ "events": events, "threw": { "name": error.name(), "message": error.message() } });
            }
        }
    }
}

fn provider_of(built: &[BuiltProvider], step: &Value) -> BuiltProvider {
    built[usize::try_from(step["provider"].as_u64().expect("a provider")).expect("an index")]
        .clone()
}

fn turn_of<'a>(turns: &'a [HostTurn], step: &Value) -> &'a HostTurn {
    &turns[usize::try_from(step["turn"].as_u64().expect("a turn")).expect("an index")]
}

#[allow(clippy::too_many_lines)]
async fn replay(session: &Value, node: &Path, root: &Path) {
    let root_text = root.to_string_lossy().into_owned();
    let host = session["host"].as_str().expect("host");
    lay_out(root, &session["setup"]);
    let script = root.join("script.json");
    std::fs::write(&script, session["script"].to_string()).expect("the script");
    let log = root.join("log.jsonl");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let (program, prefix) = if host == "scripted" {
        (
            fixtures.join("../../../desktop/src/main/testing/scriptedProviderHost.mjs"),
            "SCRIPTED_PROVIDER",
        )
    } else {
        (fixtures.join("asking-provider-host.mjs"), "ASKING_PROVIDER")
    };
    let launch = Launch {
        program: node.as_os_str().to_owned(),
        args: vec![program.into_os_string()],
        env: vec![
            (format!("{prefix}_SCRIPT").into(), script.into_os_string()),
            (format!("{prefix}_LOG").into(), log.clone().into_os_string()),
        ],
    };
    let dates: Map<String, Value> = session["dateParse"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let client = ProviderHostClient::new(
        launch,
        Seams {
            node: Rc::new(Context),
            fence: Rc::new(RecordedFence(
                session["fence"].as_array().cloned().unwrap_or_default(),
            )),
            ids: Arc::new(Uuidv7),
            clock: Arc::new(SystemClock),
            date_parse: Rc::new(move |text: &str| dates.get(text).and_then(Value::as_f64)),
        },
    );
    let warned: Rc<RefCell<Vec<String>>> = Rc::default();
    let admin = Rc::new(Admin(Cell::new(0)));
    let store: Rc<dyn SecretStore> = Rc::new(Sealed {
        available: STORE.available,
        backend: STORE.backend,
    });
    let servers_dir = root.join("mcp-server-secrets");
    let organisation_dir = root.join("organisation-secrets");
    let context = ProviderContext {
        client: client.clone(),
        unported: Rc::new(Answers {
            questions: session["questions"].as_array().cloned().unwrap_or_default(),
            intelligence: session["intelligence"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        }),
        // A fresh database's switch: on.
        managed_enabled: Rc::new(|_| Ok(true)),
        eo_mcp_server_path: "/opt/eo/eoServer.mjs".into(),
        db_path: Some("/data/eo.db".into()),
        runtime_root: root.join("runtimes").to_string_lossy().into_owned(),
        demo_provider_delay_ms: None,
        api_keys: None,
        mcp_server_secrets: Some(SecretsHome {
            directory: servers_dir.clone(),
            store: Rc::clone(&store),
        }),
        organisation_secrets: Some(SecretsHome {
            directory: organisation_dir.clone(),
            store: Rc::clone(&store),
        }),
        admin: Some(Rc::clone(&admin) as Rc<dyn AdminHost>),
        codex_home_roots: Some(vec!["/data/codex-homes".into()]),
        codex_search_hook_command_path: Some("/opt/eo/codexSearchHook.mjs".into()),
        search_nudge: Rc::new(Unwired),
        warn: {
            let warned = Rc::clone(&warned);
            Rc::new(move |line: &str| warned.borrow_mut().push(line.to_owned()))
        },
    };
    let cache = ProviderCache::new();
    let mut built: Vec<BuiltProvider> = Vec::new();
    let mut turns: Vec<HostTurn> = Vec::new();
    let reported: Rc<RefCell<Vec<Value>>> = Rc::default();
    let report = |key: &'static str| {
        let reported = Rc::clone(&reported);
        Rc::new(move |value: &Value| {
            reported.borrow_mut().push(json!({ key: value }));
        })
    };
    for recorded in session["steps"].as_array().expect("steps") {
        let step = with_root(recorded, &root_text);
        let op = step["op"].as_str().expect("op");
        let result: Option<Value> = match op {
            "providerForAgent" => {
                let made = cache
                    .provider_for_agent(&step["agent"], &context)
                    .expect("a provider");
                built.push(made);
                recorded.get("result").map(|_| {
                    let same = match (&built[built.len() - 2], &built[built.len() - 1]) {
                        (BuiltProvider::Claude(a), BuiltProvider::Claude(b)) => Rc::ptr_eq(a, b),
                        (BuiltProvider::Codex(a), BuiltProvider::Codex(b)) => Rc::ptr_eq(a, b),
                        _ => false,
                    };
                    json!(if same { "cached" } else { "new" })
                })
            }
            "registerClaude" => {
                let claude = client.register_claude(ClaudeOptions {
                    search_nudge: Some(Rc::new(Nudge)),
                    on_unmapped_message: Some(report("unmapped")),
                    ..ClaudeOptions::default()
                });
                built.push(BuiltProvider::Claude(Rc::new(claude)));
                None
            }
            "registerCodex" => {
                let agent = step["agent"].clone();
                let host = Rc::clone(&admin);
                let (servers, organisation) = (servers_dir.clone(), organisation_dir.clone());
                let secrets_store = Rc::clone(&store);
                let codex = client.register_codex(CodexOptions {
                    attached_servers: Some(step["attachedServers"].clone()),
                    search_nudge: Some(Rc::new(Nudge)),
                    admin: Some(Rc::new(move |directory: Option<&str>| admin_dispatch_for(&agent, Some(host.as_ref()), directory))),
                    server_secret: Some(Rc::new(move |server: &str, name: &str, variables: &Map<String, Value>| {
                        let stores = SecretStores {
                            servers: Some(SecretsAt { directory: &servers, store: secrets_store.as_ref() }),
                            organisation: Some(SecretsAt { directory: &organisation, store: secrets_store.as_ref() }),
                        };
                        engine::codex_server_secret(stores, server, name, variables).map_err(|Thrown(error)| error)
                    })),
                    codex_home: Some(Rc::new(|item: Option<&str>| Ok(Some(item.map_or_else(|| "/homes/agent".to_owned(), |id| format!("/homes/{id}")))))),
                    search_hook_trust: Some(Rc::new(|command: &str, matcher: &str| {
                        json!({ "trusted": command.encode_utf16().count() > 3, "matcher": matcher })
                    })),
                    side_call_model_caches: Some(Rc::new(|home: &str| json!([format!("{home}/models.json")]))),
                    list_side_call_models: Some(Rc::new(|home: &str, signal| {
                        let aborted = signal.is_some_and(|signal: &eo_shell::core::supervisor::side_call_slots::AbortSignal| signal.aborted());
                        let models = json!({ "models": [home], "aborted": aborted });
                        Box::pin(std::future::ready(Ok(models)))
                    })),
                    on_unmapped_event: Some(report("codexUnmapped")),
                    ..CodexOptions::default()
                });
                built.push(BuiltProvider::Codex(Rc::new(codex)));
                None
            }
            "start" => {
                let mut options = opts(&step);
                if step["reports"] == true {
                    let outcome = report("outcome");
                    let spend = report("spend");
                    options.on_suggestion_outcome = Some(Rc::new(move |value: &Value| {
                        outcome(value);
                        Ok(())
                    }));
                    options.on_suggestion_spend = Some(Rc::new(move |value: &Value| {
                        spend(value);
                        Ok(())
                    }));
                }
                let turn = match provider_of(&built, &step) {
                    BuiltProvider::Claude(claude) => claude.start(&options),
                    BuiltProvider::Codex(codex) => codex.start(&options),
                }
                .expect("a turn");
                turns.push(turn);
                None
            }
            "resume" => {
                let thread = step["threadId"].as_str().unwrap_or_default();
                let message = step["message"].as_str().unwrap_or_default();
                let turn = match provider_of(&built, &step) {
                    BuiltProvider::Claude(claude) => claude.resume(thread, message, &opts(&step)),
                    BuiltProvider::Codex(codex) => codex.resume(thread, message, &opts(&step)),
                }
                .expect("a turn");
                turns.push(turn);
                None
            }
            "collect" => Some(collect(turn_of(&turns, &step)).await),
            "read" => {
                let read = turn_of(&turns, &step).next_event().await;
                Some(match read {
                    Some(Ok(event)) => json!({ "done": false, "value": event }),
                    other => panic!("a read past the end: {other:?}"),
                })
            }
            "steer" => Some(json!(
                turn_of(&turns, &step)
                    .steer(step["message"].as_str().unwrap_or_default(), None)
                    .await
            )),
            "interrupt" => {
                turn_of(&turns, &step).interrupt().await;
                None
            }
            "return" => {
                turn_of(&turns, &step)
                    .return_turn()
                    .await
                    .expect("it ended");
                None
            }
            "sideCall" => {
                let wind_down = AbortController::new();
                let mut options = opts(&step);
                options.wind_down = Some(wind_down.signal());
                let BuiltProvider::Claude(claude) = provider_of(&built, &step) else {
                    panic!("a Claude side call")
                };
                let turn = claude.side_call(&options);
                wind_down.abort();
                turns.push(turn);
                None
            }
            "prewarm" => {
                match provider_of(&built, &step) {
                    BuiltProvider::Claude(claude) => claude.prewarm(&opts(&step)),
                    BuiltProvider::Codex(codex) => codex.prewarm(&opts(&step)),
                }
                None
            }
            "dropWarm" => {
                provider_of(&built, &step).drop_warm();
                None
            }
            "codexHomePreflight" => {
                let roots: Vec<String> =
                    serde_json::from_value(step["roots"].clone()).expect("roots");
                let says = step["cardSays"].as_str().unwrap_or_default().to_owned();
                Some(
                    engine::codex_home_preflight(
                        &client,
                        Rc::clone(&context.unported),
                        &step["agent"],
                        &roots,
                        async move { says },
                        step["itemId"].as_str(),
                    )
                    .await
                    .expect("a preflight"),
                )
            }
            "sweepUnusedCodexHomes" => {
                let roots: Vec<String> =
                    serde_json::from_value(step["roots"].clone()).expect("roots");
                engine::sweep_unused_codex_homes(&client, Rc::clone(&context.unported), &roots)
                    .await;
                None
            }
            "quiet" => Some(json!(if client.quiet().await.is_some() {
                "answered"
            } else {
                "not running"
            })),
            "reported" => Some(Value::Array(reported.borrow().clone())),
            other => panic!("the recording does {other}, which this replay does not"),
        };
        let wanted = recorded.get("result").cloned();
        let made = result.map(|made| {
            let text = made.to_string().replace(&root_text, "<scratch>");
            serde_json::from_str::<Value>(&text).expect("JSON")
        });
        assert_eq!(made, wanted, "{host}: {op}");
    }
    let logged: Vec<Value> = std::fs::read_to_string(&log)
        .expect("the host's log")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a logged line"))
        .collect();
    let logged = normalised(&logged, &root_text);
    let wanted = session["log"].as_array().expect("log");
    for (at, (line, recorded)) in logged.iter().zip(wanted).enumerate() {
        assert_eq!(line, recorded, "{host}: line {at} of the host's log");
    }
    assert_eq!(logged.len(), wanted.len(), "{host}: the host's log");
    assert_eq!(
        *warned.borrow(),
        session["warned"]
            .as_array()
            .expect("warned")
            .iter()
            .map(|line| line.as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
        "{host}: what was warned"
    );
    // The host is the client's: let go of, its tree goes too.
    let pid = client.pid().expect("the host runs");
    drop(context);
    drop(cache);
    drop(built);
    drop(turns);
    drop(client);
    for _ in 0..200 {
        if !process_alive(pid) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the host outlived its client");
}

fn process_alive(pid: u32) -> bool {
    // Reaped by the tree's kill or by the exit watcher: a zombie reads as gone.
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map(|stat| !stat.split(' ').nth(2).is_some_and(|state| state == "Z"))
        .unwrap_or(false)
}

#[test]
fn the_client_exchanges_the_lines_rust_provider_ts_does() {
    let Some(node) = node() else {
        eprintln!(
            "no node on the PATH: the provider hosts cannot run, so the transcript is not replayed"
        );
        return;
    };
    let recorded = common::fixture("ported-provider-transcript.json");
    let sessions = recorded["sessions"].as_array().expect("sessions");
    assert_eq!(sessions.len(), 2);
    let scratch =
        Scratch(std::env::temp_dir().join(format!("eo-provider-client-rs-{}", std::process::id())));
    for session in sessions {
        let root = scratch.0.join(session["host"].as_str().expect("host"));
        std::fs::create_dir_all(&root).expect("the session's directory");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let local = tokio::task::LocalSet::new();
        local.block_on(&runtime, replay(session, &node, &root));
    }
}

#[test]
fn a_turn_error_reads_as_the_typescript_threw_it() {
    for (said, name, message) in [
        (
            json!({ "kind": "thread_not_found", "threadId": "s1", "provider": "codex" }),
            "ThreadNotFoundError",
            "The \"codex\" backend has no conversation with session id \"s1\".",
        ),
        (
            json!({ "kind": "turn_not_ended", "provider": "claude", "pids": [12, 13] }),
            "TurnNotEndedError",
            "The \"claude\" turn EO stopped reading did not exit (pid 12, 13), even after SIGKILL.",
        ),
        (
            json!({ "kind": "turn_not_ended", "pids": [], "detail": "The provider host exited (code 1)." }),
            "TurnNotEndedError",
            "The provider host exited (code 1).",
        ),
        (
            json!({ "kind": "error", "name": "AbortError", "message": "The operation was aborted." }),
            "AbortError",
            "The operation was aborted.",
        ),
        (
            json!({ "kind": "error", "name": "Error" }),
            "Error",
            "The provider host ended the turn.",
        ),
    ] {
        let error = TurnError::of(&said);
        assert_eq!(
            (error.name().as_str(), error.message().as_str()),
            (name, message),
            "{said}"
        );
    }
}
