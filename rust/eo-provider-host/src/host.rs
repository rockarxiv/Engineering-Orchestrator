//! The host: every adapter instance Node has asked for, every turn they are running, and the
//! lines that reach them (PROTOCOL.md).

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use eo_process::cgroup::ContainedLaunch;
use eo_process::run_scope::{
    RunOutOfMemory, RunProcessScope, RunScopeAvailability, RunScopes, run_scopes, set_run_scopes,
};
use eo_process::tree::BoxFuture;
use serde_json::{Map, Value, json};

use crate::claude::query::RemoteQueries;
use crate::claude::{ClaudeProvider, Reads, TurnHandle, TurnKind, TurnRequest};
use crate::link::Link;
use crate::node::NodeContext;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Run scopes that record what they were asked to plan and make none: the parity test's
/// `recordingRunScopes`, on this side of the link.
#[derive(Default)]
struct Recording {
    planned: Mutex<Vec<Value>>,
    handed_over: Mutex<Vec<Value>>,
}

impl RunScopes for Recording {
    fn availability(&self) -> RunScopeAvailability {
        RunScopeAvailability::Applies
    }
    fn plan(
        &self,
        scope: &RunProcessScope,
        _name: &str,
        command: &OsStr,
        args: &[OsString],
        _env: Option<&eo_process::Env>,
        _cwd: Option<&Path>,
    ) -> Option<ContainedLaunch> {
        lock(&self.planned).push(json!({
            "scope": { "runId": scope.run_id, "memoryMaxMb": scope.memory_max_mb },
            "command": command.to_string_lossy(),
            "args": args.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>(),
        }));
        None
    }
    fn out_of_memory(&self, _run_id: &str) -> BoxFuture<Option<RunOutOfMemory>> {
        Box::pin(async { None })
    }
    fn hand_over(&self, from: &str, to: &str) {
        lock(&self.handed_over).push(json!([from, to]));
    }
}

/// The recording run scopes in place, and what puts the real ones back.
type Recorded = (Arc<Recording>, Box<dyn FnOnce() + Send>);

pub struct Host {
    link: Arc<Link>,
    remote: Arc<RemoteQueries>,
    providers: Mutex<HashMap<String, Arc<ClaudeProvider>>>,
    turns: Mutex<HashMap<String, TurnHandle>>,
    recording: Mutex<Option<Recorded>>,
    /// Codex's clients and their turns (`rustCodexClient`), by Node's ids.
    codex_clients: Mutex<HashMap<String, Arc<crate::codex::client::Client>>>,
    codex_turns: Mutex<HashMap<String, Arc<crate::codex::CodexTurn>>>,
}

fn text(line: &Value, key: &str) -> String {
    line.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn object(line: &Value, key: &str) -> Map<String, Value> {
    line.get(key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

impl Host {
    pub fn new(link: Arc<Link>) -> Arc<Self> {
        Arc::new(Self {
            link,
            remote: Arc::default(),
            providers: Mutex::default(),
            turns: Mutex::default(),
            codex_clients: Mutex::default(),
            codex_turns: Mutex::default(),
            recording: Mutex::default(),
        })
    }

    fn provider(&self, line: &Value) -> Option<Arc<ClaudeProvider>> {
        let id = text(line, "provider");
        let found = lock(&self.providers).get(&id).cloned();
        if found.is_none() {
            self.link
                .warn(&format!("eo-provider-host: no provider {id:?}"));
        }
        found
    }

    fn codex_turn(&self, line: &Value) -> Option<Arc<crate::codex::CodexTurn>> {
        lock(&self.codex_turns).get(&text(line, "turn")).cloned()
    }

    fn turn(&self, line: &Value) -> Option<TurnHandleRef> {
        let id = text(line, "turn");
        lock(&self.turns).get(&id).map(TurnHandle::share)
    }

    /// Node has gone: nobody can answer a question any more.
    pub fn close(&self) {
        self.link.abandon();
    }

    pub fn handle(self: &Arc<Self>, line: Value) {
        let kind = text(&line, "t");
        match kind.as_str() {
            "provider" => {
                let backend = text(&line, "backend");
                if backend != "claude" {
                    self.link.warn(&format!(
                        "eo-provider-host: the {backend} backend is not in the host"
                    ));
                    return;
                }
                let options = line.get("options").cloned().unwrap_or(Value::Null);
                let remote = (options.get("remoteQuery").and_then(Value::as_bool) == Some(true))
                    .then(|| Arc::clone(&self.remote));
                let id = text(&line, "provider");
                let provider = ClaudeProvider::new(&id, Arc::clone(&self.link), remote, &options);
                lock(&self.providers).insert(id, provider);
            }
            "forget" => {
                let removed = lock(&self.providers).remove(&text(&line, "provider"));
                if let Some(provider) = removed {
                    provider.drop_warm();
                }
            }
            "start" | "resume" => {
                let Some(provider) = self.provider(&line) else {
                    self.link.send(json!({ "t": "end", "turn": text(&line, "turn"), "error": { "kind": "error", "message": "The provider host has no such provider." } }));
                    return;
                };
                let turn_kind = if kind == "start" {
                    TurnKind::Start
                } else {
                    TurnKind::Resume {
                        thread_id: text(&line, "threadId"),
                        message: text(&line, "message"),
                        fork: line.get("fork").and_then(Value::as_bool) == Some(true),
                    }
                };
                let turn = text(&line, "turn");
                let handle = provider.turn(TurnRequest {
                    turn: turn.clone(),
                    kind: turn_kind,
                    opts: object(&line, "opts"),
                    node: NodeContext::read(line.get("node")),
                    reads: Reads::read(&line),
                    uuid: text(&line, "uuid"),
                });
                if line.get("aborted").and_then(Value::as_bool) == Some(true) {
                    handle.abort();
                }
                lock(&self.turns).insert(turn, handle);
            }
            "sideCall" => {
                let Some(provider) = self.provider(&line) else {
                    return;
                };
                let turn = text(&line, "turn");
                let handle = provider.side_call(
                    turn.clone(),
                    &object(&line, "opts"),
                    &NodeContext::read(line.get("node")),
                    line.get("apiKey").and_then(Value::as_str),
                );
                lock(&self.turns).insert(turn, handle);
            }
            "steer" if self.codex_turn(&line).is_some() => {
                let id = line.get("id").cloned().unwrap_or(Value::Null);
                let live = self.codex_turn(&line).map(|t| t.live());
                let link = Arc::clone(&self.link);
                let message = text(&line, "message");
                let received = line.get("received").and_then(Value::as_u64);
                tokio::spawn(async move {
                    let took = match live {
                        Some(live) => live.steer(&message, received).await,
                        None => false,
                    };
                    link.reply(&id, Ok(json!(took)));
                });
            }
            "interrupt" if self.codex_turn(&line).is_some() => {
                let id = line.get("id").cloned();
                let live = self.codex_turn(&line).map(|t| t.live());
                let link = Arc::clone(&self.link);
                let received = line.get("received").and_then(Value::as_u64);
                tokio::spawn(async move {
                    if let Some(live) = live {
                        live.interrupt(received).await;
                    }
                    if let Some(id) = id {
                        link.reply(&id, Ok(Value::Null));
                    }
                });
            }
            "read" | "finish" | "return" | "abort" | "done" if self.codex_turn(&line).is_some() => {
                let Some(turn) = self.codex_turn(&line) else {
                    return;
                };
                match kind.as_str() {
                    "read" => turn.read(),
                    "finish" => turn.finish(),
                    "return" => turn.stop(),
                    "abort" => turn.abort(),
                    _ => {
                        lock(&self.codex_turns).remove(&text(&line, "turn"));
                    }
                }
            }
            "codexClient" => {
                let id = text(&line, "client");
                let fake = line.get("fake").filter(|f| f.is_object()).map(|f| {
                    crate::codex::app_server::Fake {
                        node: text(f, "node"),
                        program: text(f, "program"),
                        scenario: text(f, "scenario"),
                        client: id.clone(),
                        unkillable: f.get("unkillable").and_then(Value::as_bool) == Some(true),
                    }
                });
                let options = crate::codex::client::ClientOptions::read(
                    &id,
                    line.get("options").unwrap_or(&Value::Null),
                    NodeContext::read(line.get("node")),
                    fake,
                );
                lock(&self.codex_clients).insert(
                    id,
                    crate::codex::client::Client::new(options, Arc::clone(&self.link)),
                );
            }
            "codexForget" => {
                lock(&self.codex_clients).remove(&text(&line, "client"));
            }
            "codexTurn" => {
                let Some(client) = lock(&self.codex_clients)
                    .get(&text(&line, "client"))
                    .cloned()
                else {
                    return;
                };
                let turn = crate::codex::CodexTurn::new(
                    &text(&line, "turn"),
                    client,
                    crate::codex::spec_of(&line),
                    Arc::clone(&self.link),
                );
                if line.get("aborted").and_then(Value::as_bool) == Some(true) {
                    turn.abort();
                }
                lock(&self.codex_turns).insert(text(&line, "turn"), turn);
            }
            "codexPrewarm" => {
                let Some(client) = lock(&self.codex_clients)
                    .get(&text(&line, "client"))
                    .cloned()
                else {
                    return;
                };
                client.prewarm(
                    line.get("resumeId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    object(&line, "thread"),
                    line.get("warmKey")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                );
            }
            "codexDropWarm" => crate::codex::client::drop_warm(),
            "codexSample" => {
                let id = line.get("id").cloned().unwrap_or(Value::Null);
                let Some(client) = lock(&self.codex_clients)
                    .get(&text(&line, "client"))
                    .cloned()
                else {
                    self.link.reply(
                        &id,
                        Err("The provider host has no such Codex client.".into()),
                    );
                    return;
                };
                // A sample is a turn as far as its signal goes: `abort` names it.
                let handle = crate::codex::CodexTurn::new(
                    &text(&line, "turn"),
                    Arc::clone(&client),
                    crate::codex::spec_of(&Value::Null),
                    Arc::clone(&self.link),
                );
                let aborted = handle.aborted();
                if line.get("aborted").and_then(Value::as_bool) == Some(true) {
                    handle.abort();
                }
                lock(&self.codex_turns).insert(text(&line, "turn"), handle);
                let link = Arc::clone(&self.link);
                let thread_id = text(&line, "threadId");
                let thread = object(&line, "thread");
                let request = line.get("request").cloned().unwrap_or(Value::Null);
                tokio::spawn(async move {
                    match client.sample(&thread_id, &thread, &request, aborted).await {
                        Ok(sample) => link.reply(&id, Ok(json!({ "sample": sample }))),
                        Err((error, pids)) => {
                            link.reply(&id, Ok(json!({ "error": error.to_json(&pids) })))
                        }
                    }
                });
            }
            "steer" => {
                let id = line.get("id").cloned().unwrap_or(Value::Null);
                let took = self.turn(&line).is_some_and(|t| {
                    t.steer(
                        &text(&line, "message"),
                        line.get("attachments"),
                        &text(&line, "uuid"),
                    )
                });
                self.link.reply(&id, Ok(json!(took)));
            }
            "interrupt" | "windDown" => {
                let id = line.get("id").cloned();
                let turn = self.turn(&line);
                let link = Arc::clone(&self.link);
                tokio::spawn(async move {
                    if let Some(turn) = turn {
                        turn.interrupt().await;
                    }
                    if let Some(id) = id {
                        link.reply(&id, Ok(Value::Null));
                    }
                });
            }
            "read" => {
                if let Some(turn) = self.turn(&line) {
                    turn.read();
                }
            }
            "finish" => {
                if let Some(turn) = self.turn(&line) {
                    turn.finish();
                }
            }
            "return" => {
                if let Some(turn) = self.turn(&line) {
                    turn.stop();
                }
            }
            "abort" => {
                if let Some(turn) = self.turn(&line) {
                    turn.abort();
                }
            }
            "done" => {
                lock(&self.turns).remove(&text(&line, "turn"));
            }
            "prewarm" => {
                if let Some(provider) = self.provider(&line) {
                    provider.prewarm(
                        &object(&line, "opts"),
                        &NodeContext::read(line.get("node")),
                        Reads::read(&line),
                    );
                }
            }
            "dropWarm" => {
                if let Some(provider) = self.provider(&line) {
                    provider.drop_warm();
                }
            }
            "describe" => {
                let id = line.get("id").cloned().unwrap_or(Value::Null);
                let answer = self.provider(&line).map_or(Value::Null, |p| {
                    p.describe(&object(&line, "opts"), &NodeContext::read(line.get("node")))
                });
                self.link.reply(&id, Ok(answer));
            }
            "answer" => {
                let id = line.get("id").and_then(Value::as_u64).unwrap_or(0);
                let outcome = match line.get("error") {
                    Some(error) => Err(error
                        .as_str()
                        .map_or_else(|| error.to_string(), str::to_string)),
                    None => Ok(line.get("value").cloned().unwrap_or(Value::Null)),
                };
                self.link.answered(id, outcome);
            }
            "queryMessage" => self.remote.message(
                &text(&line, "query"),
                line.get("message").cloned().unwrap_or(Value::Null),
            ),
            "queryEnd" => self.remote.end(
                &text(&line, "query"),
                line.get("error")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            ),
            "hook" => {
                let id = line.get("id").cloned().unwrap_or(Value::Null);
                let callback = line.get("callback").and_then(Value::as_u64).unwrap_or(0);
                let hook = usize::try_from(callback)
                    .ok()
                    .and_then(|c| self.remote.hook(&text(&line, "query"), c));
                let link = Arc::clone(&self.link);
                let input = line.get("input").cloned().unwrap_or(Value::Null);
                let tool_use_id = line
                    .get("toolUseId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                tokio::spawn(async move {
                    let outcome = match hook {
                        Some(hook) => hook(input, tool_use_id).await,
                        None => Err(format!("No hook numbered {callback}.")),
                    };
                    link.reply(&id, outcome);
                });
            }
            "outOfMemory" => {
                let id = line.get("id").cloned().unwrap_or(Value::Null);
                let run = text(&line, "runId");
                let link = Arc::clone(&self.link);
                tokio::spawn(async move {
                    let report = run_scopes().out_of_memory(&run).await;
                    link.reply(
                        &id,
                        Ok(report.map_or(Value::Null, |r| out_of_memory_json(&r))),
                    );
                });
            }
            "quiet" => {
                let id = line.get("id").cloned().unwrap_or(Value::Null);
                let (busy, lines) = crate::quiet::now();
                let exited = crate::claude::processes::open_exited();
                self.link.send_uncounted(json!({ "t": "reply", "id": id, "value": { "busy": busy + exited, "lines": lines } }));
            }
            "test" => self.test(&line),
            other => self.link.warn(&format!(
                "eo-provider-host: ignored a line of type {other:?}"
            )),
        }
    }

    /// The parity test's seams on this side: run scopes that record, and what they recorded.
    fn test(&self, line: &Value) {
        let id = line.get("id").cloned().unwrap_or(Value::Null);
        let answer = match text(line, "op").as_str() {
            "recordScopes" => {
                let recording = Arc::new(Recording::default());
                let restore = set_run_scopes(recording.clone());
                if let Some((_, previous)) = lock(&self.recording).replace((recording, Box::new(restore))) {
                    previous();
                }
                Ok(Value::Null)
            }
            "scopesReport" => Ok(lock(&self.recording).as_ref().map_or(Value::Null, |(r, _)| json!({ "planned": *lock(&r.planned), "handedOver": *lock(&r.handed_over) }))),
            "restoreScopes" => {
                if let Some((_, restore)) = lock(&self.recording).take() {
                    restore();
                }
                Ok(Value::Null)
            }
            other => Err(format!("No test seam {other:?}.")),
        };
        self.link.reply(&id, answer);
    }
}

fn out_of_memory_json(report: &RunOutOfMemory) -> Value {
    json!({
        "runId": report.run_id,
        "unit": report.unit,
        "memoryMaxMb": report.memory_max_mb,
        "limitReached": report.limit_reached,
        "killed": report.killed.as_ref().map(|k| json!({ "pid": k.pid, "name": k.name, "how": k.how.name() })),
    })
}

/// A turn's controls, shared out of the table for one line.
pub type TurnHandleRef = TurnHandle;
