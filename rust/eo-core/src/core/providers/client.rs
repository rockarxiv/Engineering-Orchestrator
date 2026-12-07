//! [`ProviderHostClient`]: `providers/rustProvider.ts`'s `ProviderHost`, `HostTurn`,
//! `rustClaudeProvider` and `rustCodexProvider`, the other way round — the core, not Node, drives
//! `rust/eo-provider-host` over `rust/eo-provider-host/PROTOCOL.md`.
//!
//! **The process.** One host per client, started on first use and again if it ever exits (every
//! open turn then fails closed as `turn_not_ended`, every request with the reason). It is spawned
//! with `windowsHide`, stdin and stdout piped and stderr inherited, as the root of a
//! [`ProcessTree`] that is **not contained**, so the exit backstop
//! ([`eo_process::kill_all_process_trees_sync`], which [`eo_process::ExitBackstop`] runs) ends it
//! and, by parentage, every CLI it started; dropping the client kills its tree too.
//!
//! **The lines** are the TypeScript's, in its order and with its ids: one counter for providers
//! (`p`), turns (`t`), leases (`l`), sweeps and warm turns (`w`) and requests, a registration
//! sent again whenever the host is started, a Claude turn sent when it is first read, steered or
//! interrupted (`read`, `over`, `finish`), a Codex turn sent when it is built and pulled event by
//! event (`pull`), `done` once its `end` is read. `apps/shell/tests/ported/provider_client.rs` holds the lines
//! to the ones `rustProvider.ts` exchanges with the same scripted hosts.
//!
//! **The asks** are answered as Node answered them: `uuid` from the core's [`Ids`]; `searchNudge`
//! from the provider's [`SearchNudge`] with the turn's repository server, qualified in the spelling
//! the host names (EO-198: Claude's `mcp__repo__x`, Codex's `repo/x`); `fencedCall` from the
//! [`Fence`], a fence that could not decide answered as a `push_unverified` refusal (EO-926);
//! `codexReads` with the admin bearer (leased here, released when the host says), the declared
//! values and the home; the sweep's `codexHomeKept`; `dateParse` and `now`.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Notify, mpsc, oneshot};

use eo_process::{ChildProcess, EndableProcess, ProcessTree, ProcessTreeOptions};

use super::admin_delivery::AdminMcpDispatch;
use super::seams::{Fence, LocalFuture, NodeContext, SearchNudge};
use crate::core::clock::Clock;
use crate::core::ids::Ids;
use crate::core::supervisor::side_call_slots::AbortSignal;

/// One line of the protocol: a JSON object with its `t`.
pub type Line = Map<String, Value>;

fn line(value: Value) -> Line {
    match value {
        Value::Object(line) => line,
        _ => Map::new(),
    }
}

/// `admin(directory)`: the turn's bearer, where the grant allows one (EO-444).
pub type AdminFn = Rc<dyn Fn(Option<&str>) -> Option<AdminMcpDispatch>>;
/// `attachmentEnv(variables)`: `{ env, withheld }`.
pub type AttachmentEnvFn = Rc<dyn Fn(&Map<String, Value>) -> Value>;
/// A callback told one value (`onUnmappedMessage`, `onUnmappedEvent`).
pub type ReportFn = Rc<dyn Fn(&Value)>;
/// A callback told one value that may fail (`onSuggestionOutcome`, `onSuggestionSpend`).
pub type ReportingFn = Rc<dyn Fn(&Value) -> Result<(), String>>;
/// A callback told one text (`onSkillsSection`, `onSideCallCatalog`).
pub type SaidFn = Rc<dyn Fn(&str)>;
/// `searchHookTrust(command, matcher)`.
pub type HookTrustFn = Rc<dyn Fn(&str, &str) -> Value>;
/// `codexHome(itemId)`: a home, or what it threw.
pub type CodexHomeFn = Rc<dyn Fn(Option<&str>) -> Result<Option<String>, String>>;
/// `serverSecret(serverId, name, variables)`.
pub type ServerSecretFn =
    Rc<dyn Fn(&str, &str, &Map<String, Value>) -> Result<ServerSecretRead, String>>;
/// `sideCallModelCaches(home)`.
pub type ModelCachesFn = Rc<dyn Fn(&str) -> Value>;
/// `listSideCallModels(home, signal)`.
pub type ListModelsFn =
    Rc<dyn Fn(&str, Option<&AbortSignal>) -> LocalFuture<Result<Value, String>>>;
/// `Date.parse(text)`; `None` for `NaN`.
pub type DateParseFn = Rc<dyn Fn(&str) -> Option<f64>>;
/// The sweep's `keep(agentId, itemId)`.
pub type KeepFn = Rc<dyn Fn(&str, Option<&str>) -> bool>;
/// `apiKey()`.
pub type ApiKeyFn = Rc<dyn Fn() -> Option<String>>;
/// The parity test's stand-in for the SDK's `query` (`runQuery`; PROTOCOL.md, "The parity seam: a
/// remote query"): handed each query the host opens for a provider registered with one, as
/// `rustProvider.ts`'s `openQuery` hands it the proof's. Only `apps/shell/tests/provider_parity.rs`
/// passes it.
pub type RunQueryFn = Rc<dyn Fn(RemoteQuery)>;
/// The parity test's stand-in for Codex's app-server (`standIn`), read when each turn is built, as
/// `rustCodexProvider`'s `fake()` reads it. Only `apps/shell/tests/provider_parity.rs` passes it.
pub type StandInFn = Rc<dyn Fn() -> Option<StandIn>>;
type Reply = oneshot::Sender<Result<Value, String>>;

/// How the host is started: its binary, the arguments, and what is added to the shell's own
/// environment (a test's script, say).
#[derive(Clone, Debug)]
pub struct Launch {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

impl Launch {
    pub fn binary(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
        }
    }
}

/// What the client answers with that is not its own.
#[derive(Clone)]
pub struct Seams {
    pub node: Rc<dyn NodeContext>,
    pub fence: Rc<dyn Fence>,
    pub ids: Arc<dyn Ids>,
    pub clock: Arc<dyn Clock>,
    /// `Date.parse(text)`, as V8 reads a usage limit's reset; `None` for `NaN`.
    pub date_parse: DateParseFn,
}

/// A turn's error, as Node put it back on what it threw (`errorOf`).
#[derive(Debug, Clone, PartialEq)]
pub enum TurnError {
    ThreadNotFound {
        thread_id: String,
        provider: String,
    },
    TurnNotEnded {
        provider: String,
        pids: Vec<i64>,
        detail: Option<String>,
    },
    Error {
        name: Option<String>,
        message: String,
    },
}

impl TurnError {
    /// `errorOf(error)`.
    pub fn of(said: &Value) -> Self {
        let provider = said["provider"].as_str().unwrap_or("claude").to_owned();
        match said["kind"].as_str() {
            Some("thread_not_found") => Self::ThreadNotFound {
                thread_id: said["threadId"].as_str().unwrap_or_default().to_owned(),
                provider,
            },
            Some("turn_not_ended") => Self::TurnNotEnded {
                provider,
                pids: said["pids"]
                    .as_array()
                    .map(|pids| pids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default(),
                detail: said["detail"]
                    .as_str()
                    .filter(|detail| !detail.is_empty())
                    .map(str::to_owned),
            },
            _ => Self::Error {
                name: said["name"]
                    .as_str()
                    .filter(|name| *name != "Error")
                    .map(str::to_owned),
                message: said["message"]
                    .as_str()
                    .unwrap_or("The provider host ended the turn.")
                    .to_owned(),
            },
        }
    }

    /// The error's `message`, as the TypeScript classes word it.
    pub fn message(&self) -> String {
        match self {
            Self::ThreadNotFound {
                thread_id,
                provider,
            } => format!(
                "The \"{provider}\" backend has no conversation with session id \"{thread_id}\"."
            ),
            Self::TurnNotEnded {
                provider,
                pids,
                detail,
            } => detail.clone().unwrap_or_else(|| {
                let who = if pids.is_empty() {
                    String::new()
                } else {
                    let pids: Vec<String> = pids.iter().map(i64::to_string).collect();
                    format!(" (pid {})", pids.join(", "))
                };
                format!("The \"{provider}\" turn EO stopped reading did not exit{who}, even after SIGKILL.")
            }),
            Self::Error { message, .. } => message.clone(),
        }
    }

    /// The error's `name`.
    pub fn name(&self) -> String {
        match self {
            Self::ThreadNotFound { .. } => "ThreadNotFoundError".into(),
            Self::TurnNotEnded { .. } => "TurnNotEndedError".into(),
            Self::Error { name, .. } => name.clone().unwrap_or_else(|| "Error".into()),
        }
    }
}

// ── Options ─────────────────────────────────────────────────────────

/// `ClaudeProviderOptions`: its data, and the functions Node held.
#[derive(Clone, Default)]
pub struct ClaudeOptions {
    pub config: Option<Value>,
    pub enable_comment_tool: Option<bool>,
    pub eo_mcp: Option<Value>,
    pub executable_path: Option<String>,
    pub process_grace_ms: Option<u64>,
    pub search_nudge: Option<Rc<dyn SearchNudge>>,
    /// `admin(cwd)`: the turn's bearer (EO-444), where the grant allows one.
    pub admin: Option<AdminFn>,
    /// `attachmentEnv(variables)`: `{ env, withheld }` for the attached servers (EO-107).
    pub attachment_env: Option<AttachmentEnvFn>,
    /// `apiKey()`, read per turn (EO-84).
    pub api_key: Option<ApiKeyFn>,
    pub on_unmapped_message: Option<ReportFn>,
    /// The parity test's `runQuery` (registered as `remoteQuery`); `None` in production.
    pub run_query: Option<RunQueryFn>,
}

/// What `serverSecret(serverId, name, variables)` answers (`ServerSecretRead`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerSecretRead {
    Value(String),
    None,
    /// `SECRET_WITHHELD`: the variable must arrive unset.
    Withheld,
}

/// `RustCodexOptions`: `CodexProviderOptions`' data and the functions Node held.
#[derive(Clone, Default)]
pub struct CodexOptions {
    pub executable_path: Option<String>,
    pub config: Option<Value>,
    pub eo_mcp: Option<Value>,
    pub attached_servers: Option<Value>,
    pub attached_skills: Option<Value>,
    pub search_hook_command_path: Option<String>,
    pub suggestion_timeout_ms: Option<u64>,
    /// `{ roots, agentId }`: the agent's own home, made ready in the host (EO-378).
    pub codex_homes: Option<Value>,
    pub side_call_homes: Option<Value>,
    pub shutdown_grace_ms: Option<u64>,
    pub kill_grace_ms: Option<u64>,
    pub search_nudge: Option<Rc<dyn SearchNudge>>,
    pub search_hook_trust: Option<HookTrustFn>,
    /// `codexHome(itemId)`: a home where Node names one; `Err` is what it threw.
    pub codex_home: Option<CodexHomeFn>,
    pub admin: Option<AdminFn>,
    pub server_secret: Option<ServerSecretFn>,
    pub on_unmapped_event: Option<ReportFn>,
    pub side_call_model_caches: Option<ModelCachesFn>,
    pub list_side_call_models: Option<ListModelsFn>,
    pub on_side_call_catalog: Option<SaidFn>,
    /// The parity test's stand-in for the app-server; `None` in production.
    pub stand_in: Option<StandInFn>,
}

/// The parity test's stand-in for `codex app-server` (`testing/fakeCodexAppServer.mjs`), run by
/// the host as `<node> <program> <scenario> <EO's arguments…>`; `seen` is told each
/// `appServerLaunch` and `appServerSent` line the host reports of it.
#[derive(Clone)]
pub struct StandIn {
    pub node: String,
    pub program: String,
    pub scenario: String,
    pub unkillable: bool,
    pub seen: ReportFn,
}

/// What the adapter says into a remote query (`queryInput`, `queryInputEnd`, `queryAbort`).
#[derive(Debug, Clone, PartialEq)]
pub enum QueryInput {
    /// A user message: the prompt, or a steer.
    Message(Value),
    /// The prompt stream ended; `after_result: Some(false)` is `return()` — stop now.
    End { after_result: Option<bool> },
    /// The options' `abortController` fired.
    Abort,
}

struct QueryState {
    input: mpsc::UnboundedSender<QueryInput>,
    interrupts: Cell<usize>,
    interrupted: Notify,
}

/// One query the host opened on a provider registered with a [`RunQueryFn`]: the options the Rust
/// adapter built, what it says into the query, and the way back (`queryMessage`, `queryEnd`, the
/// hooks).
pub struct RemoteQuery {
    pub id: String,
    pub provider: String,
    pub turn: String,
    /// What the adapter would have handed `sdk.query`, less its functions.
    pub options: Value,
    /// The hooks' plan (`{ PreToolUse: [{ matcher?, callbacks }] }`), each callback numbered in order.
    pub hooks: Value,
    client: ProviderHostClient,
    input: mpsc::UnboundedReceiver<QueryInput>,
    state: Rc<QueryState>,
}

impl RemoteQuery {
    /// One SDK message, as the stand-in's iterator yielded it.
    pub fn say(&self, message: Value) {
        self.client.send(line(
            json!({ "t": "queryMessage", "query": self.id, "message": message }),
        ));
    }

    /// The stand-in's iterator ended, or threw `error`.
    pub fn end(&self, error: Option<&str>) {
        let mut said = line(json!({ "t": "queryEnd", "query": self.id }));
        if let Some(error) = error {
            said.insert("error".into(), json!(error));
        }
        self.client.send(said);
    }

    /// The next thing the adapter said into the query; `None` once the client has gone.
    pub async fn next_input(&mut self) -> Option<QueryInput> {
        self.input.recv().await
    }

    /// What was said into the query and not read yet, without waiting.
    pub fn try_input(&mut self) -> Option<QueryInput> {
        self.input.try_recv().ok()
    }

    /// Calls hook `callback` of the plan, as the SDK would before a tool runs.
    pub fn hook(
        &self,
        callback: u64,
        input: Value,
        tool_use_id: Option<&str>,
    ) -> impl std::future::Future<Output = Result<Value, String>> + use<> {
        self.client.0.request(line(json!({
            "t": "hook",
            "query": self.id,
            "callback": callback,
            "input": input,
            "toolUseId": tool_use_id,
        })))
    }

    /// How many times the adapter has interrupted the query (`queryInterrupt`).
    pub fn interrupts(&self) -> usize {
        self.state.interrupts.get()
    }

    /// Resolves at the adapter's next interrupt (or at once for one not yet waited on).
    pub async fn interrupted(&self) {
        self.state.interrupted.notified().await;
    }
}

/// `codexDeclaredValues(options, variables)`: the delivered servers' declared values, the
/// secrets first and the run's variables only for a name none filled or withheld (EO-488).
pub fn codex_declared_values(
    options: &CodexOptions,
    variables: &Map<String, Value>,
) -> Result<(Map<String, Value>, Vec<String>), String> {
    let Some(read) = &options.server_secret else {
        return Ok((Map::new(), Vec::new()));
    };
    let servers: Vec<&Value> = options
        .attached_servers
        .as_ref()
        .and_then(Value::as_array)
        .map(|servers| {
            servers
                .iter()
                .filter(|server| super::plugin_directory::is_deliverable_server(server))
                .collect()
        })
        .unwrap_or_default();
    let mut values: Vec<(String, String)> = Vec::new();
    let mut withheld: Vec<String> = Vec::new();
    let none = Map::new();
    let names = |server: &Value| -> Vec<String> {
        server["envNames"]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    for server in &servers {
        let id = server["id"].as_str().unwrap_or_default();
        for name in names(server) {
            match read(id, &name, &none)? {
                ServerSecretRead::None => {}
                ServerSecretRead::Value(value) => {
                    match values.iter_mut().find(|(key, _)| *key == name) {
                        Some(entry) => entry.1 = value,
                        None => values.push((name.clone(), value)),
                    }
                    withheld.retain(|held| *held != name);
                }
                ServerSecretRead::Withheld => {
                    values.retain(|(key, _)| *key != name);
                    if !withheld.contains(&name) {
                        withheld.push(name);
                    }
                }
            }
        }
    }
    for server in &servers {
        let id = server["id"].as_str().unwrap_or_default();
        for name in names(server) {
            if values.iter().any(|(key, _)| *key == name) || withheld.contains(&name) {
                continue;
            }
            if let ServerSecretRead::Value(value) = read(id, &name, variables)? {
                values.push((name, value));
            }
        }
    }
    let values: Map<String, Value> = values
        .into_iter()
        .map(|(name, value)| (name, Value::String(value)))
        .collect();
    let values = super::fingerprint::js_entries(&values)
        .into_iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Ok((values, withheld))
}

/// A turn's options: the data the host reads (`turnData`: no function, no `signal` or
/// `windDown`, `repositoryMcp.knows` as a flag), and the functions and signals Node kept.
#[derive(Clone, Default)]
pub struct TurnOptions {
    pub data: Map<String, Value>,
    pub signal: Option<AbortSignal>,
    pub wind_down: Option<AbortSignal>,
    pub on_skills_section: Option<SaidFn>,
    pub on_suggestion_outcome: Option<ReportingFn>,
    pub on_suggestion_spend: Option<ReportingFn>,
}

impl TurnOptions {
    pub fn of(data: Value) -> Self {
        Self {
            data: line(data),
            ..Self::default()
        }
    }

    fn text(&self, key: &str) -> Option<&str> {
        self.data.get(key).and_then(Value::as_str)
    }

    fn variables(&self) -> Map<String, Value> {
        self.data
            .get("environmentVariables")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    fn repository(&self) -> Option<Value> {
        self.data
            .get("repositoryMcp")
            .filter(|server| server.is_object())
            .cloned()
    }
}

// ── The client ──────────────────────────────────────────────────────

struct Reports {
    on_suggestion_outcome: Option<ReportingFn>,
    on_suggestion_spend: Option<ReportingFn>,
    signal: Option<AbortSignal>,
}

#[derive(Default)]
struct ProviderEntry {
    claude: Option<ClaudeOptions>,
    codex: Option<CodexOptions>,
}

struct Running {
    generation: u64,
    writer: mpsc::UnboundedSender<String>,
    tree: Option<Arc<ProcessTree>>,
    process: Option<Arc<ChildProcess>>,
}

struct Inner {
    launch: Launch,
    seams: Seams,
    me: Weak<Inner>,
    running: RefCell<Option<Running>>,
    generation: Cell<u64>,
    next_id: Cell<u64>,
    replies: RefCell<Vec<(u64, Reply)>>,
    turns: RefCell<Vec<(String, Rc<TurnState>)>>,
    providers: RefCell<Vec<(String, Rc<ProviderEntry>)>>,
    registrations: RefCell<Vec<(String, Line)>>,
    leases: RefCell<Vec<(String, Rc<AdminMcpDispatch>)>>,
    sweeps: RefCell<Vec<(String, KeepFn)>>,
    queries: RefCell<Vec<(String, Rc<QueryState>)>>,
    stand_ins: RefCell<Vec<(String, ReportFn)>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // The backstop for a client let go of: its host's tree goes with it.
        if let Some(running) = self.running.borrow_mut().take()
            && let Some(tree) = running.tree
        {
            tree.kill_sync();
        }
    }
}

fn find<'a, T>(entries: &'a [(String, T)], key: &str) -> Option<&'a T> {
    entries
        .iter()
        .find(|(id, _)| id == key)
        .map(|(_, value)| value)
}

fn take<T>(entries: &RefCell<Vec<(String, T)>>, key: &str) -> Option<T> {
    let mut entries = entries.borrow_mut();
    let at = entries.iter().position(|(id, _)| id == key)?;
    Some(entries.remove(at).1)
}

/// The provider host, as the core drives it.
#[derive(Clone)]
pub struct ProviderHostClient(Rc<Inner>);

impl ProviderHostClient {
    /// A client of the host `launch` starts. Nothing is started until the first line is sent.
    pub fn new(launch: Launch, seams: Seams) -> Self {
        Self(Rc::new_cyclic(|me| Inner {
            launch,
            seams,
            me: me.clone(),
            running: RefCell::new(None),
            generation: Cell::new(0),
            next_id: Cell::new(0),
            replies: RefCell::new(Vec::new()),
            turns: RefCell::new(Vec::new()),
            providers: RefCell::new(Vec::new()),
            registrations: RefCell::new(Vec::new()),
            leases: RefCell::new(Vec::new()),
            sweeps: RefCell::new(Vec::new()),
            queries: RefCell::new(Vec::new()),
            stand_ins: RefCell::new(Vec::new()),
        }))
    }

    /// Whether the host is running now.
    pub fn running(&self) -> bool {
        self.0.running.borrow().is_some()
    }

    /// The host's pid, while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.0
            .running
            .borrow()
            .as_ref()
            .and_then(|running| running.process.as_ref())
            .and_then(|process| process.pid())
    }

    /// A fresh id for a turn, a provider or a lease.
    pub fn id(&self, prefix: &str) -> String {
        self.0.id(prefix)
    }

    /// Sends one line, starting the host first where it is not running.
    pub fn send(&self, line: Line) {
        self.0.send(line);
    }

    /// Sends a line with a fresh `id` and waits for its `reply`.
    pub async fn request(&self, line: Line) -> Result<Value, String> {
        self.0.request(line).await
    }

    /// `quiet()`: `{ busy, lines }`, or `None` when the host is not running.
    pub async fn quiet(&self) -> Option<Value> {
        if !self.running() {
            return None;
        }
        self.request(line(json!({ "t": "quiet" }))).await.ok()
    }

    /// `outOfMemory(runId)`: the run's `RunOutOfMemory`, or null (EO-738).
    pub async fn out_of_memory(&self, run_id: &str) -> Value {
        if !self.running() {
            return Value::Null;
        }
        self.request(line(json!({ "t": "outOfMemory", "runId": run_id })))
            .await
            .unwrap_or(Value::Null)
    }

    /// `ask(t, args)`: one of the host's answers about Codex outside a turn, with Node's context.
    pub async fn ask(&self, t: &str, args: Map<String, Value>) -> Result<Value, String> {
        let mut asked = Line::new();
        asked.insert("t".into(), json!(t));
        asked.extend(args);
        asked.insert("node".into(), self.0.seams.node.node());
        self.request(asked).await
    }

    /// `sweepCodexHomes(roots, keep)`: the host's sweep, asking `keep` of each home before it is
    /// claimed (`codexHomeKept`).
    pub async fn sweep_codex_homes(&self, roots: &[String], keep: KeepFn) -> Result<Value, String> {
        let sweep = self.id("w");
        self.0.sweeps.borrow_mut().push((sweep.clone(), keep));
        let mut args = Map::new();
        args.insert("sweep".into(), json!(sweep));
        args.insert("roots".into(), json!(roots));
        let answer = self.ask("codexSweep", args).await;
        take(&self.0.sweeps, &sweep);
        answer
    }

    /// `rustCodexHomeChoice(host, roots, agentId, itemId)`: `chooseCodexHome`, in the host.
    pub async fn codex_home_choice(
        &self,
        roots: &[String],
        agent_id: &str,
        item_id: Option<&str>,
    ) -> Result<Value, String> {
        let mut args = Map::new();
        args.insert("roots".into(), json!(roots));
        args.insert("agentId".into(), json!(agent_id));
        if let Some(item) = item_id {
            args.insert("itemId".into(), json!(item));
        }
        let answer = self.ask("codexChooseHome", args).await?;
        if answer["kind"] == "thrown" {
            return Err(answer["message"].as_str().unwrap_or_default().to_owned());
        }
        Ok(answer)
    }

    /// `once(mode, input)`: a one-shot answer (PROTOCOL.md, "One-shot modes"), run synchronously
    /// as `spawnSync` ran it.
    pub fn once(&self, mode: &str, input: &Value) -> Result<Value, String> {
        use std::io::Write;
        let mut command = std::process::Command::new(&self.0.launch.program);
        command
            .args(&self.0.launch.args)
            .arg(mode)
            .envs(self.0.launch.env.iter().map(|(key, value)| (key, value)))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        eo_process::sys::hide_window_std(&mut command);
        let ran = command.spawn().and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(input.to_string().as_bytes())?;
            }
            child.wait_with_output()
        });
        match ran {
            Ok(output) if output.status.success() => {
                serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
            }
            Ok(output) => {
                let said = String::from_utf8_lossy(&output.stderr).into_owned();
                let status = output
                    .status
                    .code()
                    .map_or_else(|| "null".to_owned(), |code| code.to_string());
                Err(format!(
                    "The provider host could not answer {mode}: {}",
                    if said.is_empty() { status } else { said }
                ))
            }
            Err(error) => Err(format!(
                "The provider host could not answer {mode}: {error}"
            )),
        }
    }

    /// `register("claude", options)`: one Claude adapter instance.
    pub fn register_claude(&self, options: ClaudeOptions) -> ClaudeProvider {
        let provider = self.id("p");
        let mut data = Map::new();
        if let Some(config) = &options.config {
            data.insert("config".into(), config.clone());
        }
        if let Some(enable) = options.enable_comment_tool {
            data.insert("enableCommentTool".into(), json!(enable));
        }
        if let Some(eo_mcp) = &options.eo_mcp {
            data.insert("eoMcp".into(), eo_mcp.clone());
        }
        if let Some(path) = options
            .executable_path
            .as_deref()
            .filter(|path| !path.is_empty())
        {
            data.insert("executablePath".into(), json!(path));
        }
        if let Some(grace) = options.process_grace_ms {
            data.insert("processGraceMs".into(), json!(grace));
        }
        data.insert("searchNudge".into(), json!(options.search_nudge.is_some()));
        data.insert("remoteQuery".into(), json!(options.run_query.is_some()));
        data.insert("unkillable".into(), json!(false));
        let registration = line(json!({
            "t": "provider",
            "provider": provider,
            "backend": "claude",
            "options": data,
        }));
        let entry = Rc::new(ProviderEntry {
            claude: Some(options),
            codex: None,
        });
        self.0
            .registrations
            .borrow_mut()
            .push((provider.clone(), registration.clone()));
        self.0
            .providers
            .borrow_mut()
            .push((provider.clone(), Rc::clone(&entry)));
        self.send(registration);
        ClaudeProvider {
            client: self.clone(),
            provider,
            entry,
        }
    }

    /// `registerCodex(options)`: one Codex adapter instance.
    pub fn register_codex(&self, options: CodexOptions) -> CodexProvider {
        let provider = self.id("p");
        let mut data = Map::new();
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                data.insert(key.into(), value);
            }
        };
        put(
            "executablePath",
            options
                .executable_path
                .clone()
                .filter(|path| !path.is_empty())
                .map(Value::String),
        );
        put("config", options.config.clone());
        put("eoMcp", options.eo_mcp.clone());
        put("attachedServers", options.attached_servers.clone());
        put("attachedSkills", options.attached_skills.clone());
        put(
            "searchHookCommandPath",
            options
                .search_hook_command_path
                .clone()
                .filter(|path| !path.is_empty())
                .map(Value::String),
        );
        put(
            "suggestionTimeoutMs",
            options.suggestion_timeout_ms.map(|ms| json!(ms)),
        );
        put("codexHomes", options.codex_homes.clone());
        put("sideCallHomes", options.side_call_homes.clone());
        put(
            "shutdownGraceMs",
            options.shutdown_grace_ms.map(|ms| json!(ms)),
        );
        put("killGraceMs", options.kill_grace_ms.map(|ms| json!(ms)));
        data.insert("searchNudge".into(), json!(options.search_nudge.is_some()));
        data.insert(
            "searchHookTrust".into(),
            json!(options.search_hook_trust.is_some()),
        );
        data.insert("codexHome".into(), json!(options.codex_home.is_some()));
        data.insert(
            "reads".into(),
            json!(options.admin.is_some() || options.server_secret.is_some()),
        );
        data.insert(
            "onUnmappedEvent".into(),
            json!(options.on_unmapped_event.is_some()),
        );
        data.insert(
            "sideCallModelCaches".into(),
            json!(options.side_call_model_caches.is_some()),
        );
        data.insert(
            "listSideCallModels".into(),
            json!(options.list_side_call_models.is_some()),
        );
        let registration =
            line(json!({ "t": "codexProvider", "provider": provider, "options": data }));
        let entry = Rc::new(ProviderEntry {
            claude: None,
            codex: Some(options),
        });
        self.0
            .registrations
            .borrow_mut()
            .push((provider.clone(), registration.clone()));
        self.0
            .providers
            .borrow_mut()
            .push((provider.clone(), Rc::clone(&entry)));
        self.send(registration);
        CodexProvider {
            client: self.clone(),
            provider,
            entry,
        }
    }

    /// `dropWarmCodexThread`: the host's warm Codex app-server goes, where the host runs.
    pub fn drop_warm_codex_thread(&self) {
        if self.running() {
            self.send(line(json!({ "t": "codexDropWarm" })));
        }
    }

    /// `lease(dispatch)`: the bearer filed under a fresh id until the host says `release`.
    fn lease(
        &self,
        dispatch: Option<AdminMcpDispatch>,
    ) -> Option<(String, Value, Rc<AdminMcpDispatch>)> {
        let dispatch = Rc::new(dispatch?);
        let id = self.id("l");
        self.0
            .leases
            .borrow_mut()
            .push((id.clone(), Rc::clone(&dispatch)));
        Some((id, dispatch.environment_json(), dispatch))
    }
}

impl Inner {
    fn handle(&self) -> Option<ProviderHostClient> {
        self.me.upgrade().map(ProviderHostClient)
    }

    fn id(&self, prefix: &str) -> String {
        let next = self.next_id.get() + 1;
        self.next_id.set(next);
        format!("{prefix}{next}")
    }

    fn started(&self) -> mpsc::UnboundedSender<String> {
        if let Some(running) = self.running.borrow().as_ref() {
            return running.writer.clone();
        }
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let (writer, mut lines) = mpsc::unbounded_channel::<String>();
        let marker = ProcessTree::new_marker();
        let mut command = tokio::process::Command::new(&self.launch.program);
        command
            .args(&self.launch.args)
            .envs(self.launch.env.iter().map(|(key, value)| (key, value)))
            .env(eo_process::TREE_MARKER_VARIABLE, &marker)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit());
        eo_process::sys::hide_window(&mut command);
        let spawned = command.spawn();
        let me = self.me.clone();
        let (tree, root) = match spawned {
            Ok(mut child) => {
                let stdin = child.stdin.take();
                let stdout = child.stdout.take();
                let process = ChildProcess::new(child);
                let tree = ProcessTree::new(
                    Arc::clone(&process) as Arc<dyn EndableProcess>,
                    &marker,
                    ProcessTreeOptions {
                        contain: eo_process::tree::ContainWith::Off,
                        ..ProcessTreeOptions::default()
                    },
                );
                if let Some(mut stdin) = stdin {
                    tokio::task::spawn_local(async move {
                        while let Some(text) = lines.recv().await {
                            // A host that has gone takes nothing more; its end is heard below.
                            if stdin.write_all(text.as_bytes()).await.is_err() {
                                break;
                            }
                        }
                    });
                }
                if let Some(stdout) = stdout {
                    tokio::task::spawn_local(read(me, generation, stdout, Arc::clone(&process)));
                }
                (Some(tree), Some(process))
            }
            Err(error) => {
                let reason = format!("The provider host could not start: {error}");
                tokio::task::spawn_local(async move {
                    if let Some(inner) = me.upgrade() {
                        inner.lost(generation, &reason);
                    }
                });
                (None, None)
            }
        };
        *self.running.borrow_mut() = Some(Running {
            generation,
            writer: writer.clone(),
            tree,
            process: root,
        });
        let registrations: Vec<Line> = self
            .providers
            .borrow()
            .iter()
            .map(|(provider, _)| {
                find(&self.registrations.borrow(), provider)
                    .cloned()
                    .unwrap_or_else(|| line(json!({ "t": "provider" })))
            })
            .collect();
        for registration in registrations {
            let _ = writer.send(format!("{}\n", Value::Object(registration)));
        }
        writer
    }

    fn send(&self, line: Line) {
        let writer = self.started();
        let line = format!("{}\n", Value::Object(line));
        // Every line the host is sent, appended to the file `EO_PROVIDER_LINES` names: how a
        // run's turn lines are held to another configuration's (rust/W8.md R2).
        if let Some(file) = std::env::var_os("EO_PROVIDER_LINES").filter(|file| !file.is_empty()) {
            use std::io::Write as _;
            if let Ok(mut log) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)
            {
                let _ = log.write_all(line.as_bytes());
            }
        }
        let _ = writer.send(line);
    }

    fn request(
        &self,
        mut line: Line,
    ) -> impl std::future::Future<Output = Result<Value, String>> + use<> {
        let id = self.next_id.get() + 1;
        self.next_id.set(id);
        let (sender, receiver) = oneshot::channel();
        self.replies.borrow_mut().push((id, sender));
        line.insert("id".into(), json!(id));
        self.send(line);
        async move {
            receiver
                .await
                .unwrap_or_else(|_| Err("The provider host went away.".into()))
        }
    }

    /// Every open turn fails, every request is refused, every bearer let go: the host has gone.
    fn lost(&self, generation: u64, reason: &str) {
        let current = self
            .running
            .borrow()
            .as_ref()
            .is_some_and(|running| running.generation == generation);
        if !current {
            return;
        }
        if let Some(running) = self.running.borrow_mut().take()
            && let Some(tree) = running.tree
        {
            tree.dispose();
        }
        let turns = std::mem::take(&mut *self.turns.borrow_mut());
        for (_, turn) in turns {
            turn.end(Some(
                json!({ "kind": "turn_not_ended", "pids": [], "detail": reason }),
            ));
        }
        let replies = std::mem::take(&mut *self.replies.borrow_mut());
        for (_, reply) in replies {
            let _ = reply.send(Err(reason.to_owned()));
        }
        let leases = std::mem::take(&mut *self.leases.borrow_mut());
        for (_, lease) in leases {
            lease.release();
        }
    }

    fn turn(&self, id: &str) -> Option<Rc<TurnState>> {
        find(&self.turns.borrow(), id).cloned()
    }

    fn provider(&self, id: &str) -> Option<Rc<ProviderEntry>> {
        find(&self.providers.borrow(), id).cloned()
    }

    fn codex_options(&self, args: &Value) -> Option<Rc<ProviderEntry>> {
        self.provider(args["provider"].as_str().unwrap_or_default())
            .filter(|entry| entry.codex.is_some())
    }

    /// `answer(id, work)`: answered once the work is done, as a microtask later answered it.
    fn answer(&self, id: Value, work: LocalFuture<Result<Value, String>>) {
        let me = self.me.clone();
        tokio::task::spawn_local(async move {
            let done = work.await;
            let Some(inner) = me.upgrade() else {
                return;
            };
            inner.send(match done {
                Ok(value) => line(json!({ "t": "answer", "id": id, "value": value })),
                Err(error) => line(json!({ "t": "answer", "id": id, "error": error })),
            });
        });
    }

    fn receive(&self, said: Line) {
        let t = said.get("t").and_then(Value::as_str).unwrap_or_default();
        let text = |key: &str| said.get(key).and_then(Value::as_str).unwrap_or_default();
        match t {
            "ready" => {}
            "event" => {
                if let Some(turn) = self.turn(text("turn")) {
                    turn.event(said.get("event").cloned().unwrap_or(Value::Null));
                }
            }
            "over" => {
                if let Some(turn) = self.turn(text("turn")) {
                    turn.over();
                }
            }
            "end" => {
                let id = text("turn").to_owned();
                let turn = take(&self.turns, &id);
                self.send(line(json!({ "t": "done", "turn": id })));
                if let Some(turn) = turn {
                    turn.end(said.get("error").filter(|error| !error.is_null()).cloned());
                }
            }
            "reply" => {
                let id = said.get("id").and_then(Value::as_u64).unwrap_or_default();
                let reply = {
                    let mut replies = self.replies.borrow_mut();
                    replies
                        .iter()
                        .position(|(waiting, _)| *waiting == id)
                        .map(|at| replies.remove(at).1)
                };
                if let Some(reply) = reply {
                    let answer = match said.get("error") {
                        Some(error) => Err(match error {
                            Value::String(text) => text.clone(),
                            other => other.to_string(),
                        }),
                        None => Ok(said.get("value").cloned().unwrap_or(Value::Null)),
                    };
                    let _ = reply.send(answer);
                }
            }
            "release" => {
                if let Some(lease) = take(&self.leases, text("lease")) {
                    lease.release();
                }
            }
            "codexUnmapped" => {
                if let Some(report) = self
                    .provider(text("provider"))
                    .and_then(|entry| entry.codex.as_ref()?.on_unmapped_event.clone())
                {
                    report(said.get("event").unwrap_or(&Value::Null));
                }
            }
            "suggestionOutcome" | "suggestionSpend" => {
                let Some(turn) = self.turn(text("turn")) else {
                    return;
                };
                let Some(reports) = &turn.reports else {
                    return;
                };
                let (report, key, what) = if t == "suggestionOutcome" {
                    (
                        &reports.on_suggestion_outcome,
                        "outcome",
                        "what became of a suggested reply",
                    )
                } else {
                    (
                        &reports.on_suggestion_spend,
                        "spend",
                        "what a suggested reply spent",
                    )
                };
                if let Some(report) = report
                    && let Err(error) = report(said.get(key).unwrap_or(&Value::Null))
                {
                    eprintln!("[codex] {what} could not be reported: {error}");
                }
            }
            "codexSideCallCatalog" => {
                if let Some(look) = self
                    .provider(text("provider"))
                    .and_then(|entry| entry.codex.as_ref()?.on_side_call_catalog.clone())
                {
                    look(text("path"));
                }
            }
            // The parity test's stand-ins for the app-server: told to the proof that runs one.
            "appServerLaunch" | "appServerSent" => {
                if let Some(seen) = find(&self.stand_ins.borrow(), text("client")).cloned() {
                    seen(&Value::Object(said.clone()));
                }
            }
            "unmapped" => {
                if let Some(report) = self
                    .provider(text("provider"))
                    .and_then(|entry| entry.claude.as_ref()?.on_unmapped_message.clone())
                {
                    report(said.get("message").unwrap_or(&Value::Null));
                }
            }
            "ask" => self.asked(&said),
            // The parity test's remote query (`runQuery`).
            "query" => self.open_query(&said),
            "queryInput" | "queryInputEnd" | "queryAbort" => {
                if let Some(query) = find(&self.queries.borrow(), text("query")) {
                    let _ = query.input.send(match t {
                        "queryInput" => {
                            QueryInput::Message(said.get("message").cloned().unwrap_or(Value::Null))
                        }
                        "queryInputEnd" => QueryInput::End {
                            after_result: said.get("afterResult").and_then(Value::as_bool),
                        },
                        _ => QueryInput::Abort,
                    });
                }
            }
            other => {
                eprintln!("[eo] the provider host said something this side does not know: {other}");
            }
        }
    }

    fn asked(&self, said: &Line) {
        let id = said.get("id").cloned().unwrap_or(Value::Null);
        let args = said
            .get("args")
            .filter(|args| !args.is_null())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let text = |key: &str| args[key].as_str().unwrap_or_default().to_owned();
        let ready = |value: Result<Value, String>| -> LocalFuture<Result<Value, String>> {
            Box::pin(std::future::ready(value))
        };
        let question = said.get("q").and_then(Value::as_str).unwrap_or_default();
        match question {
            "uuid" => self.answer(id, ready(Ok(json!(self.seams.ids.new_id())))),
            "searchNudge" => {
                let answer = self.nudge(&args);
                self.answer(id, answer);
            }
            "fencedCall" => {
                let tool = text("tool");
                let cwd = args["cwd"].as_str().map(str::to_owned);
                let asked = self.seams.fence.fenced_call(
                    &tool,
                    &args["input"],
                    &args["fence"],
                    cwd.as_deref(),
                );
                self.answer(
                    id,
                    Box::pin(async move {
                        Ok(match asked.await {
                            Ok(refusal) => refusal.unwrap_or(Value::Null),
                            Err(error) => json!({
                                "rule": "push_unverified",
                                "call": tool,
                                "reason": format!("EO refused this call: its fence could not check it ({error})."),
                            }),
                        })
                    }),
                );
            }
            "codexReads" => {
                let answer = self.codex_reads(&args);
                self.answer(id, ready(answer));
            }
            "codexHome" => {
                let answer = match self
                    .codex_options(&args)
                    .and_then(|entry| entry.codex.as_ref()?.codex_home.clone())
                {
                    Some(home) => home(None).map(|home| home.map_or(Value::Null, Value::String)),
                    None => Ok(Value::Null),
                };
                self.answer(id, ready(answer));
            }
            "codexHookTrust" => {
                let answer = self
                    .codex_options(&args)
                    .and_then(|entry| entry.codex.as_ref()?.search_hook_trust.clone())
                    .map_or(Value::Null, |trust| {
                        trust(&text("command"), &text("matcher"))
                    });
                self.answer(id, ready(Ok(answer)));
            }
            "codexModelCaches" => {
                let answer = self
                    .codex_options(&args)
                    .and_then(|entry| entry.codex.as_ref()?.side_call_model_caches.clone())
                    .map_or_else(|| json!([]), |caches| caches(&text("home")));
                self.answer(id, ready(Ok(answer)));
            }
            "codexListModels" => {
                let signal = self
                    .turn(&text("turn"))
                    .and_then(|turn| turn.reports.as_ref()?.signal.clone());
                match self
                    .codex_options(&args)
                    .and_then(|entry| entry.codex.as_ref()?.list_side_call_models.clone())
                {
                    Some(list) => self.answer(id, list(&text("home"), signal.as_ref())),
                    None => self.answer(id, ready(Ok(Value::Null))),
                }
            }
            "codexHomeKept" => {
                let keep = find(&self.sweeps.borrow(), &text("sweep")).cloned();
                let item = args["itemId"].as_str().map(str::to_owned);
                let kept = keep.is_none_or(|keep| keep(&text("agentId"), item.as_deref()));
                self.answer(id, ready(Ok(json!(kept))));
            }
            "dateParse" => {
                let parsed = (self.seams.date_parse)(&text("text"));
                self.answer(
                    id,
                    ready(Ok(parsed.map_or(Value::Null, eo_js::number_value))),
                );
            }
            "now" => {
                let now = self.seams.clock.now_ms();
                self.answer(id, ready(Ok(json!(now))));
            }
            "queryInterrupt" => {
                if let Some(query) = find(&self.queries.borrow(), &text("query")) {
                    query.interrupts.set(query.interrupts.get() + 1);
                    query.interrupted.notify_one();
                }
                self.answer(id, ready(Ok(Value::Null)));
            }
            other => self.send(line(
                json!({ "t": "answer", "id": id, "error": format!("No question {other}.") }),
            )),
        }
    }

    /// The parity test's seam (`runQuery`): the options the Rust adapter built, handed to the
    /// proof's stand-in for the SDK as `rustProvider.ts`'s `openQuery` hands them.
    fn open_query(&self, said: &Line) {
        let text = |key: &str| said.get(key).and_then(Value::as_str).unwrap_or_default();
        let id = text("query").to_owned();
        let run = self
            .provider(text("provider"))
            .and_then(|entry| entry.claude.as_ref()?.run_query.clone());
        let (Some(run), Some(client)) = (run, self.handle()) else {
            self.send(line(json!({
                "t": "queryEnd",
                "query": id,
                "error": "No runQuery to open this query on.",
            })));
            return;
        };
        let (sender, receiver) = mpsc::unbounded_channel();
        let state = Rc::new(QueryState {
            input: sender,
            interrupts: Cell::new(0),
            interrupted: Notify::new(),
        });
        self.queries
            .borrow_mut()
            .push((id.clone(), Rc::clone(&state)));
        run(RemoteQuery {
            id,
            provider: text("provider").to_owned(),
            turn: text("turn").to_owned(),
            options: said.get("options").cloned().unwrap_or_else(|| json!({})),
            hooks: said.get("hooks").cloned().unwrap_or(Value::Null),
            client,
            input: receiver,
            state,
        });
    }

    /// The `searchNudge` ask: the provider's nudge with the turn's repository server, in the
    /// spelling the host names (EO-198).
    fn nudge(&self, args: &Value) -> LocalFuture<Result<Value, String>> {
        let none = || -> LocalFuture<Result<Value, String>> {
            Box::pin(std::future::ready(Ok(Value::Null)))
        };
        let Some(turn) = self.turn(args["turn"].as_str().unwrap_or_default()) else {
            return none();
        };
        let Some(server) = turn.repository.clone() else {
            return none();
        };
        let nudge = match (&turn.provider.codex, &turn.provider.claude) {
            (Some(codex), _) => codex.search_nudge.clone(),
            (None, Some(claude)) => claude.search_nudge.clone(),
            (None, None) => None,
        };
        let Some(nudge) = nudge else {
            return none();
        };
        if server["answers"].is_null() || server["answers"] == false || server["knows"] != true {
            return none();
        }
        let spelling = if args["spelling"] == "codex" {
            "codex"
        } else {
            "claude"
        };
        nudge.nudge(
            &server,
            args["tool"].as_str().unwrap_or_default(),
            &args["input"],
            args["root"].as_str().unwrap_or_default(),
            spelling,
        )
    }

    /// `codexReads(args)`: the bearer, the declared values and the home, in `buildCodexOptions`'
    /// order; a bearer minted for a client that then fails is let go.
    fn codex_reads(&self, args: &Value) -> Result<Value, String> {
        let entry = self.codex_options(args);
        let options = entry
            .as_ref()
            .and_then(|entry| entry.codex.clone())
            .unwrap_or_default();
        let directory = args["directory"].as_str();
        let admin = options.admin.as_ref().and_then(|admin| admin(directory));
        let variables = args["variables"].as_object().cloned().unwrap_or_default();
        type Read = (Map<String, Value>, Vec<String>, Value);
        let read = (|| -> Result<Read, String> {
            let (values, withheld) = codex_declared_values(&options, &variables)?;
            let home = if args["home"] == true {
                match &options.codex_home {
                    Some(home) => home(args["itemId"].as_str())?.map_or(Value::Null, Value::String),
                    None => Value::Null,
                }
            } else {
                Value::Null
            };
            Ok((values, withheld, home))
        })();
        let (values, withheld, home) = match read {
            Ok(read) => read,
            Err(error) => {
                if let Some(admin) = &admin {
                    admin.release();
                }
                return Err(error);
            }
        };
        let client = self.handle().ok_or("The provider client has gone.")?;
        let leased = client.lease(admin).map(|(id, environment, dispatch)| {
            json!({
                "id": id,
                "environment": environment,
                "url": dispatch.server.url,
                "envName": dispatch.server.env_name,
            })
        });
        Ok(json!({
            "admin": leased.unwrap_or(Value::Null),
            "values": values,
            "withheld": withheld,
            "home": home,
        }))
    }
}

/// The host's stdout, read line by line until it ends; then the host is lost.
async fn read(
    me: Weak<Inner>,
    generation: u64,
    stdout: tokio::process::ChildStdout,
    process: Arc<ChildProcess>,
) {
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(text)) = lines.next_line().await {
        if text.trim().is_empty() {
            continue;
        }
        let Some(inner) = me.upgrade() else {
            return;
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(said)) => inner.receive(said),
            _ => {
                let shown: String = text.chars().take(200).collect();
                eprintln!("[eo] the provider host wrote a line that is not JSON: {shown}");
            }
        }
    }
    let mut exited = process.exit_watch();
    let _ = exited.wait_for(|gone| *gone).await;
    let status = process.status();
    let how = match status {
        Some(eo_process::ExitStatus {
            signal: Some(signal),
            ..
        }) => signal,
        Some(eo_process::ExitStatus { code, .. }) => {
            format!(
                "code {}",
                code.map_or_else(|| "null".into(), |code| code.to_string())
            )
        }
        None => "code null".into(),
    };
    if let Some(inner) = me.upgrade() {
        inner.lost(generation, &format!("The provider host exited ({how})."));
    }
}

// ── Turns ───────────────────────────────────────────────────────────

type Build = Box<dyn FnOnce(&ProviderHostClient, &str) -> Line>;

struct TurnState {
    id: String,
    client: ProviderHostClient,
    provider: Rc<ProviderEntry>,
    repository: Option<Value>,
    reports: Option<Reports>,
    pulled: bool,
    build: RefCell<Option<Build>>,
    signal: Option<AbortSignal>,
    queue: RefCell<VecDeque<Value>>,
    ended: RefCell<Option<Option<Value>>>,
    over: Cell<bool>,
    opened: Cell<bool>,
    reading: Cell<bool>,
    finished: Cell<bool>,
    pulling: Cell<bool>,
    received: Cell<u64>,
    returned: Cell<bool>,
    wake: Notify,
    /// A turn this process runs itself rather than the host (the demo provider's, F2): what
    /// runs it, taken when it is opened. Nothing about it is said to the host.
    local: Option<RefCell<Option<LocalRun>>>,
}

impl TurnState {
    fn event(&self, event: Value) {
        self.pulling.set(false);
        self.queue.borrow_mut().push_back(event);
        self.wake.notify_one();
    }

    fn over(&self) {
        self.over.set(true);
        self.wake.notify_one();
    }

    fn end(&self, error: Option<Value>) {
        *self.ended.borrow_mut() = Some(error);
        self.wake.notify_one();
    }

    fn has_ended(&self) -> bool {
        self.ended.borrow().is_some()
    }

    fn say(&self, t: &str) {
        if self.local.is_some() {
            return;
        }
        self.client.send(line(json!({ "t": t, "turn": self.id })));
    }
}

/// What runs a turn in this process (the demo provider's, F2), told where its events go.
pub type LocalRun = Box<dyn FnOnce(LocalSink) -> LocalFuture<()>>;

/// Where a turn run in this process says what it says: its events in order, then how it ended
/// (`None` for a turn that ran out, or the error it threw, in the host's `end` shape). Nothing is
/// said once the reader has let the turn go.
#[derive(Clone)]
pub struct LocalSink(Weak<TurnState>);

impl LocalSink {
    /// Whether the turn is over: ended, or let go of.
    pub fn ended(&self) -> bool {
        self.0.upgrade().is_none_or(|state| state.has_ended())
    }

    pub fn event(&self, event: Value) {
        if let Some(state) = self.0.upgrade()
            && !state.has_ended()
        {
            state.event(event);
        }
    }

    pub fn end(&self, error: Option<Value>) {
        if let Some(state) = self.0.upgrade()
            && !state.has_ended()
        {
            state.end(error);
        }
    }
}

/// One turn the host runs, read as the TypeScript's `HostTurn` was: built on the first read, a
/// steer or an interrupt (a Codex turn: when it is made); its own query opened at the first read
/// (`read`); its processes ended once the reader asks past the last event (`finish`) or lets go
/// (`return`); a Codex turn pulled event by event. A handle: clones read the same turn.
#[derive(Clone)]
pub struct HostTurn(Rc<TurnState>);

impl HostTurn {
    fn new(
        client: &ProviderHostClient,
        provider: Rc<ProviderEntry>,
        build: Build,
        signal: Option<AbortSignal>,
        repository: Option<Value>,
        reports: Option<Reports>,
    ) -> Self {
        let id = client.id("t");
        let pulled = reports.is_some();
        Self(Rc::new(TurnState {
            id,
            client: client.clone(),
            provider,
            repository,
            reports,
            pulled,
            build: RefCell::new(Some(build)),
            signal,
            queue: RefCell::new(VecDeque::new()),
            ended: RefCell::new(None),
            over: Cell::new(false),
            opened: Cell::new(false),
            reading: Cell::new(false),
            finished: Cell::new(false),
            pulling: Cell::new(false),
            received: Cell::new(0),
            returned: Cell::new(false),
            wake: Notify::new(),
            local: None,
        }))
    }

    /// A turn this process runs itself (the demo provider's, F2): `run` is started when the turn
    /// is first read, and nothing about it reaches the host. Interrupting it or letting it go
    /// ends it; it never takes a steer.
    pub fn local(client: &ProviderHostClient, signal: Option<AbortSignal>, run: LocalRun) -> Self {
        let id = client.id("t");
        Self(Rc::new(TurnState {
            id,
            client: client.clone(),
            provider: Rc::new(ProviderEntry::default()),
            repository: None,
            reports: None,
            pulled: false,
            build: RefCell::new(None),
            signal,
            queue: RefCell::new(VecDeque::new()),
            ended: RefCell::new(None),
            over: Cell::new(false),
            opened: Cell::new(false),
            reading: Cell::new(false),
            finished: Cell::new(false),
            pulling: Cell::new(false),
            received: Cell::new(0),
            returned: Cell::new(false),
            wake: Notify::new(),
            local: Some(RefCell::new(Some(run))),
        }))
    }

    /// Whether this process, not the host, runs the turn.
    pub fn is_local(&self) -> bool {
        self.0.local.is_some()
    }

    /// The turn's id on the link.
    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// Sends the turn to the host, once.
    pub fn open(&self) {
        let state = &self.0;
        if state.opened.replace(true) {
            return;
        }
        if let Some(local) = &state.local {
            if let Some(run) = local.borrow_mut().take() {
                tokio::task::spawn_local(run(LocalSink(Rc::downgrade(state))));
            }
            return;
        }
        state
            .client
            .0
            .turns
            .borrow_mut()
            .push((state.id.clone(), Rc::clone(state)));
        let Some(build) = state.build.borrow_mut().take() else {
            return;
        };
        let mut said = build(&state.client, &state.id);
        if state.signal.as_ref().is_some_and(AbortSignal::aborted) {
            said.insert("aborted".into(), json!(true));
        }
        state.client.send(said);
        if let Some(signal) = &state.signal {
            let client = Rc::downgrade(&state.client.0);
            let id = state.id.clone();
            signal.on_abort(move || {
                if let Some(inner) = client.upgrade() {
                    inner.send(line(json!({ "t": "abort", "turn": id })));
                }
            });
        }
    }

    /// The next event; `None` once the turn is over; `Err` with what the host ended it with.
    pub async fn next_event(&self) -> Option<Result<Value, TurnError>> {
        self.open();
        let state = &self.0;
        if !state.pulled && !state.reading.replace(true) {
            state.say("read");
        }
        loop {
            let event = state.queue.borrow_mut().pop_front();
            if let Some(event) = event {
                state.received.set(state.received.get() + 1);
                return Some(Ok(event));
            }
            let ended = state.ended.borrow().clone();
            if let Some(error) = ended {
                return error.map(|error| Err(TurnError::of(&error)));
            }
            if state.over.get() && !state.finished.replace(true) {
                state.say("finish");
            }
            if state.pulled && !state.pulling.replace(true) {
                state.say("pull");
            }
            state.wake.notified().await;
        }
    }

    /// `return()`: lets go of the turn; `Err` where its processes would not go.
    pub async fn return_turn(&self) -> Result<(), TurnError> {
        let state = &self.0;
        if !state.opened.get() {
            return Ok(());
        }
        if !state.returned.replace(true) && !state.has_ended() {
            state.say("return");
        }
        if state.local.is_some() && !state.has_ended() {
            state.end(None);
        }
        while !state.has_ended() {
            state.wake.notified().await;
        }
        let ended = state.ended.borrow().clone().flatten();
        match ended {
            Some(error) if error["kind"] == "turn_not_ended" => Err(TurnError::of(&error)),
            _ => Ok(()),
        }
    }

    /// `interrupt()`.
    pub async fn interrupt(&self) {
        self.open();
        let state = &self.0;
        if state.has_ended() {
            return;
        }
        if state.local.is_some() {
            state.end(None);
            return;
        }
        let asked = state.client.0.request(line(json!({
            "t": "interrupt",
            "turn": state.id,
            "received": state.received.get(),
        })));
        let _ = asked.await;
    }

    /// `steer(message, attachments)`: whether the turn took it.
    pub async fn steer(&self, message: &str, attachments: Option<Value>) -> bool {
        self.open();
        let state = &self.0;
        if state.has_ended() || state.local.is_some() {
            return false;
        }
        let mut said = line(json!({ "t": "steer", "turn": state.id, "message": message }));
        if let Some(attachments) = attachments {
            said.insert("attachments".into(), attachments);
        }
        said.insert("uuid".into(), json!(state.client.0.seams.ids.new_id()));
        said.insert("received".into(), json!(state.received.get()));
        let asked = state.client.0.request(said);
        asked.await.is_ok_and(|took| took == true)
    }

    /// A side call's `windDown`: interrupted, not killed.
    fn wind_down_on(&self, wind_down: Option<&AbortSignal>) {
        let Some(wind_down) = wind_down else {
            return;
        };
        let client = Rc::downgrade(&self.0.client.0);
        let id = self.0.id.clone();
        let send = move || {
            if let Some(inner) = client.upgrade() {
                inner.send(line(json!({ "t": "windDown", "turn": id })));
            }
        };
        if wind_down.aborted() {
            send();
        } else {
            wind_down.on_abort(send);
        }
    }
}

impl crate::core::supervisor::suggested_replies::TurnStream for HostTurn {
    fn next(
        &mut self,
    ) -> crate::core::supervisor::suggested_replies::LocalFuture<Option<Result<Value, String>>>
    {
        let turn = self.clone();
        Box::pin(async move {
            turn.next_event()
                .await
                .map(|read| read.map_err(|error| error.message()))
        })
    }

    fn finish(&mut self) -> crate::core::supervisor::suggested_replies::LocalFuture<()> {
        let turn = self.clone();
        Box::pin(async move {
            let _ = turn.return_turn().await;
        })
    }
}

/// `openedFork(threadId, stream)`: the fork read up to the thread it opened.
pub enum ForkResult {
    Opened {
        thread_id: String,
        read: Vec<Value>,
        turn: HostTurn,
    },
    Failed {
        reason: &'static str,
        thread_id: String,
        message: String,
    },
}

/// `openedFork(threadId, stream)`.
pub async fn opened_fork(thread_id: &str, turn: HostTurn) -> ForkResult {
    let mut read: Vec<Value> = Vec::new();
    loop {
        match turn.next_event().await {
            None => {
                let said = read
                    .iter()
                    .rev()
                    .find(|event| event["type"] == "error")
                    .and_then(|event| event["message"].as_str().map(str::to_owned));
                return ForkResult::Failed {
                    reason: "failed",
                    thread_id: thread_id.to_owned(),
                    message: said.unwrap_or_else(|| {
                        format!(
                            "The fork of thread \"{thread_id}\" ended before the backend opened it."
                        )
                    }),
                };
            }
            Some(Err(error @ TurnError::ThreadNotFound { .. })) => {
                return ForkResult::Failed {
                    reason: "thread_not_found",
                    thread_id: thread_id.to_owned(),
                    message: error.message(),
                };
            }
            Some(Err(error)) => {
                return ForkResult::Failed {
                    reason: "failed",
                    thread_id: thread_id.to_owned(),
                    message: format!(
                        "Thread \"{thread_id}\" could not be forked: {}",
                        error.message()
                    ),
                };
            }
            Some(Ok(event)) => {
                let opened = (event["type"] == "thread_started")
                    .then(|| event["threadId"].as_str().unwrap_or_default().to_owned());
                read.push(event);
                if let Some(opened) = opened {
                    return ForkResult::Opened {
                        thread_id: opened,
                        read,
                        turn,
                    };
                }
            }
        }
    }
}

// ── The adapters ────────────────────────────────────────────────────

/// `rustClaudeProvider(host, options)`: the Claude adapter, run in the host.
pub struct ClaudeProvider {
    client: ProviderHostClient,
    provider: String,
    entry: Rc<ProviderEntry>,
}

impl ClaudeProvider {
    /// The provider's id on the link.
    pub fn id(&self) -> &str {
        &self.provider
    }

    fn options(&self) -> &ClaudeOptions {
        self.entry
            .claude
            .as_ref()
            .unwrap_or_else(|| unreachable!("a Claude provider has Claude's options"))
    }

    /// `reads(cwd, variables)`: what the TypeScript adapter read when it built a turn, in its
    /// order — the bearer, the attached values, the key.
    fn reads(
        client: &ProviderHostClient,
        options: &ClaudeOptions,
        cwd: Option<&str>,
        variables: &Map<String, Value>,
    ) -> Line {
        let admin = options.admin.as_ref().and_then(|admin| admin(cwd));
        let attached = options.attachment_env.as_ref().map(|env| {
            let kept =
                core_schemas_environmentvariables_rs::port::without_reserved_environment_variables(
                    Value::Object(variables.clone()),
                )
                .ok()
                .and_then(|kept| kept.as_object().cloned())
                .unwrap_or_default();
            env(&kept)
        });
        let api_key = options.api_key.as_ref().and_then(|key| key());
        let lease = client
            .lease(admin)
            .map(|(id, environment, _)| json!({ "id": id, "environment": environment }));
        line(json!({
            "lease": lease.unwrap_or(Value::Null),
            "attached": attached.unwrap_or(Value::Null),
            "apiKey": api_key.map_or(Value::Null, Value::String),
        }))
    }

    fn skills_section(&self, input: Value, report: Option<&SaidFn>) -> Result<(), String> {
        let Some(report) = report else {
            return Ok(());
        };
        let section = self.client.once("skills-section", &input)?;
        report(section.as_str().unwrap_or_default());
        Ok(())
    }

    fn turn(&self, t: &'static str, extra: Line, opts: &TurnOptions) -> HostTurn {
        let provider = self.provider.clone();
        let data = opts.data.clone();
        let cwd = opts.text("cwd").map(str::to_owned);
        let variables = opts.variables();
        let entry = Rc::clone(&self.entry);
        let build: Build = Box::new(move |client: &ProviderHostClient, turn: &str| {
            let mut said = line(json!({ "t": t, "provider": provider, "turn": turn }));
            said.extend(extra);
            said.insert("opts".into(), Value::Object(data));
            said.insert("node".into(), client.0.seams.node.node());
            let options = entry.claude.as_ref().cloned().unwrap_or_default();
            said.extend(Self::reads(client, &options, cwd.as_deref(), &variables));
            said.insert("uuid".into(), json!(client.0.seams.ids.new_id()));
            said
        });
        HostTurn::new(
            &self.client,
            Rc::clone(&self.entry),
            build,
            opts.signal.clone(),
            opts.repository(),
            None,
        )
    }

    /// `start(opts)`.
    pub fn start(&self, opts: &TurnOptions) -> Result<HostTurn, String> {
        self.skills_section(
            json!({ "kind": "start", "toolDirectory": opts.data.get("toolDirectory").cloned().unwrap_or(Value::Null) }),
            opts.on_skills_section.as_ref(),
        )?;
        Ok(self.turn("start", Line::new(), opts))
    }

    fn resumed(
        &self,
        thread_id: &str,
        message: &str,
        opts: &TurnOptions,
        fork: bool,
    ) -> Result<HostTurn, String> {
        let mut input = line(
            json!({ "kind": "resume", "toolDirectory": opts.data.get("toolDirectory").cloned().unwrap_or(Value::Null) }),
        );
        if let Some(before) = opts
            .data
            .get("skillsBefore")
            .filter(|before| !before.is_null())
        {
            input.insert("skillsBefore".into(), before.clone());
        }
        self.skills_section(Value::Object(input), opts.on_skills_section.as_ref())?;
        let extra = line(json!({ "threadId": thread_id, "message": message, "fork": fork }));
        // `resume`'s keys: t, provider, turn, threadId, message, fork, opts, …
        Ok(self.turn("resume", extra, opts))
    }

    /// `resume(threadId, message, opts)`.
    pub fn resume(
        &self,
        thread_id: &str,
        message: &str,
        opts: &TurnOptions,
    ) -> Result<HostTurn, String> {
        self.resumed(thread_id, message, opts, false)
    }

    /// `fork(threadId, message, opts)`.
    pub async fn fork(
        &self,
        thread_id: &str,
        message: &str,
        opts: &TurnOptions,
    ) -> Result<ForkResult, String> {
        let turn = self.resumed(thread_id, message, opts, true)?;
        Ok(opened_fork(thread_id, turn).await)
    }

    /// `prewarm(turn)`.
    pub fn prewarm(&self, warm: &TurnOptions) {
        let cwd = warm.text("cwd").map(str::to_owned);
        let mut said = line(json!({ "t": "prewarm", "provider": self.provider }));
        said.insert("opts".into(), Value::Object(warm.data.clone()));
        said.insert("node".into(), self.client.0.seams.node.node());
        said.extend(Self::reads(
            &self.client,
            self.options(),
            cwd.as_deref(),
            &warm.variables(),
        ));
        self.client.send(said);
    }

    /// `dropWarm()`.
    pub fn drop_warm(&self) {
        self.client
            .send(line(json!({ "t": "dropWarm", "provider": self.provider })));
    }

    /// `sideCall(opts)`: opened at once, its wind-down listened for after.
    pub fn side_call(&self, opts: &TurnOptions) -> HostTurn {
        let provider = self.provider.clone();
        let data = opts.data.clone();
        let api_key = self.options().api_key.clone();
        let build: Build = Box::new(move |client: &ProviderHostClient, turn: &str| {
            let mut said = line(json!({ "t": "sideCall", "provider": provider, "turn": turn }));
            said.insert("opts".into(), Value::Object(data));
            said.insert("node".into(), client.0.seams.node.node());
            said.insert(
                "apiKey".into(),
                api_key
                    .and_then(|key| key())
                    .map_or(Value::Null, Value::String),
            );
            said
        });
        let turn = HostTurn::new(
            &self.client,
            Rc::clone(&self.entry),
            build,
            opts.signal.clone(),
            None,
            None,
        );
        turn.open();
        turn.wind_down_on(opts.wind_down.as_ref());
        turn
    }

    /// `describeSession(turn)`: Claude's `AgentSessionDescription`.
    pub fn describe_session(&self, session: &Value) -> Result<Value, String> {
        let options = self.options();
        let mut data = Map::new();
        if let Some(config) = &options.config {
            data.insert("config".into(), config.clone());
        }
        let enable = options
            .enable_comment_tool
            .or_else(|| {
                options
                    .eo_mcp
                    .as_ref()
                    .and_then(|eo| eo["enableCommentTool"].as_bool())
            })
            .unwrap_or(false);
        data.insert("enableCommentTool".into(), json!(enable));
        if let Some(eo_mcp) = &options.eo_mcp {
            data.insert("eoMcp".into(), eo_mcp.clone());
        }
        if let Some(path) = options
            .executable_path
            .as_deref()
            .filter(|path| !path.is_empty())
        {
            data.insert("executablePath".into(), json!(path));
        }
        self.client.once(
            "describe",
            &json!({ "options": data, "turn": session, "node": self.client.0.seams.node.node() }),
        )
    }
}

/// `fake()`: the stand-in a test's turn runs on, filed under a fresh id for the host's reports of it.
fn stand_in_line(client: &ProviderHostClient, stand_in: Option<&StandInFn>) -> Option<Value> {
    let stand_in = stand_in.and_then(|read| read())?;
    let id = client.id("f");
    client
        .0
        .stand_ins
        .borrow_mut()
        .push((id.clone(), Rc::clone(&stand_in.seen)));
    let mut fake = line(json!({
        "standIn": id,
        "node": stand_in.node,
        "program": stand_in.program,
        "scenario": stand_in.scenario,
    }));
    if stand_in.unkillable {
        fake.insert("unkillable".into(), json!(true));
    }
    Some(Value::Object(fake))
}

/// `rustCodexProvider(host, options)`: the Codex adapter, run in the host.
pub struct CodexProvider {
    client: ProviderHostClient,
    provider: String,
    entry: Rc<ProviderEntry>,
}

impl CodexProvider {
    /// The provider's id on the link.
    pub fn id(&self) -> &str {
        &self.provider
    }

    fn options(&self) -> &CodexOptions {
        self.entry
            .codex
            .as_ref()
            .unwrap_or_else(|| unreachable!("a Codex provider has Codex's options"))
    }

    /// `skillsFor(kind, opts)`: the skills written into the turn's worktree now (`codex-skills`).
    fn skills_for(&self, kind: &str, opts: &TurnOptions) -> Result<Value, String> {
        let mut given = Map::new();
        for key in ["cwd", "skillScope", "skillsBefore", "refuseCallsExcept"] {
            if let Some(value) = opts.data.get(key).filter(|value| {
                !value.is_null() && value != &&Value::Bool(false) && value.as_str() != Some("")
            }) {
                given.insert(key.into(), value.clone());
            }
        }
        let skills = self.client.once(
            "codex-skills",
            &json!({
                "kind": kind,
                "attachedSkills": self.options().attached_skills.clone().unwrap_or_else(|| json!([])),
                "opts": given,
            }),
        )?;
        if let Some(warning) = skills["warning"]
            .as_str()
            .filter(|warning| !warning.is_empty())
        {
            eprintln!("{warning}");
        }
        if let Some(report) = &opts.on_skills_section {
            report(skills["section"].as_str().unwrap_or_default());
        }
        Ok(skills)
    }

    fn turn(&self, build: Build, opts: &TurnOptions) -> HostTurn {
        let reports = Reports {
            on_suggestion_outcome: opts.on_suggestion_outcome.clone(),
            on_suggestion_spend: opts.on_suggestion_spend.clone(),
            signal: opts.signal.clone(),
        };
        let turn = HostTurn::new(
            &self.client,
            Rc::clone(&self.entry),
            build,
            opts.signal.clone(),
            opts.repository(),
            Some(reports),
        );
        turn.open();
        turn
    }

    fn opened(
        &self,
        t: &'static str,
        extra: Line,
        opts: &TurnOptions,
        skills: Option<Value>,
    ) -> HostTurn {
        let provider = self.provider.clone();
        let data = opts.data.clone();
        let stand_in = self.options().stand_in.clone();
        let build: Build = Box::new(move |client: &ProviderHostClient, turn: &str| {
            let mut said = line(json!({ "t": t, "provider": provider, "turn": turn }));
            said.extend(extra);
            said.insert("opts".into(), Value::Object(data));
            if let Some(skills) = skills {
                said.insert("skills".into(), skills);
            }
            said.insert("node".into(), client.0.seams.node.node());
            if let Some(fake) = stand_in_line(client, stand_in.as_ref()) {
                said.insert("fake".into(), fake);
            }
            said
        });
        self.turn(build, opts)
    }

    /// `start(opts)`.
    pub fn start(&self, opts: &TurnOptions) -> Result<HostTurn, String> {
        let skills = self.skills_for("start", opts)?;
        Ok(self.opened("codexStart", Line::new(), opts, Some(skills)))
    }

    /// `resume(threadId, message, opts)`.
    pub fn resume(
        &self,
        thread_id: &str,
        message: &str,
        opts: &TurnOptions,
    ) -> Result<HostTurn, String> {
        let skills = self.skills_for("resume", opts)?;
        let extra = line(json!({ "threadId": thread_id, "message": message }));
        Ok(self.opened("codexResume", extra, opts, Some(skills)))
    }

    /// `fork(threadId, message, opts)`.
    pub async fn fork(
        &self,
        thread_id: &str,
        message: &str,
        opts: &TurnOptions,
    ) -> Result<ForkResult, String> {
        let skills = self.skills_for("fork", opts)?;
        let extra = line(json!({ "threadId": thread_id, "message": message }));
        let turn = self.opened("codexFork", extra, opts, Some(skills));
        Ok(opened_fork(thread_id, turn).await)
    }

    /// `prewarm(warm)`: not for a turn with a repository server, a fence or a sandbox.
    pub fn prewarm(&self, warm: &TurnOptions) {
        let given = |key: &str| {
            warm.data
                .get(key)
                .is_some_and(|value| !value.is_null() && value != &Value::Bool(false))
        };
        if given("repositoryMcp") || given("fence") || given("sandbox") {
            return;
        }
        let turn = self.client.id("w");
        let mut said =
            line(json!({ "t": "codexPrewarm", "provider": self.provider, "turn": turn }));
        said.insert("opts".into(), Value::Object(warm.data.clone()));
        said.insert("node".into(), self.client.0.seams.node.node());
        if let Some(fake) = stand_in_line(&self.client, self.options().stand_in.as_ref()) {
            said.insert("fake".into(), fake);
        }
        self.client.send(said);
    }

    /// `dropWarm()`.
    pub fn drop_warm(&self) {
        self.client.send(line(json!({ "t": "codexDropWarm" })));
    }

    /// `sideCall(opts)`.
    pub fn side_call(&self, opts: &TurnOptions) -> HostTurn {
        let turn = self.opened("codexSideCall", Line::new(), opts, None);
        turn.wind_down_on(opts.wind_down.as_ref());
        turn
    }

    /// `describeSession(session)`: Codex's `AgentSessionDescription`; a bearer asked for only to
    /// know there is one is let go at once.
    pub fn describe_session(&self, session: &Value) -> Result<Value, String> {
        let admin = self.options().admin.as_ref().and_then(|admin| admin(None));
        let has_admin = admin.is_some();
        if let Some(admin) = admin {
            admin.release();
        }
        let registered = find(&self.client.0.registrations.borrow(), &self.provider)
            .and_then(|registration| registration.get("options").cloned())
            .unwrap_or_else(|| json!({}));
        self.client.once(
            "codex-describe",
            &json!({ "options": registered, "turn": session, "hasAdmin": has_admin }),
        )
    }

    /// `codexForget`: the host forgets this provider.
    pub fn forget(&self) {
        self.client.send(line(
            json!({ "t": "codexForget", "provider": self.provider }),
        ));
    }
}
