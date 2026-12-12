//! The Claude adapter (`providers/claude.ts`), ported: one `AgentProvider` per agent, whose turns
//! run on the Rust SDK in this process.

pub mod compat;
pub mod hooks;
pub mod map;
pub mod models;
pub mod options;
pub mod processes;
pub mod query;
pub mod usage;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use eo_process::run_scope::{RunProcessScope, adopt_warm_scope};
use serde_json::{Map, Value, json};
use tokio_util_token::CancellationToken;

use self::hooks::{Interceptions, drain, hooks_for};
use self::map::{QueryState, answers_turn, map_message};
use self::options::{
    Adapter, Built, Turn, build_options, build_side_call_options, describe, warm_key,
};
use self::processes::{ClaudeProcesses, DEFAULT_GRACE_MS};
use self::query::{Control, Item, Opened, RemoteQueries, open_local};
use crate::attachments;
use crate::link::Link;
use crate::node::NodeContext;
use crate::text::with_attachment_note;

/// The SDK re-exports tokio-util's token; the turn uses the same type for Node's `return`.
mod tokio_util_token {
    pub use claude_agent_sdk_rs::CancellationToken;
}

const HEARTBEAT_EVERY: Duration = Duration::from_secs(5);
/// `PREWARM_IDLE_MS`.
const PREWARM_IDLE: Duration = Duration::from_millis(60_000);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a turn ended badly, in the words Node turns back into the TypeScript's errors.
#[derive(Debug, Clone)]
pub enum TurnError {
    Failed { message: String },
    ThreadNotFound { thread_id: String },
    TurnNotEnded { pids: Vec<i64> },
}

impl TurnError {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Failed { message } => json!({ "kind": "error", "message": message }),
            Self::ThreadNotFound { thread_id } => {
                json!({ "kind": "thread_not_found", "threadId": thread_id, "provider": map::PROVIDER })
            }
            Self::TurnNotEnded { pids } => {
                json!({ "kind": "turn_not_ended", "provider": map::PROVIDER, "pids": pids })
            }
        }
    }
}

/// `isMissingClaudeSession`.
fn is_missing_session(message: &str) -> bool {
    message
        .to_lowercase()
        .contains("no conversation found with session id")
}

/// A lease on EO's administrative server, minted by Node for one turn (EO-444).
#[derive(Debug, Clone)]
pub struct Lease {
    pub id: String,
    pub environment: Map<String, Value>,
}

impl Lease {
    pub fn read(value: Option<&Value>) -> Option<Self> {
        let value = value.filter(|v| !v.is_null())?;
        Some(Self {
            id: value.get("id")?.as_str()?.to_string(),
            environment: value
                .get("environment")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        })
    }
}

/// What Node read for a turn: the attached servers' values and the names that must arrive unset,
/// the key, and the lease.
pub struct Reads {
    pub lease: Option<Lease>,
    pub attached: Option<Value>,
    pub api_key: Option<String>,
}

impl Reads {
    pub fn read(line: &Value) -> Self {
        Self {
            lease: Lease::read(line.get("lease")),
            attached: line.get("attached").filter(|v| !v.is_null()).cloned(),
            api_key: line
                .get("apiKey")
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }

    /// `turnEnvironment`: the attached values, then the bearer over them.
    fn environment(&self) -> (Option<Map<String, Value>>, Vec<String>) {
        let attached_env = self
            .attached
            .as_ref()
            .and_then(|a| a.get("env"))
            .and_then(Value::as_object)
            .cloned();
        let withheld = self
            .attached
            .as_ref()
            .and_then(|a| a.get("withheld"))
            .and_then(Value::as_array)
            .map(|w| {
                w.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        match &self.lease {
            None => (attached_env, withheld),
            Some(lease) => {
                let mut env = attached_env.unwrap_or_default();
                env.extend(lease.environment.clone());
                (Some(env), withheld)
            }
        }
    }
}

/// A query started ahead of its turn (`WarmQuery`).
struct Warm {
    key: String,
    opened: Opened,
    interceptions: Interceptions,
    processes: Arc<ClaudeProcesses>,
    scope: Option<Value>,
    lease: Option<String>,
    timer: tokio::task::AbortHandle,
}

pub struct ClaudeProvider {
    id: String,
    link: Arc<Link>,
    remote: Option<Arc<RemoteQueries>>,
    config: Option<Value>,
    enable_comment_tool: bool,
    executable_path: Option<String>,
    eo_mcp: Option<Value>,
    grace: Duration,
    search_nudge: bool,
    unkillable: bool,
    warm: Mutex<Option<Warm>>,
    me: Mutex<std::sync::Weak<ClaudeProvider>>,
}

/// Node's controls over one running turn.
#[derive(Clone)]
pub struct TurnHandle {
    shared: Arc<Shared>,
    /// Whose bearers an unread turn lets go of; none for a side call, which holds none.
    provider: Option<Arc<ClaudeProvider>>,
}

struct Shared {
    turn: String,
    control: Mutex<Option<Arc<Control>>>,
    warm_control: Mutex<Option<Arc<Control>>>,
    on_warm: AtomicBool,
    steered_early: Mutex<Vec<Value>>,
    said: Mutex<Vec<String>>,
    turn_over: AtomicBool,
    stop: CancellationToken,
    /// Node's reader has read every event of a turn that is over (`finish`), or let go of it.
    finish: CancellationToken,
    aborted: AtomicBool,
    /// Whether Node's reader has asked for the turn's first event: until then its own query is
    /// not opened, as the TypeScript's query was opened by the stream's first read.
    read: AtomicBool,
    /// What is said into the turn before its own query is opened: the prompt, then steers.
    pending: Mutex<Vec<Value>>,
    /// The bearers the turn holds (its own, and an adopted warm query's), and whether they have
    /// been let go — once, however the turn ended.
    leases: Mutex<Vec<String>>,
    released: AtomicBool,
    /// The turn, ready to run once Node reads it.
    prepared: Mutex<Option<Prepared>>,
}

/// A turn built and not yet read.
struct Prepared {
    run: TurnRun,
    reading: Option<Opened>,
    queue: Interceptions,
    emit: Box<dyn Fn(Value) + Send + Sync>,
}

impl Shared {
    fn new(turn: &str) -> Arc<Self> {
        Arc::new(Self {
            turn: turn.to_string(),
            control: Mutex::new(None),
            warm_control: Mutex::new(None),
            on_warm: AtomicBool::new(false),
            steered_early: Mutex::new(Vec::new()),
            said: Mutex::new(Vec::new()),
            turn_over: AtomicBool::new(false),
            stop: CancellationToken::new(),
            finish: CancellationToken::new(),
            aborted: AtomicBool::new(false),
            read: AtomicBool::new(false),
            pending: Mutex::new(Vec::new()),
            leases: Mutex::new(Vec::new()),
            released: AtomicBool::new(false),
            prepared: Mutex::new(None),
        })
    }

    /// Every bearer the turn holds let go, once (`finish` in claude.ts).
    fn release(&self, provider: &ClaudeProvider) {
        if self.released.swap(true, Ordering::SeqCst) {
            return;
        }
        for lease in std::mem::take(&mut *lock(&self.leases)) {
            provider.release(Some(&lease));
        }
    }

    /// Runs the prepared turn, if it has not run yet.
    fn run(&self) {
        if let Some(Prepared {
            run,
            reading,
            queue,
            emit,
        }) = lock(&self.prepared).take()
        {
            tokio::spawn(run.run(reading, queue, emit));
        }
    }
}

impl TurnHandle {
    pub fn share(&self) -> Self {
        self.clone()
    }

    /// `steer`: into the turn that is running, or false once it is over.
    pub fn steer(&self, message: &str, attachments: Option<&Value>, uuid: &str) -> bool {
        let shared = &self.shared;
        if shared.turn_over.load(Ordering::SeqCst) {
            return false;
        }
        lock(&shared.said).push(uuid.to_string());
        let mut steered = user_message(&with_attachment_note(message, attachments));
        if let Value::Object(m) = &mut steered {
            m.insert("priority".into(), json!("next"));
            m.insert("shouldQuery".into(), json!(false));
            m.insert("uuid".into(), json!(uuid));
        }
        if shared.on_warm.load(Ordering::SeqCst) {
            lock(&shared.steered_early).push(steered.clone());
        }
        let control = lock(&shared.control);
        match control.as_ref() {
            Some(control) => control.push(steered),
            None => {
                lock(&shared.pending).push(steered);
                true
            }
        }
    }

    /// `interrupt`, best effort.
    pub async fn interrupt(&self) {
        let control = lock(&self.shared.control).clone();
        if let Some(control) = control {
            let _ = control.interrupt().await;
        }
    }

    /// The reader let go (`return()`): a turn never read lets its bearers go at once, as the
    /// TypeScript's `unread` did, and is run to its end.
    pub fn stop(&self) {
        self.shared.stop.cancel();
        self.shared.finish.cancel();
        self.shared.run();
    }

    /// Node's reader asked for the turn's first event.
    pub fn read(&self) {
        self.shared.read.store(true, Ordering::SeqCst);
        self.shared.run();
    }

    /// The reader asked past the last event of a turn that is over.
    pub fn finish(&self) {
        self.shared.finish.cancel();
    }

    /// The run's signal (`abortController`).
    pub fn abort(&self) {
        self.shared.aborted.store(true, Ordering::SeqCst);
        // Cancelled before anybody read it: its bearers go now (`unread` in claude.ts).
        if !self.shared.read.load(Ordering::SeqCst)
            && let Some(provider) = &self.provider
        {
            self.shared.release(provider);
        }
        for control in [
            lock(&self.shared.control).clone(),
            lock(&self.shared.warm_control).clone(),
        ]
        .into_iter()
        .flatten()
        {
            control.abort();
        }
    }
}

/// One user message, as the SDK writes a string prompt.
fn user_message(text: &str) -> Value {
    json!({ "type": "user", "session_id": "", "message": { "role": "user", "content": [{ "type": "text", "text": text }] }, "parent_tool_use_id": null })
}

fn sent(text: &str, uuid: &str) -> Value {
    let mut message = user_message(text);
    if let Value::Object(m) = &mut message {
        m.insert("uuid".into(), json!(uuid));
    }
    message
}

fn scope_of(value: Option<&Value>) -> Option<RunProcessScope> {
    let value = value.filter(|v| !v.is_null())?;
    Some(RunProcessScope {
        run_id: value.get("runId")?.as_str()?.to_string(),
        memory_max_mb: value
            .get("memoryMaxMb")?
            .as_u64()
            .or_else(|| value.get("memoryMaxMb")?.as_f64().map(|f| f as u64))?,
    })
}

/// What a turn is, as Node asked for it.
pub struct TurnRequest {
    pub turn: String,
    pub kind: TurnKind,
    pub opts: Map<String, Value>,
    pub node: NodeContext,
    pub reads: Reads,
    pub uuid: String,
}

pub enum TurnKind {
    Start,
    Resume {
        thread_id: String,
        message: String,
        fork: bool,
    },
}

impl ClaudeProvider {
    pub fn new(
        id: &str,
        link: Arc<Link>,
        remote: Option<Arc<RemoteQueries>>,
        options: &Value,
    ) -> Arc<Self> {
        let text = |k: &str| options.get(k).and_then(Value::as_str).map(str::to_string);
        let eo_mcp = options.get("eoMcp").filter(|v| v.is_object()).cloned();
        let enable_comment_tool = options
            .get("enableCommentTool")
            .and_then(Value::as_bool)
            .or_else(|| {
                eo_mcp
                    .as_ref()
                    .and_then(|e| e.get("enableCommentTool"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(false);
        let provider = Arc::new(Self {
            id: id.to_string(),
            link,
            remote,
            config: options.get("config").filter(|v| v.is_object()).cloned(),
            enable_comment_tool,
            executable_path: text("executablePath").filter(|p| !p.is_empty()),
            eo_mcp,
            grace: Duration::from_millis(
                options
                    .get("processGraceMs")
                    .and_then(Value::as_u64)
                    .unwrap_or(DEFAULT_GRACE_MS),
            ),
            search_nudge: options.get("searchNudge").and_then(Value::as_bool) == Some(true),
            unkillable: options.get("unkillable").and_then(Value::as_bool) == Some(true),
            warm: Mutex::new(None),
            me: Mutex::new(std::sync::Weak::new()),
        });
        *lock(&provider.me) = Arc::downgrade(&provider);
        provider
    }

    fn adapter<'a>(
        &'a self,
        reads: &'a Reads,
        env: (Option<Map<String, Value>>, Vec<String>),
    ) -> Adapter<'a> {
        Adapter {
            config: self.config.as_ref(),
            enable_comment_tool: self.enable_comment_tool,
            executable_path: self.executable_path.as_deref(),
            eo_mcp: self.eo_mcp.as_ref(),
            api_key: reads.api_key.as_deref(),
            attachment_env: env.0,
            withheld: env.1,
            search_nudge: self.search_nudge,
        }
    }

    fn release(&self, lease: Option<&str>) {
        if let Some(lease) = lease {
            self.link.send(json!({ "t": "release", "lease": lease }));
        }
    }

    fn unmapped(&self, message: &Value) {
        self.link
            .send(json!({ "t": "unmapped", "provider": self.id, "message": message }));
    }

    /// The options a turn is opened with: a start's, or a resume's.
    fn built(
        &self,
        kind: &TurnKind,
        opts: &Map<String, Value>,
        node: &NodeContext,
        reads: &Reads,
    ) -> Result<Built, String> {
        let cwd = opts
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .map_or_else(|| node.cwd.clone(), str::to_string);
        let resume = match kind {
            TurnKind::Start => None,
            TurnKind::Resume { thread_id, .. } => Some(thread_id.clone()),
        };
        let mut built = build_options(
            &Turn {
                cwd,
                opts,
                resume,
                describing: false,
            },
            &self.adapter(reads, reads.environment()),
            node,
        )?;
        match kind {
            TurnKind::Start => {
                built.options.insert(
                    "systemPrompt".into(),
                    opts.get("instructions").cloned().unwrap_or(Value::Null),
                );
            }
            TurnKind::Resume { fork: true, .. } => {
                built.options.insert("forkSession".into(), json!(true));
            }
            TurnKind::Resume { .. } => {}
        }
        Ok(built)
    }

    fn open(
        &self,
        turn: &str,
        built: &Built,
        queue: &Interceptions,
        processes: &Arc<ClaudeProcesses>,
    ) -> Opened {
        let hooks = hooks_for(&built.hooks, queue, &self.link, turn);
        match &self.remote {
            Some(remote) => remote.open(&self.link, &self.id, turn, &built.options, hooks),
            None => open_local(&built.options, hooks, Arc::clone(processes), true),
        }
    }

    fn take_warm(&self, key: &str) -> Option<Warm> {
        let mut warm = lock(&self.warm);
        if warm.as_ref().is_some_and(|w| w.key == key) {
            let taken = warm.take();
            if let Some(taken) = &taken {
                taken.timer.abort();
            }
            return taken;
        }
        drop(warm);
        self.drop_warm();
        None
    }

    /// `dropWarm`: the warm query shut down, nothing having been said into it.
    pub fn drop_warm(&self) {
        let Some(going) = lock(&self.warm).take() else {
            return;
        };
        going.timer.abort();
        going.opened.control.close();
        going.opened.control.abort();
        let processes = Arc::clone(&going.processes);
        let grace = self.grace;
        let link = Arc::clone(&self.link);
        tokio::spawn(async move {
            let survivors = processes.end(grace).await;
            if !survivors.is_empty() {
                link.warn(&format!(
                    "[eo] a Claude process started ahead of its turn did not exit: TurnNotEndedError: The \"claude\" turn EO stopped reading did not exit (pid {}), even after SIGKILL.",
                    survivors.iter().map(i64::to_string).collect::<Vec<_>>().join(", ")
                ));
            }
        });
        self.release(going.lease.as_deref());
    }

    /// `prewarm`.
    pub fn prewarm(self: &Arc<Self>, turn: &Map<String, Value>, node: &NodeContext, reads: Reads) {
        let present = |k: &str| turn.get(k).is_some_and(|v| !v.is_null());
        let lease = reads.lease.as_ref().map(|l| l.id.clone());
        if present("repositoryMcp") || present("fence") || present("sandbox") {
            self.release(lease.as_deref());
            return;
        }
        let kind = match turn.get("kind").and_then(Value::as_str) {
            Some("resume") => TurnKind::Resume {
                thread_id: turn
                    .get("threadId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                message: String::new(),
                fork: false,
            },
            _ => TurnKind::Start,
        };
        let built = match self.built(&kind, turn, node, &reads) {
            Ok(built) => built,
            Err(error) => {
                self.link.warn(&format!(
                    "[eo] could not start Claude ahead of a turn: Error: {error}"
                ));
                self.release(lease.as_deref());
                return;
            }
        };
        let per_turn: Vec<String> = reads
            .lease
            .as_ref()
            .map(|l| l.environment.keys().cloned().collect())
            .unwrap_or_default();
        let key = warm_key(
            &built.options,
            &built.hooks,
            turn.get("warmKey").and_then(Value::as_str),
            &per_turn,
            turn.get("processScope"),
        );
        {
            let mut warm = lock(&self.warm);
            if let Some(warm) = warm.as_mut().filter(|w| w.key == key) {
                warm.timer.abort();
                warm.timer = self.idle_timer();
                drop(lock(&self.me));
                self.release(lease.as_deref());
                return;
            }
        }
        self.drop_warm();
        let scope = scope_of(turn.get("processScope"));
        let processes = ClaudeProcesses::new(scope, self.unkillable);
        // No turn is waiting on a warm process: its going is nothing the host is busy with.
        processes.close();
        let queue: Interceptions = Arc::default();
        let opened = self.open(&format!("warm:{}", self.id), &built, &queue, &processes);
        *lock(&self.warm) = Some(Warm {
            key,
            opened,
            interceptions: queue,
            processes,
            scope: turn.get("processScope").filter(|s| !s.is_null()).cloned(),
            lease,
            timer: self.idle_timer(),
        });
    }

    fn idle_timer(&self) -> tokio::task::AbortHandle {
        let me = lock(&self.me).clone();
        tokio::spawn(async move {
            tokio::time::sleep(PREWARM_IDLE).await;
            if let Some(provider) = me.upgrade() {
                provider.drop_warm();
            }
        })
        .abort_handle()
    }

    /// `start`, `resume` and `fork`: the turn opened and run, its events and end sent to Node.
    pub fn turn(self: &Arc<Self>, request: TurnRequest) -> TurnHandle {
        let TurnRequest {
            turn,
            kind,
            opts,
            node,
            reads,
            uuid,
        } = request;
        let tool_directory = opts
            .get("toolDirectory")
            .and_then(Value::as_str)
            .filter(|d| !d.is_empty())
            .map(str::to_string);
        let shared = Shared::new(&turn);
        lock(&shared.said).push(uuid.clone());
        let handle = TurnHandle {
            shared: Arc::clone(&shared),
            provider: Some(Arc::clone(self)),
        };

        // What the turn opens with and the prompt: read off the directory as the turn opens.
        let (leading, prompt, thread_id, refusing) = match &kind {
            TurnKind::Start => {
                let section = tool_directory
                    .as_deref()
                    .map(attachments::skills_prompt_section)
                    .unwrap_or_default();
                let (events, _) = attachments::offered_skills(tool_directory.as_deref(), None);
                let opening = desktop_agentattachments_rs::port::opening_prompt(
                    opts.get("context")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    section,
                    opts.get("cliTools").cloned().unwrap_or(Value::Null),
                )
                .unwrap_or_default();
                (
                    events,
                    with_attachment_note(&opening, opts.get("attachments")),
                    None,
                    false,
                )
            }
            TurnKind::Resume {
                thread_id, message, ..
            } => {
                let before = opts
                    .get("skillsBefore")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice);
                let (events, section) =
                    attachments::offered_skills(tool_directory.as_deref(), before);
                let said = desktop_agentattachments_rs::port::with_skills_section(
                    message.clone(),
                    section,
                )
                .unwrap_or_default();
                (
                    events,
                    with_attachment_note(&said, opts.get("attachments")),
                    Some(thread_id.clone()),
                    opts.get("refuseCallsExcept").is_some_and(|v| !v.is_null()),
                )
            }
        };
        let emit = {
            let link = Arc::clone(&self.link);
            let turn = turn.clone();
            move |event: Value| link.send(json!({ "t": "event", "turn": turn, "event": event }))
        };
        for event in &leading {
            emit(event.clone());
        }
        let lease = reads.lease.as_ref().map(|l| l.id.clone());
        lock(&shared.leases).extend(lease.clone());
        let built = match self.built(&kind, &opts, &node, &reads) {
            Ok(built) => built,
            Err(message) => {
                shared.release(self);
                let error = TurnError::Failed { message };
                self.link
                    .send(json!({ "t": "end", "turn": turn, "error": error.to_json() }));
                return handle;
            }
        };
        let scope_value = opts.get("processScope").filter(|s| !s.is_null()).cloned();
        let per_turn: Vec<String> = reads
            .lease
            .as_ref()
            .map(|l| l.environment.keys().cloned().collect())
            .unwrap_or_default();
        let key = warm_key(
            &built.options,
            &built.hooks,
            opts.get("warmKey").and_then(Value::as_str),
            &per_turn,
            scope_value.as_ref(),
        );
        let adopted = self.take_warm(&key);
        if let Some(adopted) = &adopted {
            adopt_warm_scope(
                scope_of(adopted.scope.as_ref()).as_ref(),
                scope_of(scope_value.as_ref()).as_ref(),
            );
            if shared.aborted.load(Ordering::SeqCst) {
                adopted.opened.control.abort();
            }
        }
        let processes = ClaudeProcesses::new(scope_of(scope_value.as_ref()), self.unkillable);
        let show_words = opts.get("streamDeltas").and_then(Value::as_bool) == Some(true);
        let own_queue: Interceptions = Arc::default();
        // An adopted warm query is said the prompt now, as the TypeScript's adoption did; a turn
        // of its own keeps the prompt until its query is opened, at the first read.
        let (reading, queue, adopted_processes) = match adopted {
            Some(warm) => {
                warm.processes.reopen();
                warm.opened.control.push(sent(&prompt, &uuid));
                *lock(&shared.control) = Some(Arc::clone(&warm.opened.control));
                *lock(&shared.warm_control) = Some(Arc::clone(&warm.opened.control));
                shared.on_warm.store(true, Ordering::SeqCst);
                lock(&shared.leases).extend(warm.lease.clone());
                (Some(warm.opened), warm.interceptions, Some(warm.processes))
            }
            None => {
                lock(&shared.pending).push(sent(&prompt, &uuid));
                (None, Arc::clone(&own_queue), None)
            }
        };
        let warm_lease = if shared.on_warm.load(Ordering::SeqCst) {
            lock(&shared.leases)
                .iter()
                .skip(usize::from(lease.is_some()))
                .nth(0)
                .cloned()
        } else {
            None
        };
        let run = TurnRun {
            provider: Arc::clone(self),
            shared: Arc::clone(&shared),
            built,
            processes,
            prompt,
            show_words,
            refusing,
            thread_id,
            own_queue,
            adopted_processes,
            warm_lease,
        };
        *lock(&shared.prepared) = Some(Prepared {
            run,
            reading,
            queue,
            emit: Box::new(emit),
        });
        handle
    }

    /// `sideCall`.
    pub fn side_call(
        self: &Arc<Self>,
        turn: String,
        opts: &Map<String, Value>,
        node: &NodeContext,
        api_key: Option<&str>,
    ) -> TurnHandle {
        let built = Built {
            options: build_side_call_options(opts, self.executable_path.as_deref(), api_key, node),
            hooks: Vec::new(),
        };
        let shared = Shared::new(&turn);
        shared.read.store(true, Ordering::SeqCst);
        let processes = ClaudeProcesses::new(None, false);
        let queue: Interceptions = Arc::default();
        let opened = match &self.remote {
            Some(remote) => remote.open(&self.link, &self.id, &turn, &built.options, Vec::new()),
            None => open_local(&built.options, Vec::new(), Arc::clone(&processes), true),
        };
        let _ = queue;
        opened.control.push(user_message(
            opts.get("input").and_then(Value::as_str).unwrap_or(""),
        ));
        *lock(&shared.control) = Some(Arc::clone(&opened.control));
        let link = Arc::clone(&self.link);
        let provider = Arc::clone(self);
        let run_shared = Arc::clone(&shared);
        let side_processes = Arc::clone(&processes);
        tokio::spawn(async move {
            let Opened {
                mut messages,
                control,
            } = opened;
            let mut state = QueryState::default();
            let mut failure = None;
            loop {
                let item = tokio::select! {
                    item = messages.recv() => item,
                    () = run_shared.stop.cancelled() => { control.return_now(); break; }
                };
                match item {
                    None => break,
                    Some(Item::Failed(message)) => {
                        failure = Some(message);
                        break;
                    }
                    Some(Item::Message(message)) => {
                        let (mapped, recognised) = map_message(&message, &mut state);
                        if !recognised {
                            provider.unmapped(&message);
                        }
                        if message.get("type").and_then(Value::as_str) == Some("result") {
                            control.close();
                        }
                        for event in mapped {
                            link.send(
                                json!({ "t": "event", "turn": run_shared.turn, "event": event }),
                            );
                        }
                    }
                }
            }
            control.close();
            side_processes.close();
            let mut end = json!({ "t": "end", "turn": run_shared.turn });
            if let Some(message) = failure {
                end["error"] = TurnError::Failed { message }.to_json();
            }
            link.send(end);
        });
        TurnHandle {
            shared,
            provider: None,
        }
    }

    /// `describeSession`.
    pub fn describe(&self, turn: &Map<String, Value>, node: &NodeContext) -> Value {
        let cwd = turn
            .get("cwd")
            .and_then(Value::as_str)
            .map_or_else(|| node.cwd.clone(), str::to_string);
        let mut opts = Map::new();
        for key in [
            "model",
            "reasoningEffort",
            "toolDirectory",
            "repositoryMcp",
            "memoryScopes",
        ] {
            if let Some(value) = turn.get(key).filter(|v| !v.is_null()) {
                opts.insert(key.into(), value.clone());
            }
        }
        let adapter = Adapter {
            config: self.config.as_ref(),
            enable_comment_tool: self.enable_comment_tool,
            executable_path: self.executable_path.as_deref(),
            eo_mcp: self.eo_mcp.as_ref(),
            ..Adapter::default()
        };
        match build_options(
            &Turn {
                cwd,
                opts: &opts,
                resume: None,
                describing: true,
            },
            &adapter,
            node,
        ) {
            Ok(built) => describe(
                &built,
                self.config.as_ref(),
                turn.get("toolDirectory")
                    .and_then(Value::as_str)
                    .filter(|d| !d.is_empty()),
            ),
            Err(_) => Value::Null,
        }
    }
}

/// One turn, run: `stream`, `queried` and `events` of claude.ts.
struct TurnRun {
    provider: Arc<ClaudeProvider>,
    shared: Arc<Shared>,
    built: Built,
    processes: Arc<ClaudeProcesses>,
    own_queue: Interceptions,
    adopted_processes: Option<Arc<ClaudeProcesses>>,
    warm_lease: Option<String>,
    prompt: String,
    show_words: bool,
    refusing: bool,
    thread_id: Option<String>,
}

impl TurnRun {
    async fn run(
        mut self,
        reading: Option<Opened>,
        mut queue: Interceptions,
        emit: Box<dyn Fn(Value) + Send + Sync>,
    ) {
        let provider = Arc::clone(&self.provider);
        let shared = Arc::clone(&self.shared);
        let own_queue = Arc::clone(&self.own_queue);
        let adopted_processes = self.adopted_processes.clone();
        let mut warm_lease = self.warm_lease.take();
        // The turn's own query, opened now, at its first read — unless it was let go of or
        // cancelled unread, which leaves nothing to open (`if (finished) return;`).
        let mut reading = match reading {
            Some(adopted) => Some(adopted),
            None if shared.stop.is_cancelled() || shared.released.load(Ordering::SeqCst) => None,
            None => {
                let opened = provider.open(&shared.turn, &self.built, &own_queue, &self.processes);
                let mut control = lock(&shared.control);
                for message in std::mem::take(&mut *lock(&shared.pending)) {
                    opened.control.push(message);
                }
                *control = Some(Arc::clone(&opened.control));
                drop(control);
                Some(opened)
            }
        };
        if shared.aborted.load(Ordering::SeqCst)
            && let Some(control) = lock(&shared.control).clone()
        {
            control.abort();
        }
        let prompt_suggestions = self.built.options.get("promptSuggestions") == Some(&json!(true));
        let mut state = QueryState::default();
        let mut last_beat: Option<Instant> = None;
        let mut beating = move || {
            let now = Instant::now();
            if last_beat.is_some_and(|at| now.duration_since(at) < HEARTBEAT_EVERY) {
                return false;
            }
            last_beat = Some(now);
            true
        };
        let mut not_ours: Option<Vec<Value>> = None;
        let mut result_id: Option<Value> = None;
        let mut failure: Option<TurnError> = None;
        let mut heard_on_warm = false;
        let refusing = self.refusing;
        let show_words = self.show_words;
        let forward = |event: Value| {
            if refusing
                && matches!(
                    event.get("type").and_then(Value::as_str),
                    Some("skill_loaded" | "file_edit")
                )
            {
                return;
            }
            emit(event);
        };

        'reading: while let Some(opened) = reading.as_mut() {
            let item = tokio::select! {
                item = opened.messages.recv() => item,
                () = shared.stop.cancelled() => {
                    opened.control.return_now();
                    break 'reading;
                }
            };
            let on_warm = shared.on_warm.load(Ordering::SeqCst);
            match item {
                Some(Item::Message(message)) => {
                    if on_warm {
                        heard_on_warm = true;
                        lock(&shared.steered_early).clear();
                    }
                    for event in drain(&queue) {
                        forward(event);
                    }
                    let (mapped, recognised) = map_message(&message, &mut state);
                    if !recognised {
                        provider.unmapped(&message);
                    }
                    let is_result = message.get("type").and_then(Value::as_str) == Some("result");
                    let said = lock(&shared.said).clone();
                    if is_result && !answers_turn(&message, &said) {
                        not_ours = Some(mapped);
                        if beating() {
                            forward(json!({ "type": "heartbeat" }));
                        }
                        continue;
                    }
                    if is_result {
                        not_ours = None;
                        shared.turn_over.store(true, Ordering::SeqCst);
                        result_id = message.get("uuid").cloned();
                        opened.control.close();
                    }
                    let empty = mapped.is_empty();
                    for mut event in mapped {
                        let kind = event
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if kind == "output_delta" && !show_words {
                            if beating() {
                                forward(json!({ "type": "heartbeat" }));
                            }
                            continue;
                        }
                        if kind == "prompt_suggestion" {
                            if prompt_suggestions && shared.turn_over.load(Ordering::SeqCst) {
                                if let (Some(id), Value::Object(e)) = (&result_id, &mut event) {
                                    e.insert("turnId".into(), id.clone());
                                }
                                forward(event);
                            }
                            continue;
                        }
                        forward(event);
                    }
                    if empty && beating() {
                        forward(json!({ "type": "heartbeat" }));
                    }
                }
                None if on_warm && !heard_on_warm => {
                    // The warm query ended before it said anything: a process that died while
                    // it waited. The turn is opened afresh on its own options.
                    if let Some(next) = self
                        .fall_back(
                            &mut reading,
                            &own_queue,
                            &mut warm_lease,
                            adopted_processes.as_ref(),
                        )
                        .await
                    {
                        failure = Some(next);
                        break;
                    }
                    queue = Arc::clone(&own_queue);
                }
                Some(Item::Failed(message))
                    if on_warm && !heard_on_warm && !opened.control.aborted() =>
                {
                    provider.link.warn(&format!("[eo] the Claude process started ahead of this turn had stopped; starting another: Error: {message}"));
                    if let Some(next) = self
                        .fall_back(
                            &mut reading,
                            &own_queue,
                            &mut warm_lease,
                            adopted_processes.as_ref(),
                        )
                        .await
                    {
                        failure = Some(next);
                        break;
                    }
                    queue = Arc::clone(&own_queue);
                }
                None => {
                    for event in drain(&queue) {
                        forward(event);
                    }
                    if let Some(rest) = not_ours.take() {
                        for event in rest {
                            forward(event);
                        }
                    }
                    break;
                }
                Some(Item::Failed(message)) => {
                    let stderr = {
                        let own = self.processes.stderr();
                        if own.is_empty() {
                            adopted_processes
                                .as_ref()
                                .map(|p| p.stderr())
                                .unwrap_or_default()
                        } else {
                            own
                        }
                    };
                    failure = Some(TurnError::Failed {
                        message: processes::with_stderr(&message, &stderr),
                    });
                    break;
                }
            }
        }
        shared.turn_over.store(true, Ordering::SeqCst);
        if let Some(control) = lock(&shared.control).clone() {
            control.close();
        }

        // The TypeScript ended a turn's processes and let its bearers go in the stream's
        // `finally`, which runs when the reader asks past the last event or lets go of the turn
        // — not when the CLI finished. So the turn waits here for Node to say its reader has
        // got that far (`finish`) or let go (`return`).
        if !shared.stop.is_cancelled() {
            // Nothing the host holds now: the reader's turn to move.
            self.processes.close();
            if let Some(adopted) = &adopted_processes {
                adopted.close();
            }
            provider
                .link
                .send(json!({ "t": "over", "turn": shared.turn }));
            shared.finish.cancelled().await;
        }

        let _ending = crate::quiet::Busy::start();
        // However the turn ended, its CLIs are ended before it is over (EO-493), the adopted
        // warm one's too; a survivor outranks whatever else ended it.
        let grace = provider.grace;
        let (own, adopted) = tokio::join!(self.processes.end(grace), async {
            match &adopted_processes {
                Some(p) => p.end(grace).await,
                None => Vec::new(),
            }
        });
        let survivors: Vec<i64> = own.into_iter().chain(adopted).collect();
        if !survivors.is_empty() {
            failure = Some(TurnError::TurnNotEnded { pids: survivors });
        }
        self.processes.close();
        if let Some(adopted) = &adopted_processes {
            adopted.close();
        }
        let _ = warm_lease.take();
        shared.release(&provider);
        if let (Some(thread_id), Some(TurnError::Failed { message })) = (&self.thread_id, &failure)
            && is_missing_session(message)
        {
            failure = Some(TurnError::ThreadNotFound {
                thread_id: thread_id.clone(),
            });
        }
        let mut end = json!({ "t": "end", "turn": shared.turn });
        if let Some(error) = failure {
            end["error"] = error.to_json();
        }
        provider.link.send(end);
    }

    /// The warm query let go of, and the turn's own opened: `Some` when the warm one's process
    /// would not end.
    async fn fall_back(
        &mut self,
        reading: &mut Option<Opened>,
        own_queue: &Interceptions,
        warm_lease: &mut Option<String>,
        warm_processes: Option<&Arc<ClaudeProcesses>>,
    ) -> Option<TurnError> {
        let shared = Arc::clone(&self.shared);
        if let Some(old) = reading.take() {
            if old.control.aborted() {
                return None;
            }
            old.control.close();
            old.control.abort();
        }
        if let Some(processes) = warm_processes {
            let survivors = processes.end(self.provider.grace).await;
            if !survivors.is_empty() {
                return Some(TurnError::TurnNotEnded { pids: survivors });
            }
        }
        // The warm query's bearer goes with it; the turn keeps its own.
        if let Some(warm) = warm_lease.take() {
            lock(&shared.leases).retain(|lease| *lease != warm);
            if !shared.released.load(Ordering::SeqCst) {
                self.provider.release(Some(&warm));
            }
        }
        shared.on_warm.store(false, Ordering::SeqCst);
        *lock(&shared.warm_control) = None;
        let uuid = self
            .provider
            .link
            .ask("uuid", Value::Null)
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        lock(&shared.said).push(uuid.clone());
        let opened = self
            .provider
            .open(&shared.turn, &self.built, own_queue, &self.processes);
        opened.control.push(sent(&self.prompt, &uuid));
        for steered in std::mem::take(&mut *lock(&shared.steered_early)) {
            opened.control.push(steered);
        }
        if shared.aborted.load(Ordering::SeqCst) {
            opened.control.abort();
        }
        *lock(&shared.control) = Some(Arc::clone(&opened.control));
        *reading = Some(opened);
        None
    }
}
