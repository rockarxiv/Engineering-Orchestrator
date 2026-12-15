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
use crate::codex::provider::{CodexProvider, TurnContext, TurnHandle as CodexTurnHandle};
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
    /// Codex's adapters and their turns (`rustCodexProvider`), by Node's ids.
    codex_providers: Mutex<HashMap<String, Arc<CodexProvider>>>,
    codex_turns: Mutex<HashMap<String, Arc<CodexTurnHandle>>>,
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
            codex_providers: Mutex::default(),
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

    fn codex_turn(&self, line: &Value) -> Option<Arc<CodexTurnHandle>> {
        lock(&self.codex_turns).get(&text(line, "turn")).cloned()
    }

    fn codex_provider(&self, line: &Value) -> Option<Arc<CodexProvider>> {
        let id = text(line, "provider");
        let found = lock(&self.codex_providers).get(&id).cloned();
        if found.is_none() {
            self.link
                .warn(&format!("eo-provider-host: no Codex provider {id:?}"));
        }
        found
    }

    /// A Codex turn's context: its id, Node's process, and the stand-in it runs on in a test.
    fn codex_context(line: &Value) -> TurnContext {
        let turn = text(line, "turn");
        TurnContext {
            turn: turn.clone(),
            node: NodeContext::read(line.get("node")),
            fake: line.get("fake").filter(|f| f.is_object()).map(|f| {
                crate::codex::app_server::Fake {
                    node: text(f, "node"),
                    program: text(f, "program"),
                    scenario: text(f, "scenario"),
                    client: text(f, "standIn"),
                    unkillable: f.get("unkillable").and_then(Value::as_bool) == Some(true),
                }
            }),
        }
    }

    fn codex_turn_opened(&self, line: &Value, handle: Arc<CodexTurnHandle>) {
        if line.get("aborted").and_then(Value::as_bool) == Some(true) {
            handle.abort();
        }
        lock(&self.codex_turns).insert(text(line, "turn"), handle);
    }

    /// One of Node's requests about Codex outside a turn, answered when it is done.
    fn codex_request(&self, kind: &str, line: &Value) {
        let id = line.get("id").cloned().unwrap_or(Value::Null);
        let link = Arc::clone(&self.link);
        let node = NodeContext::read(line.get("node"));
        let args = line.clone();
        let kind = kind.to_string();
        // Work nothing outside the host can see until it answers (`quiet`).
        let busy = crate::quiet::Busy::start();
        tokio::spawn(async move {
            let _busy = busy;
            let executable = args
                .get("executablePath")
                .and_then(Value::as_str)
                .filter(|e| !e.is_empty())
                .map(str::to_string);
            let strings = |v: Option<&Value>| -> Vec<String> {
                v.and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let answer = match kind.as_str() {
                "codexChooseHome" => {
                    let person = crate::codex::home::Person::of(&node);
                    let roots = strings(args.get("roots"));
                    crate::codex::home::choose(
                        &roots,
                        &text(&args, "agentId"),
                        args.get("itemId").and_then(Value::as_str),
                        &person,
                    )
                    .await
                    .to_json()
                }
                "codexSideCallHome" => {
                    let person = crate::codex::home::Person::of(&node);
                    match crate::codex::home::side_call_home(&strings(args.get("roots")), &person)
                        .await
                    {
                        Ok(path) => json!({ "ok": true, "path": path }),
                        Err(problem) => json!({ "ok": false, "problem": problem }),
                    }
                }
                "codexSweep" => {
                    let roots = strings(args.get("roots"));
                    let person = crate::codex::home::Person::of(&node);
                    let keyring = crate::codex::home::sign_in_in_keyring(&person.codex_home());
                    let asking = Arc::clone(&link);
                    // Which sweep asks, so Node answers with that sweep's `keep`.
                    let sweep = args.get("sweep").cloned().unwrap_or(Value::Null);
                    let keep =
                        move |agent: String,
                              item: Option<String>|
                              -> futures::future::BoxFuture<'static, bool> {
                            let asking = Arc::clone(&asking);
                            let sweep = sweep.clone();
                            Box::pin(async move {
                                if keyring {
                                    return false;
                                }
                                asking
                                    .ask(
                                        "codexHomeKept",
                                        json!({ "sweep": sweep, "agentId": agent, "itemId": item }),
                                    )
                                    .await
                                    .ok()
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(true)
                            })
                        };
                    let mut removed = Vec::new();
                    for root in roots {
                        removed.extend(crate::codex::home::sweep(&root, &keep).await);
                    }
                    json!(removed)
                }
                "codexModels" => {
                    crate::codex::models::fetch_models(executable.as_deref(), &node, &link).await
                }
                "codexModelsCached" => {
                    crate::codex::models::cached_models(executable.as_deref(), &node, &link).await
                }
                "claudeModels" => {
                    crate::claude::models::fetch_models(executable.as_deref(), &node).await
                }
                "smallModelDefault" => {
                    crate::codex::models::default_small_model(
                        &text(&args, "backend"),
                        &text(&args, "claudeDefault"),
                        executable.as_deref(),
                        &node,
                        &link,
                    )
                    .await
                }
                "defaultAgentModel" => {
                    crate::codex::models::default_agent_model(
                        &text(&args, "backend"),
                        executable.as_deref(),
                        &node,
                        &link,
                    )
                    .await
                }
                "planUsage" => match text(&args, "backend").as_str() {
                    "claude" => {
                        crate::claude::usage::plan_usage(
                            executable.as_deref(),
                            args.get("apiKey").and_then(Value::as_str),
                            &node,
                            &link,
                        )
                        .await
                    }
                    "codex" => {
                        crate::codex::models::plan_usage(executable.as_deref(), &node, &link).await
                    }
                    _ => json!({ "ok": false }),
                },
                _ => Value::Null,
            };
            link.reply(&id, Ok(answer));
        });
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
                let turn = self.codex_turn(&line);
                let link = Arc::clone(&self.link);
                let message = text(&line, "message");
                let attachments = line.get("attachments").cloned();
                tokio::spawn(async move {
                    let took = match turn {
                        Some(turn) => turn.steer(&message, attachments.as_ref()).await,
                        None => false,
                    };
                    link.reply(&id, Ok(json!(took)));
                });
            }
            "interrupt" if self.codex_turn(&line).is_some() => {
                let id = line.get("id").cloned();
                let turn = self.codex_turn(&line);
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
            "pull" | "return" | "abort" | "windDown" | "done"
                if self.codex_turn(&line).is_some() =>
            {
                let Some(turn) = self.codex_turn(&line) else {
                    return;
                };
                match kind.as_str() {
                    "pull" => turn.pull(),
                    "return" => turn.stop(),
                    "abort" => turn.abort(),
                    "windDown" => turn.wind_down(),
                    _ => {
                        lock(&self.codex_turns).remove(&text(&line, "turn"));
                    }
                }
            }
            "codexProvider" => {
                let id = text(&line, "provider");
                let provider = CodexProvider::new(
                    &id,
                    Arc::clone(&self.link),
                    line.get("options").unwrap_or(&Value::Null),
                );
                lock(&self.codex_providers).insert(id, provider);
            }
            "codexForget" => {
                lock(&self.codex_providers).remove(&text(&line, "provider"));
            }
            "codexStart" | "codexResume" | "codexFork" | "codexSideCall" => {
                let Some(provider) = self.codex_provider(&line) else {
                    self.link.send(json!({ "t": "end", "turn": text(&line, "turn"), "error": { "kind": "error", "message": "The provider host has no such provider." } }));
                    return;
                };
                let context = Self::codex_context(&line);
                let opts = object(&line, "opts");
                let given =
                    crate::codex::skills::Given::read(line.get("skills").unwrap_or(&Value::Null));
                let handle = match kind.as_str() {
                    "codexStart" => provider.start(context, opts, given),
                    "codexResume" => provider.resume(
                        context,
                        text(&line, "threadId"),
                        text(&line, "message"),
                        opts,
                        given,
                    ),
                    "codexFork" => provider.fork(
                        context,
                        text(&line, "threadId"),
                        text(&line, "message"),
                        opts,
                        given,
                        None,
                    ),
                    _ => provider.side_call(context, opts),
                };
                self.codex_turn_opened(&line, handle);
            }
            "codexPrewarm" => {
                if let Some(provider) = self.codex_provider(&line) {
                    provider.prewarm(Self::codex_context(&line), object(&line, "opts"));
                }
            }
            "codexDropWarm" => crate::codex::client::drop_warm(),
            "codexChooseHome" | "codexSideCallHome" | "codexSweep" | "codexModels"
            | "codexModelsCached" | "claudeModels" | "smallModelDefault" | "defaultAgentModel"
            | "planUsage" => {
                self.codex_request(&kind, &line);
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
