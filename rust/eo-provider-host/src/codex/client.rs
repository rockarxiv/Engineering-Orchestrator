//! `CodexClient` (`providers/codexClient.ts`): a thread opened, resumed or forked on an
//! app-server, a turn run on it and translated, steered and interrupted, a thread sampled, and
//! the one app-server started ahead of its turn, which is the host's, process-wide, as it was
//! Node's. A turn is read as the TypeScript's generator was pulled (`ClientTurn`): each step runs
//! when its reader asks for it, which is when the TypeScript ran it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eo_process::run_scope::{RunProcessScope, adopt_warm_scope, warm_scope_key};
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, watch};

use super::app_server::{Connection, Exit, Fake, Launch, RpcError};
use super::translate::{TurnTranslator, config_arguments};
use crate::link::Link;
use crate::node::NodeContext;

pub const TOO_FEW_COMPLETED_TURNS: &str = "Not forked: the thread holds too few completed turns";
pub const TURNS_NOT_COUNTED: &str = "Not forked: the thread's completed turns could not be counted";
pub const CODEX_NOT_INSTALLED: &str = "The Codex CLI is not installed. Install it from the Agents screen, or set the agent's executable path.";
pub const SHUTDOWN_GRACE_MS: u64 = 2_000;
const USAGE_SETTLE: Duration = Duration::from_millis(1_000);
const PREWARM_IDLE: Duration = Duration::from_millis(60_000);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A callback the client calls once: the admin bearer let go (`afterTurn`).
pub type Release = Arc<dyn Fn() + Send + Sync>;
/// `configGuard`: why Codex's configuration undoes a sandbox, or nothing.
pub type Guard = Arc<dyn Fn(&Value) -> Option<String> + Send + Sync>;
/// `onUnmappedNotification`.
pub type Unmapped = Arc<dyn Fn(Value) + Send + Sync>;

/// `CodexClientOptions`.
#[derive(Clone)]
pub struct ClientOptions {
    pub executable: Option<String>,
    pub config: Option<Map<String, Value>>,
    pub env: Option<Map<String, Value>>,
    pub per_turn_env: Vec<String>,
    pub shutdown_grace_ms: u64,
    pub kill_grace_ms: u64,
    pub config_guard: Option<Guard>,
    pub after_turn: Option<Release>,
    pub on_unmapped: Option<Unmapped>,
    pub node: NodeContext,
    pub fake: Option<Fake>,
}

/// One client: one turn's launch.
pub struct Client {
    pub options: ClientOptions,
    link: Arc<Link>,
}

/// A thread opened on a connection, and the notifications it has said.
struct Opened {
    connection: Arc<Connection>,
    notes: mpsc::UnboundedReceiver<Value>,
    thread_id: String,
    model: Option<String>,
    fork: Option<Value>,
}

/// The warm slot: one app-server started ahead of its turn, for the whole host.
struct Warm {
    key: String,
    ready: watch::Receiver<bool>,
    cell: Arc<Mutex<Option<Result<Opened, RpcError>>>>,
    timer: tokio::task::AbortHandle,
    release: Option<Release>,
    scope: Option<RunProcessScope>,
}

static WARM: Mutex<Option<Warm>> = Mutex::new(None);

fn after_turn(release: &Option<Release>) {
    if let Some(release) = release {
        release();
    }
}

fn close_warm(going: Warm) {
    tokio::spawn(async move {
        let mut ready = going.ready.clone();
        let _ = ready.wait_for(|r| *r).await;
        if let Some(Ok(opened)) = lock(&going.cell).take() {
            opened.connection.close();
        }
        after_turn(&going.release);
    });
}

/// `dropWarmCodexThread`.
pub fn drop_warm() {
    let going = lock(&WARM).take();
    if let Some(going) = going {
        going.timer.abort();
        close_warm(going);
    }
}

fn warm_timer() -> tokio::task::AbortHandle {
    tokio::spawn(async {
        tokio::time::sleep(PREWARM_IDLE).await;
        drop_warm();
    })
    .abort_handle()
}

/// `threadParamsOf`.
fn thread_params(thread: &Map<String, Value>, node: &NodeContext) -> Map<String, Value> {
    let mut params = Map::new();
    let text = |k: &str| {
        thread
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    if let Some(model) = text("model") {
        params.insert("model".into(), json!(model));
    }
    params.insert(
        "cwd".into(),
        json!(text("workingDirectory").unwrap_or(&node.cwd)),
    );
    if let Some(sandbox) = text("sandboxMode") {
        params.insert("sandbox".into(), json!(sandbox));
    }
    if let Some(policy) = text("approvalPolicy") {
        params.insert("approvalPolicy".into(), json!(policy));
    }
    if let Some(instructions) = text("baseInstructions") {
        params.insert("baseInstructions".into(), json!(instructions));
    }
    if thread.get("ephemeral").and_then(Value::as_bool) == Some(true) {
        params.insert("ephemeral".into(), json!(true));
    }
    params
}

fn with(mut base: Map<String, Value>, extra: Value) -> Value {
    if let Value::Object(extra) = extra {
        for (k, v) in extra {
            base.insert(k, v);
        }
    }
    Value::Object(base)
}

/// The turn a turn's steer and interrupt reach (`LiveTurn`): unknown until it has started, and
/// none once it is over.
#[derive(Default)]
pub struct Live {
    target: Mutex<Option<(Arc<Connection>, String, String)>>,
    over: watch::Sender<bool>,
    begun: watch::Sender<bool>,
    usage_owed: Mutex<Vec<String>>,
    usage_settled: watch::Sender<u64>,
}

impl Live {
    fn begin(&self, connection: &Arc<Connection>, thread: &str, turn: &str) {
        if *self.over.borrow() {
            return;
        }
        *lock(&self.target) = Some((Arc::clone(connection), thread.into(), turn.into()));
        self.begun.send_replace(true);
    }

    pub fn end(&self) {
        self.over.send_replace(true);
        *lock(&self.target) = None;
        self.usage_settled.send_modify(|n| *n += 1);
    }

    pub fn is_over(&self) -> bool {
        *self.over.borrow()
    }

    /// `observe`: what the app-server says, as it says it.
    fn observe(&self, method: &str, params: &Value) {
        let Some(turn) = params.get("turnId").and_then(Value::as_str) else {
            return;
        };
        if method == "item/completed" {
            lock(&self.usage_owed).push(turn.into());
        } else if method == "thread/tokenUsage/updated" {
            lock(&self.usage_owed).retain(|t| t != turn);
            if lock(&self.target)
                .as_ref()
                .is_some_and(|(_, _, t)| t == turn)
            {
                self.usage_settled.send_modify(|n| *n += 1);
            }
        }
    }

    async fn running(&self) -> Option<(Arc<Connection>, String, String)> {
        let mut begun = self.begun.subscribe();
        let mut over = self.over.subscribe();
        tokio::select! {
            _ = begun.wait_for(|b| *b) => {}
            _ = over.wait_for(|o| *o) => {}
        }
        lock(&self.target).clone()
    }

    pub async fn interrupt(&self) {
        let Some((connection, thread, turn)) = self.running().await else {
            return;
        };
        if lock(&self.usage_owed).contains(&turn) {
            let mut settled = self.usage_settled.subscribe();
            let seen = *settled.borrow();
            let _ = tokio::time::timeout(USAGE_SETTLE, settled.wait_for(|n| *n != seen)).await;
            if self.is_over() {
                return;
            }
        }
        let _ = connection
            .request(
                "turn/interrupt",
                Some(json!({ "threadId": thread, "turnId": turn })),
            )
            .await;
    }

    pub async fn steer(&self, message: &str) -> bool {
        let Some((connection, thread, turn)) = self.running().await else {
            return false;
        };
        connection.request("turn/steer", Some(json!({ "threadId": thread, "expectedTurnId": turn, "input": [{ "type": "text", "text": message, "text_elements": [] }] }))).await.is_ok()
    }
}

/// What a turn is asked to do.
pub struct TurnSpec {
    pub resume_id: Option<String>,
    pub thread: Map<String, Value>,
    pub input: String,
    pub output_schema: Option<Value>,
    pub warm_key: Option<String>,
}

/// What a turn threw: the error, and the processes that would not end.
pub type TurnFailure = (RpcError, Vec<i64>);

impl Client {
    pub fn new(options: ClientOptions, link: Arc<Link>) -> Arc<Self> {
        Arc::new(Self { options, link })
    }

    fn after_turn(&self) {
        after_turn(&self.options.after_turn);
    }

    /// `warmKey`.
    fn warm_key(
        &self,
        resume: Option<&str>,
        thread: &Map<String, Value>,
        warm_key: Option<&str>,
    ) -> Option<String> {
        let env = self.options.env.as_ref().map(|env| {
            let mut env = env.clone();
            for name in &self.options.per_turn_env {
                if env.contains_key(name) {
                    env.insert(name.clone(), json!("<per turn>"));
                }
            }
            Value::Object(env)
        });
        let args = config_arguments(self.options.config.as_ref(), thread).ok()?;
        let matched: Map<String, Value> = thread
            .iter()
            .filter(|(k, _)| *k != "processScope")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Some(
            json!([
                self.options.executable,
                args,
                env,
                resume,
                matched,
                warm_key,
                warm_scope_key(scope_of(thread).as_ref())
            ])
            .to_string(),
        )
    }

    fn connect(&self, thread: &Map<String, Value>) -> Result<Arc<Connection>, RpcError> {
        let executable = self
            .options
            .executable
            .clone()
            .ok_or_else(|| RpcError::plain(CODEX_NOT_INSTALLED))?;
        let args =
            config_arguments(self.options.config.as_ref(), thread).map_err(RpcError::plain)?;
        let env = self
            .options
            .env
            .clone()
            .unwrap_or_else(|| self.options.node.env.clone());
        let home = env
            .get("CODEX_HOME")
            .and_then(Value::as_str)
            .map(str::to_string);
        let connection = Connection::start(
            Launch {
                executable: &executable,
                args,
                env,
                cwd: &self.options.node.cwd,
                scope: scope_of(thread),
                fake: self.options.fake.as_ref(),
            },
            &self.link,
        );
        // The home is in use while the app-server runs in it (`holdCodexHome`): no preparation
        // scrubs it and no sweep claims it.
        if let Some(home) = home {
            let held = super::home::hold(&home);
            let watched = Arc::clone(&connection);
            tokio::spawn(async move {
                watched.exited().await;
                drop(held);
            });
        }
        Ok(connection)
    }

    /// `openOn`, with the fork's own path.
    async fn open_on(
        &self,
        connection: &Arc<Connection>,
        notes: mpsc::UnboundedReceiver<Value>,
        resume: Option<&str>,
        thread: &Map<String, Value>,
    ) -> Result<Opened, RpcError> {
        let forking = resume.is_some() && thread.get("fork").and_then(Value::as_bool) == Some(true);
        connection
            .initialize(if forking {
                json!({ "experimentalApi": true })
            } else {
                Value::Null
            })
            .await?;
        let params = thread_params(thread, &self.options.node);
        if let Some(guard) = &self.options.config_guard {
            let read = connection
                .request("config/read", Some(json!({ "cwd": params["cwd"] })))
                .await
                .ok();
            let config = read
                .as_ref()
                .and_then(|r| r.get("config"))
                .filter(|c| c.is_object())
                .cloned();
            let Some(config) = config else {
                return Err(RpcError::plain(
                    "EO did not run this sandboxed turn: it could not read Codex's configuration to check that nothing in it undoes the sandbox.",
                ));
            };
            if let Some(problem) = guard(&config) {
                return Err(RpcError::plain(problem));
            }
        }
        if let (true, Some(resume)) = (forking, resume) {
            let after = thread
                .get("forkAfterCompletedTurns")
                .and_then(Value::as_u64);
            return self
                .open_fork(connection, notes, resume, params, after)
                .await;
        }
        let answer = match resume {
            None => {
                connection
                    .request("thread/start", Some(Value::Object(params)))
                    .await?
            }
            Some(id) => {
                connection
                    .request(
                        "thread/resume",
                        Some(with(
                            json!({ "threadId": id })
                                .as_object()
                                .cloned()
                                .unwrap_or_default(),
                            with(params, json!({ "excludeTurns": true })),
                        )),
                    )
                    .await?
            }
        };
        let thread_id = answer
            .get("thread")
            .and_then(|t| t.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| resume.map(str::to_string));
        let model = answer
            .get("model")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
            .map(str::to_string);
        let Some(thread_id) = thread_id else {
            return Err(RpcError::plain(format!(
                "{} returned no thread id",
                if resume.is_none() {
                    "thread/start"
                } else {
                    "thread/resume"
                }
            )));
        };
        Ok(Opened {
            connection: Arc::clone(connection),
            notes,
            thread_id,
            model,
            fork: None,
        })
    }

    async fn open_fork(
        &self,
        connection: &Arc<Connection>,
        notes: mpsc::UnboundedReceiver<Value>,
        resume: &str,
        params: Map<String, Value>,
        after: Option<u64>,
    ) -> Result<Opened, RpcError> {
        let resume_params = with(
            json!({ "threadId": resume })
                .as_object()
                .cloned()
                .unwrap_or_default(),
            with(params.clone(), json!({ "excludeTurns": true })),
        );
        let mut counted = after.is_none();
        let attempt: Result<Opened, RpcError> = async {
            connection.request("thread/resume", Some(resume_params.clone())).await?;
            if let Some(wanted) = after {
                self.holds_completed_turns(connection, resume, wanted).await?;
                counted = true;
            }
            let answer = connection.request("thread/fork", Some(json!({ "threadId": resume, "experimentalPredictionMode": true, "ephemeral": true, "excludeTurns": true }))).await?;
            let Some(thread_id) = answer.get("thread").and_then(|t| t.get("id")).and_then(Value::as_str).map(str::to_string) else {
                return Err(RpcError::plain("thread/fork returned no thread id"));
            };
            let model = answer.get("model").and_then(Value::as_str).filter(|m| !m.is_empty()).map(str::to_string);
            Ok(Opened { connection: Arc::clone(connection), notes: mpsc::unbounded_channel().1, thread_id, model, fork: Some(json!({ "mode": "prediction" })) })
        }
        .await;
        let fallback = match attempt {
            Ok(mut opened) => {
                opened.notes = notes;
                return Ok(opened);
            }
            Err(error) => {
                if connection.exited_now().is_some()
                    || error.name == "AbortError"
                    || error.message.starts_with(TOO_FEW_COMPLETED_TURNS)
                    || error.message.starts_with(TURNS_NOT_COUNTED)
                {
                    return Err(error);
                }
                error.message
            }
        };
        if !counted {
            return Err(RpcError::plain(format!(
                "{TURNS_NOT_COUNTED}: thread {resume} could not be loaded to count them ({fallback})."
            )));
        }
        let answer = connection
            .request(
                "thread/fork",
                Some(with(
                    json!({ "threadId": resume })
                        .as_object()
                        .cloned()
                        .unwrap_or_default(),
                    with(params, json!({ "excludeTurns": true })),
                )),
            )
            .await?;
        let Some(thread_id) = answer
            .get("thread")
            .and_then(|t| t.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return Err(RpcError::plain("thread/fork returned no thread id"));
        };
        let model = answer
            .get("model")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
            .map(str::to_string);
        Ok(Opened {
            connection: Arc::clone(connection),
            notes,
            thread_id,
            model,
            fork: Some(json!({ "mode": "plain", "fallbackReason": fallback })),
        })
    }

    async fn holds_completed_turns(
        &self,
        connection: &Arc<Connection>,
        thread: &str,
        wanted: u64,
    ) -> Result<(), RpcError> {
        let mut found = 0u64;
        let mut cursor: Option<String> = None;
        loop {
            let mut params = json!({ "threadId": thread, "limit": 20, "sortDirection": "desc", "itemsView": "notLoaded" });
            if let Some(cursor) = &cursor {
                params["cursor"] = json!(cursor);
            }
            let page = match connection.request("thread/turns/list", Some(params)).await {
                Ok(page) => page,
                Err(error) => {
                    if connection.exited_now().is_some() || error.name == "AbortError" {
                        return Err(error);
                    }
                    return Err(RpcError::plain(format!(
                        "{TURNS_NOT_COUNTED}: thread {thread}'s turns could not be listed ({}).",
                        error.message
                    )));
                }
            };
            let turns = page
                .get("data")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            found += turns
                .iter()
                .filter(|t| t.get("status").and_then(Value::as_str) == Some("completed"))
                .count() as u64;
            cursor = page
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|_| !turns.is_empty())
                .map(str::to_string);
            if found >= wanted || cursor.is_none() {
                break;
            }
        }
        if found < wanted {
            return Err(RpcError::plain(format!(
                "{TOO_FEW_COMPLETED_TURNS}: thread {thread} holds {found}, fewer than {wanted}."
            )));
        }
        Ok(())
    }

    /// `openThread` on a new connection: closed again if the thread could not be opened.
    async fn open_thread(
        &self,
        resume: Option<&str>,
        thread: &Map<String, Value>,
    ) -> Result<Opened, RpcError> {
        let connection = self.connect(thread)?;
        let notes = lock(&connection.notifications)
            .take()
            .unwrap_or_else(|| mpsc::unbounded_channel().1);
        match self.open_on(&connection, notes, resume, thread).await {
            Ok(opened) => Ok(opened),
            Err(error) => {
                connection.close();
                Err(error)
            }
        }
    }

    /// `prewarm`.
    pub fn prewarm(
        self: &Arc<Self>,
        resume: Option<String>,
        thread: Map<String, Value>,
        warm_key: Option<String>,
    ) {
        let key = self.warm_key(resume.as_deref(), &thread, warm_key.as_deref());
        let same = key.is_some()
            && lock(&WARM)
                .as_ref()
                .is_some_and(|w| Some(&w.key) == key.as_ref());
        if key.is_none() || same {
            self.after_turn();
            if same {
                let mut warm = lock(&WARM);
                if let Some(warm) = warm.as_mut() {
                    warm.timer.abort();
                    warm.timer = warm_timer();
                }
            }
            return;
        }
        drop_warm();
        let (ready_tx, ready) = watch::channel(false);
        let cell = Arc::new(Mutex::new(None));
        let filling = Arc::clone(&cell);
        let client = Arc::clone(self);
        let scope = scope_of(&thread);
        tokio::spawn(async move {
            let _opening = crate::quiet::Busy::start();
            let opened = client.open_thread(resume.as_deref(), &thread).await;
            if let Err(error) = &opened {
                eprintln!(
                    "[eo] could not start Codex ahead of a turn: {}: {}",
                    error.name, error.message
                );
            }
            *lock(&filling) = Some(opened);
            ready_tx.send_replace(true);
        });
        *lock(&WARM) = Some(Warm {
            key: key.unwrap_or_default(),
            ready,
            cell,
            timer: warm_timer(),
            release: self.options.after_turn.clone(),
            scope,
        });
    }

    /// `takeWarm`: the warm thread if it was started for exactly this turn and is still alive.
    async fn take_warm(
        &self,
        key: Option<&str>,
        aborted: &watch::Receiver<bool>,
        scope: Option<&RunProcessScope>,
    ) -> Result<Option<(Opened, Option<Release>)>, RpcError> {
        let taken = {
            let mut warm = lock(&WARM);
            match (warm.as_ref(), key) {
                (Some(w), Some(key)) if w.key == key => warm.take(),
                _ => None,
            }
        };
        let Some(taken) = taken else {
            drop_warm();
            return Ok(None);
        };
        taken.timer.abort();
        let mut ready = taken.ready.clone();
        let mut abort = aborted.clone();
        let cancelled = tokio::select! {
            _ = ready.wait_for(|r| *r) => false,
            _ = abort.wait_for(|a| *a) => true,
        };
        if cancelled {
            close_warm(taken);
            return Err(RpcError::abort());
        }
        let opened = lock(&taken.cell).take();
        match opened {
            Some(Ok(opened))
                if opened.connection.exited_now().is_none()
                    && !opened.connection.gone_unreported() =>
            {
                adopt_warm_scope(taken.scope.as_ref(), scope);
                Ok(Some((opened, taken.release)))
            }
            _ => {
                after_turn(&taken.release);
                Ok(None)
            }
        }
    }

    /// `sampleThread`.
    pub async fn sample(
        self: &Arc<Self>,
        thread_id: &str,
        thread: &Map<String, Value>,
        request: &Value,
        aborted: watch::Receiver<bool>,
    ) -> Result<Value, (RpcError, Vec<i64>)> {
        if *aborted.borrow() {
            return Err((RpcError::abort(), Vec::new()));
        }
        let _sampling = crate::quiet::Busy::start();
        let connection = self.connect(thread).map_err(|e| (e, Vec::new()))?;
        let mut answered = false;
        let mut abort = aborted.clone();
        let work = async {
            connection
                .initialize(json!({ "experimentalApi": true }))
                .await?;
            let resumed = connection
                .request(
                    "thread/resume",
                    Some(with(
                        json!({ "threadId": thread_id })
                            .as_object()
                            .cloned()
                            .unwrap_or_default(),
                        with(
                            thread_params(thread, &self.options.node),
                            json!({ "excludeTurns": true }),
                        ),
                    )),
                )
                .await?;
            let model = resumed
                .get("model")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty())
                .map(str::to_string);
            if let Some(after) = request.get("afterCompletedTurns").and_then(Value::as_u64) {
                self.holds_completed_turns(&connection, thread_id, after)
                    .await?;
            }
            let sampled = connection
                .request("thread/sample", Some(json!({ "threadId": thread_id, "expectedTurnId": request["expectedTurnId"], "prompt": request["prompt"], "threadSource": request["threadSource"], "disableMcp": true })))
                .await?;
            Ok::<(Value, Option<String>), RpcError>((sampled, model))
        };
        let outcome = tokio::select! {
            outcome = work => outcome,
            _ = abort.wait_for(|a| *a) => { connection.close(); Err(RpcError::abort()) }
        };
        let outcome = outcome.map_err(|e| {
            if *aborted.borrow() {
                RpcError::abort()
            } else {
                e
            }
        });
        if outcome.is_ok() {
            answered = true;
        }
        let ending = if answered {
            connection
                .shutdown(self.options.shutdown_grace_ms, self.options.kill_grace_ms)
                .await
        } else {
            connection.terminate(self.options.kill_grace_ms).await
        };
        let (sampled, model) = outcome.map_err(|e| (e, Vec::new()))?;
        ending?;
        let count = |v: Option<&Value>| {
            v.and_then(Value::as_f64)
                .filter(|n| n.is_finite() && *n >= 0.0)
                .map(|_| v.cloned().unwrap_or(Value::Null))
        };
        let input = count(sampled.get("inputTokens"));
        Ok(json!({
            "text": sampled.get("text").filter(|t| t.is_string()).cloned().unwrap_or(Value::Null),
            "model": model,
            "usage": input.map_or(Value::Null, |input| json!({ "inputTokens": input, "cachedInputTokens": count(sampled.get("cachedInputTokens")).unwrap_or(json!(0)), "outputTokens": count(sampled.get("outputTokens")).unwrap_or(Value::Null) })),
        }))
    }
}

enum Phase {
    /// Not read yet.
    Fresh(Box<TurnSpec>),
    /// Opened, and being read.
    Reading,
    /// Read to its end, or failed; its `finally` is still to run.
    Finishing { completed: bool },
    /// Over: its `finally` has run.
    Over,
}

/// One turn (`runStreamed`): its generator, pulled one event at a time.
pub struct ClientTurn {
    client: Arc<Client>,
    live: Arc<Live>,
    aborted: watch::Receiver<bool>,
    phase: Phase,
    started: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
    connection: Option<Arc<Connection>>,
    adopted: Option<Release>,
    queue: Option<mpsc::UnboundedReceiver<Value>>,
    translator: Option<TurnTranslator>,
    model: Option<String>,
    pending: VecDeque<Value>,
    done: bool,
    turn_started: Option<(String, Value)>,
    abort_watch: Option<tokio::task::AbortHandle>,
    unread: Option<tokio::task::AbortHandle>,
}

impl ClientTurn {
    /// `turn()`: built before anything is spawned. A turn cancelled before it is read is over at
    /// once (`unread`), its bearer let go.
    pub fn new(
        client: Arc<Client>,
        spec: TurnSpec,
        live: Arc<Live>,
        aborted: watch::Receiver<bool>,
    ) -> Self {
        let ended = Arc::new(AtomicBool::new(false));
        let started = Arc::new(AtomicBool::new(false));
        let unread = {
            let client = Arc::clone(&client);
            let ended = Arc::clone(&ended);
            let started = Arc::clone(&started);
            let mut abort = aborted.clone();
            tokio::spawn(async move {
                if abort.wait_for(|a| *a).await.is_ok()
                    && !started.load(Ordering::SeqCst)
                    && !ended.swap(true, Ordering::SeqCst)
                {
                    client.after_turn();
                }
            })
            .abort_handle()
        };
        Self {
            client,
            live,
            aborted,
            phase: Phase::Fresh(Box::new(spec)),
            started,
            ended,
            connection: None,
            adopted: None,
            queue: None,
            translator: None,
            model: None,
            pending: VecDeque::new(),
            done: false,
            turn_started: None,
            abort_watch: None,
            unread: Some(unread),
        }
    }

    fn is_aborted(&self) -> bool {
        *self.aborted.borrow()
    }

    /// `afterTurn`, once.
    fn turn_over(&self) {
        if !self.ended.swap(true, Ordering::SeqCst) {
            self.client.after_turn();
        }
    }

    /// `next()`.
    pub async fn next(&mut self) -> Option<Result<Value, TurnFailure>> {
        loop {
            match std::mem::replace(&mut self.phase, Phase::Over) {
                Phase::Over => return None,
                Phase::Fresh(spec) => {
                    self.started.store(true, Ordering::SeqCst);
                    if let Some(unread) = self.unread.take() {
                        unread.abort();
                    }
                    match self.open(*spec).await {
                        Ok(started) => {
                            self.phase = Phase::Reading;
                            return Some(Ok(started));
                        }
                        Err(error) => return self.finish(Err(error)).await.map(Err),
                    }
                }
                Phase::Finishing { completed } => return self.finish(Ok(completed)).await.map(Err),
                Phase::Reading => match self.read().await {
                    Ok(Some(event)) => {
                        self.phase = Phase::Reading;
                        return Some(Ok(event));
                    }
                    Ok(None) => self.phase = Phase::Finishing { completed: true },
                    Err(error) => return self.finish(Err(error)).await.map(Err),
                },
            }
        }
    }

    /// `return()`: the turn let go of where it stands; its `finally` runs now.
    pub async fn close(&mut self) -> Result<(), TurnFailure> {
        match std::mem::replace(&mut self.phase, Phase::Over) {
            Phase::Over => Ok(()),
            Phase::Fresh(_) => {
                if let Some(unread) = self.unread.take() {
                    unread.abort();
                }
                self.live.end();
                self.turn_over();
                Ok(())
            }
            Phase::Reading | Phase::Finishing { .. } => match self.finish(Ok(false)).await {
                None => Ok(()),
                Some(failure) => Err(failure),
            },
        }
    }

    /// The `finally` of `runTurn` and `run`: the app-server ended — shut down when the turn
    /// completed, terminated otherwise — then the turn over and its bearers let go. What the turn
    /// ends with: the error it was given, or the processes that would not go.
    async fn finish(&mut self, outcome: Result<bool, RpcError>) -> Option<TurnFailure> {
        self.phase = Phase::Over;
        if let Some(watch) = self.abort_watch.take() {
            watch.abort();
        }
        let completed = matches!(outcome, Ok(true));
        let ending = match self.connection.take() {
            None => Ok(()),
            Some(connection) => {
                let _ending = crate::quiet::Busy::start();
                if completed {
                    connection
                        .shutdown(
                            self.client.options.shutdown_grace_ms,
                            self.client.options.kill_grace_ms,
                        )
                        .await
                } else {
                    connection
                        .terminate(self.client.options.kill_grace_ms)
                        .await
                }
            }
        };
        self.live.end();
        self.turn_over();
        after_turn(&self.adopted.take());
        match (outcome, ending) {
            (_, Err(survivors)) => Some(survivors),
            (Err(error), Ok(())) => Some((error, Vec::new())),
            (Ok(_), Ok(())) => None,
        }
    }

    fn abort_error(&self, error: RpcError) -> RpcError {
        if self.is_aborted() {
            RpcError::abort()
        } else {
            error
        }
    }

    /// `runTurn` up to its first event: the warm thread adopted or a thread opened, and
    /// `thread.started`.
    async fn open(&mut self, spec: TurnSpec) -> Result<Value, RpcError> {
        if self.is_aborted() {
            return Err(RpcError::abort());
        }
        if self.client.options.executable.is_none() {
            return Err(RpcError::plain(CODEX_NOT_INSTALLED));
        }
        let key = self.client.warm_key(
            spec.resume_id.as_deref(),
            &spec.thread,
            spec.warm_key.as_deref(),
        );
        let warm = self
            .client
            .take_warm(
                key.as_deref(),
                &self.aborted,
                scope_of(&spec.thread).as_ref(),
            )
            .await?;
        let opened = match warm {
            Some((opened, release)) => {
                self.adopted = release;
                self.connection = Some(Arc::clone(&opened.connection));
                self.watch_abort();
                opened
            }
            None => {
                let connection = self.client.connect(&spec.thread)?;
                self.connection = Some(Arc::clone(&connection));
                self.watch_abort();
                // The app-server starting and the thread opening: work nothing outside the host
                // can see (`quiet`).
                let _opening = crate::quiet::Busy::start();
                let notes = lock(&connection.notifications)
                    .take()
                    .unwrap_or_else(|| mpsc::unbounded_channel().1);
                let mut abort = self.aborted.clone();
                let opening = self.client.open_on(
                    &connection,
                    notes,
                    spec.resume_id.as_deref(),
                    &spec.thread,
                );
                let opened = tokio::select! {
                    opened = opening => opened,
                    _ = abort.wait_for(|a| *a) => Err(RpcError::abort()),
                };
                opened.map_err(|e| self.abort_error(e))?
            }
        };
        // What the app-server says is heard as it says it (`pipe.watch`), and read as asked.
        let (tx, rx) = mpsc::unbounded_channel();
        let live = Arc::clone(&self.live);
        let mut notes = opened.notes;
        tokio::spawn(async move {
            while let Some(note) = notes.recv().await {
                let method = note
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                live.observe(&method, note.get("params").unwrap_or(&Value::Null));
                if tx.send(note).is_err() {
                    break;
                }
            }
        });
        self.queue = Some(rx);
        let mut started = Map::new();
        started.insert("type".into(), json!("thread.started"));
        started.insert("thread_id".into(), json!(opened.thread_id));
        if let Some(model) = &opened.model {
            started.insert("model".into(), json!(model));
        }
        if let Some(fork) = &opened.fork {
            started.insert("fork".into(), fork.clone());
        }
        let mut params = Map::new();
        params.insert("threadId".into(), json!(opened.thread_id));
        params.insert(
            "input".into(),
            json!([{ "type": "text", "text": spec.input, "text_elements": [] }]),
        );
        if let Some(effort) = spec
            .thread
            .get("modelReasoningEffort")
            .and_then(Value::as_str)
            .filter(|e| !e.is_empty())
        {
            params.insert("effort".into(), json!(effort));
        }
        if let Some(summary) = spec
            .thread
            .get("reasoningSummary")
            .and_then(Value::as_str)
            .filter(|e| !e.is_empty())
        {
            params.insert("summary".into(), json!(summary));
        }
        if let Some(schema) = &spec.output_schema {
            params.insert("outputSchema".into(), schema.clone());
        }
        self.turn_started = Some((opened.thread_id.clone(), Value::Object(params)));
        self.model = opened.model.clone();
        Ok(Value::Object(started))
    }

    /// `onAbort`: the connection closed the moment the turn is cancelled.
    fn watch_abort(&mut self) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        let mut abort = self.aborted.clone();
        self.abort_watch = Some(
            tokio::spawn(async move {
                if abort.wait_for(|a| *a).await.is_ok() {
                    connection.close();
                }
            })
            .abort_handle(),
        );
    }

    /// The next event of a turn that has started: `turn/start` sent on the first read after
    /// `thread.started`, then the notifications translated as they are asked for.
    async fn read(&mut self) -> Result<Option<Value>, RpcError> {
        let Some(connection) = self.connection.clone() else {
            return Ok(None);
        };
        if let Some((thread_id, params)) = self.turn_started.take() {
            if self.is_aborted() {
                return Err(RpcError::abort());
            }
            let answer = connection
                .request("turn/start", Some(params))
                .await
                .map_err(|e| self.abort_error(e))?;
            let Some(turn_id) = answer
                .get("turn")
                .and_then(|t| t.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                return Err(RpcError::plain("turn/start returned no turn id"));
            };
            self.live.begin(&connection, &thread_id, &turn_id);
            let configured: Vec<String> = self
                .client
                .options
                .config
                .as_ref()
                .and_then(|c| c.get("mcp_servers"))
                .and_then(Value::as_object)
                .map(|m| {
                    crate::attachments::js_keys(m)
                        .into_iter()
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            self.translator = Some(TurnTranslator::new(
                &thread_id,
                &turn_id,
                configured,
                self.model.clone(),
            ));
        }
        loop {
            if self.is_aborted() {
                return Err(RpcError::abort());
            }
            if let Some(event) = self.pending.pop_front() {
                return Ok(Some(event));
            }
            if self.done {
                return Ok(None);
            }
            let note = match self.queue.as_mut() {
                None => None,
                Some(queue) => {
                    let mut abort = self.aborted.clone();
                    tokio::select! {
                        note = queue.recv() => note,
                        _ = abort.wait_for(|a| *a) => return Err(RpcError::abort()),
                    }
                }
            };
            let Some(note) = note else {
                let exit: Exit = connection.exited().await;
                return Err(RpcError::exited(&exit));
            };
            let method = note
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let params = note.get("params").cloned().unwrap_or(Value::Null);
            let Some(translator) = self.translator.as_mut() else {
                return Ok(None);
            };
            let translation = translator.translate(&method, &params);
            if !translation.recognised
                && let Some(unmapped) = &self.client.options.on_unmapped
            {
                unmapped(note.clone());
            }
            // Before the turn's last events are handed out: a steer after this has no turn left.
            if translation.done {
                self.live.end();
                self.done = true;
            }
            self.pending.extend(translation.events);
        }
    }
}

/// The run scope a thread's options name.
pub fn scope_of(thread: &Map<String, Value>) -> Option<RunProcessScope> {
    let scope = thread.get("processScope").filter(|s| !s.is_null())?;
    Some(RunProcessScope {
        run_id: scope.get("runId")?.as_str()?.into(),
        memory_max_mb: scope.get("memoryMaxMb")?.as_f64()? as u64,
    })
}
