//! `CodexClient` (`providers/codexClient.ts`): a thread opened, resumed or forked on an
//! app-server, a turn run on it and translated, steered and interrupted, a thread sampled, and
//! the one app-server started ahead of its turn, which is the host's, process-wide, as it was
//! Node's.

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
const SHUTDOWN_GRACE_MS: u64 = 2_000;
const USAGE_SETTLE: Duration = Duration::from_millis(1_000);
const PREWARM_IDLE: Duration = Duration::from_millis(60_000);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What `CodexClientOptions` carries, as data; `afterTurn`, `configGuard` and
/// `onUnmappedNotification` are Node's, asked of it by the client's id.
pub struct ClientOptions {
    pub id: String,
    pub executable: Option<String>,
    pub config: Option<Map<String, Value>>,
    pub env: Option<Map<String, Value>>,
    pub per_turn_env: Vec<String>,
    pub shutdown_grace_ms: u64,
    pub kill_grace_ms: u64,
    pub config_guard: bool,
    pub after_turn: bool,
    pub node: NodeContext,
    pub fake: Option<Fake>,
}

impl ClientOptions {
    pub fn read(id: &str, options: &Value, node: NodeContext, fake: Option<Fake>) -> Self {
        Self {
            id: id.into(),
            executable: options
                .get("executablePath")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .map(str::to_string),
            config: options.get("config").and_then(Value::as_object).cloned(),
            env: options.get("env").and_then(Value::as_object).cloned(),
            per_turn_env: options
                .get("perTurnEnv")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            shutdown_grace_ms: options
                .get("shutdownGraceMs")
                .and_then(Value::as_u64)
                .unwrap_or(SHUTDOWN_GRACE_MS),
            kill_grace_ms: options
                .get("killGraceMs")
                .and_then(Value::as_u64)
                .unwrap_or(super::app_server::END_GRACE_MS),
            config_guard: options.get("configGuard").and_then(Value::as_bool) == Some(true),
            after_turn: options.get("afterTurn").and_then(Value::as_bool) == Some(true),
            node,
            fake,
        }
    }
}

/// One client, as Node's `rustCodexClient` made it.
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
    release: Option<(Arc<Link>, String)>,
    scope: Option<RunProcessScope>,
}

static WARM: Mutex<Option<Warm>> = Mutex::new(None);

fn after_turn(release: &Option<(Arc<Link>, String)>) {
    if let Some((link, client)) = release {
        link.send(json!({ "t": "codexAfterTurn", "client": client }));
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

fn scope_of(thread: &Map<String, Value>) -> Option<RunProcessScope> {
    let scope = thread.get("processScope").filter(|s| !s.is_null())?;
    Some(RunProcessScope {
        run_id: scope.get("runId")?.as_str()?.into(),
        memory_max_mb: scope.get("memoryMaxMb")?.as_f64()? as u64,
    })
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

/// Node's controls over one running turn: the target of a steer or an interrupt.
///
/// The TypeScript translated a notification only as its reader pulled the events before it, so
/// a turn was over for a steer or an interrupt only once the reader had asked past the events
/// before the one that ended it. The host translates as notifications come; it remembers how many
/// events came before the ending one (`done_first`), and a request says how many its reader has
/// had (`received`), which together say what the TypeScript would have said.
#[derive(Default)]
pub struct Live {
    target: Mutex<Option<(Arc<Connection>, String, String)>>,
    last_target: Mutex<Option<(Arc<Connection>, String, String)>>,
    emitted: std::sync::atomic::AtomicU64,
    done_first: Mutex<Option<u64>>,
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
        *lock(&self.last_target) = lock(&self.target).clone();
        self.begun.send_replace(true);
    }

    pub fn end(&self) {
        self.over.send_replace(true);
        *lock(&self.target) = None;
        self.usage_settled.send_modify(|n| *n += 1);
    }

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

    /// One more event passed on.
    fn emitted(&self) {
        self.emitted
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// The notification that ends the turn is being translated now.
    fn ending(&self) {
        let before = self.emitted.load(std::sync::atomic::Ordering::SeqCst);
        lock(&self.done_first).get_or_insert(before);
        self.end();
    }

    /// Whether the turn is over for a reader that has had `received` events.
    fn over_at(&self, received: Option<u64>) -> bool {
        if !*self.over.borrow() {
            return false;
        }
        !matches!((received, *lock(&self.done_first)), (Some(r), Some(first)) if r <= first)
    }

    async fn running(&self, received: Option<u64>) -> Option<(Arc<Connection>, String, String)> {
        let mut begun = self.begun.subscribe();
        let mut over = self.over.subscribe();
        tokio::select! {
            _ = begun.wait_for(|b| *b) => {}
            _ = over.wait_for(|o| *o) => {}
        }
        if self.over_at(received) {
            return None;
        }
        lock(&self.last_target).clone()
    }

    pub async fn interrupt(&self, received: Option<u64>) {
        let Some((connection, thread, turn)) = self.running(received).await else {
            return;
        };
        if lock(&self.usage_owed).contains(&turn) {
            let mut settled = self.usage_settled.subscribe();
            let seen = *settled.borrow();
            let _ = tokio::time::timeout(USAGE_SETTLE, settled.wait_for(|n| *n != seen)).await;
            if self.over_at(received) {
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

    pub async fn steer(&self, message: &str, received: Option<u64>) -> bool {
        let Some((connection, thread, turn)) = self.running(received).await else {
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

/// How a turn ended.
pub struct TurnEnd {
    pub error: Option<(RpcError, Vec<i64>)>,
}

impl Client {
    pub fn new(options: ClientOptions, link: Arc<Link>) -> Arc<Self> {
        Arc::new(Self { options, link })
    }

    fn after_turn(&self) {
        if self.options.after_turn {
            self.link
                .send(json!({ "t": "codexAfterTurn", "client": self.options.id }));
        }
    }

    fn release(&self) -> Option<(Arc<Link>, String)> {
        self.options
            .after_turn
            .then(|| (Arc::clone(&self.link), self.options.id.clone()))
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
        // The home is in use while the app-server runs in it (`holdCodexHome`), which Node's
        // sweep reads.
        if let Some(home) = home {
            self.link
                .send(json!({ "t": "codexHomeHeld", "home": home, "held": true }));
            let link = Arc::clone(&self.link);
            let watched = Arc::clone(&connection);
            tokio::spawn(async move {
                watched.exited().await;
                link.send(json!({ "t": "codexHomeHeld", "home": home, "held": false }));
            });
        }
        Ok(connection)
    }

    async fn ask_guard(&self, config: &Value) -> Result<Option<String>, RpcError> {
        let answer = self
            .link
            .ask(
                "codexConfigGuard",
                json!({ "client": self.options.id, "config": config }),
            )
            .await
            .map_err(RpcError::plain)?;
        Ok(answer.as_str().map(str::to_string))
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
        if self.options.config_guard {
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
            if let Some(problem) = self.ask_guard(&config).await? {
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
            release: self.release(),
            scope,
        });
    }

    /// `takeWarm`: the warm thread if it was started for exactly this turn and is still alive.
    async fn take_warm(
        &self,
        key: Option<&str>,
        aborted: &watch::Receiver<bool>,
        scope: Option<&RunProcessScope>,
    ) -> Result<Option<(Opened, Option<(Arc<Link>, String)>)>, RpcError> {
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

    /// `run`/`runTurn`: the turn opened (or adopted) and read to its end. `emit` passes each
    /// event on; `finished` resolves when Node's reader has read past the last of them, which
    /// is when the TypeScript's generator ran its `finally`.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_turn(
        self: &Arc<Self>,
        spec: TurnSpec,
        live: Arc<Live>,
        aborted: watch::Receiver<bool>,
        stop: watch::Receiver<bool>,
        ended: &std::sync::atomic::AtomicBool,
        emit: &(dyn Fn(Value) + Send + Sync),
        finished: impl std::future::Future<Output = ()> + Send,
    ) -> TurnEnd {
        let mut adopted_release: Option<(Arc<Link>, String)> = None;
        let outcome = self
            .run_inner(
                &spec,
                &live,
                &aborted,
                &stop,
                emit,
                &mut adopted_release,
                finished,
            )
            .await;
        live.end();
        self.turn_over(ended);
        after_turn(&adopted_release);
        TurnEnd {
            error: outcome.err(),
        }
    }

    /// A turn's `afterTurn`, once, however it ended — unread included.
    pub fn turn_over(&self, ended: &std::sync::atomic::AtomicBool) {
        if !ended.swap(true, std::sync::atomic::Ordering::SeqCst) {
            self.after_turn();
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_inner(
        self: &Arc<Self>,
        spec: &TurnSpec,
        live: &Arc<Live>,
        aborted: &watch::Receiver<bool>,
        stop: &watch::Receiver<bool>,
        emit: &(dyn Fn(Value) + Send + Sync),
        adopted_release: &mut Option<(Arc<Link>, String)>,
        finished: impl std::future::Future<Output = ()> + Send,
    ) -> Result<(), (RpcError, Vec<i64>)> {
        let is_aborted = || *aborted.borrow();
        if is_aborted() {
            finished.await;
            return Err((RpcError::abort(), Vec::new()));
        }
        if self.options.executable.is_none() {
            finished.await;
            return Err((RpcError::plain(CODEX_NOT_INSTALLED), Vec::new()));
        }
        let key = self.warm_key(
            spec.resume_id.as_deref(),
            &spec.thread,
            spec.warm_key.as_deref(),
        );
        let warm = match self
            .take_warm(key.as_deref(), aborted, scope_of(&spec.thread).as_ref())
            .await
        {
            Ok(warm) => warm,
            Err(error) => {
                finished.await;
                return Err((error, Vec::new()));
            }
        };
        let (opened, connection) = match warm {
            Some((opened, release)) => {
                *adopted_release = release;
                let connection = Arc::clone(&opened.connection);
                (Ok(opened), connection)
            }
            None => match self.connect(&spec.thread) {
                Err(error) => {
                    finished.await;
                    return Err((error, Vec::new()));
                }
                Ok(connection) => {
                    // The app-server starting and the thread opening: work nothing outside the
                    // host can see (`quiet`).
                    let _opening = crate::quiet::Busy::start();
                    let notes = lock(&connection.notifications)
                        .take()
                        .unwrap_or_else(|| mpsc::unbounded_channel().1);
                    let mut abort = aborted.clone();
                    let opening =
                        self.open_on(&connection, notes, spec.resume_id.as_deref(), &spec.thread);
                    let opened = tokio::select! {
                        opened = opening => opened,
                        _ = abort.wait_for(|a| *a) => { connection.close(); Err(RpcError::abort()) }
                    };
                    (
                        opened.map_err(|e| if is_aborted() { RpcError::abort() } else { e }),
                        connection,
                    )
                }
            },
        };
        let mut completed = false;
        let result = match opened {
            Err(error) => Err(error),
            Ok(opened) => {
                self.read_turn(opened, spec, live, aborted, stop, emit, &mut completed)
                    .await
            }
        };
        // Read past the last event, or let go: the connection is ended now, as the
        // TypeScript's `finally` ended it.
        finished.await;
        let _ending = crate::quiet::Busy::start();
        let ending = if completed {
            connection
                .shutdown(self.options.shutdown_grace_ms, self.options.kill_grace_ms)
                .await
        } else {
            connection.terminate(self.options.kill_grace_ms).await
        };
        match (result, ending) {
            (_, Err(survivors)) => Err(survivors),
            (Err(error), Ok(())) => Err((error, Vec::new())),
            (Ok(()), Ok(())) => Ok(()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn read_turn(
        &self,
        mut opened: Opened,
        spec: &TurnSpec,
        live: &Arc<Live>,
        aborted: &watch::Receiver<bool>,
        stop: &watch::Receiver<bool>,
        emit: &(dyn Fn(Value) + Send + Sync),
        completed: &mut bool,
    ) -> Result<(), RpcError> {
        let connection = Arc::clone(&opened.connection);
        let mut started = Map::new();
        started.insert("type".into(), json!("thread.started"));
        started.insert("thread_id".into(), json!(opened.thread_id));
        if let Some(model) = &opened.model {
            started.insert("model".into(), json!(model));
        }
        if let Some(fork) = &opened.fork {
            started.insert("fork".into(), fork.clone());
        }
        live.emitted();
        emit(Value::Object(started));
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
        let mut abort = aborted.clone();
        let started_turn = tokio::select! {
            answer = connection.request("turn/start", Some(Value::Object(params))) => answer,
            _ = abort.wait_for(|a| *a) => { connection.close(); return Err(RpcError::abort()); }
        };
        let started_turn = started_turn.map_err(|e| {
            if *aborted.borrow() {
                RpcError::abort()
            } else {
                e
            }
        })?;
        let Some(turn_id) = started_turn
            .get("turn")
            .and_then(|t| t.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return Err(RpcError::plain("turn/start returned no turn id"));
        };
        live.begin(&connection, &opened.thread_id, &turn_id);
        let configured: Vec<String> = self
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
        let mut translator = TurnTranslator::new(
            &opened.thread_id,
            &turn_id,
            configured,
            opened.model.clone(),
        );
        loop {
            if *aborted.borrow() {
                connection.close();
                return Err(RpcError::abort());
            }
            let mut abort = aborted.clone();
            let mut stopping = stop.clone();
            let note = tokio::select! {
                note = opened.notes.recv() => note,
                _ = abort.wait_for(|a| *a) => { connection.close(); return Err(RpcError::abort()); }
                // Let go of by its reader: ended without a word, as a returned generator is.
                _ = stopping.wait_for(|s| *s) => return Ok(()),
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
            live.observe(&method, &params);
            let translation = translator.translate(&method, &params);
            if !translation.recognised {
                self.link.send(json!({ "t": "codexUnmapped", "client": self.options.id, "notification": note }));
            }
            if translation.done {
                live.ending();
            }
            for event in translation.events {
                live.emitted();
                emit(event);
                if *aborted.borrow() {
                    connection.close();
                    return Err(RpcError::abort());
                }
                if *stop.borrow() {
                    return Ok(());
                }
            }
            if translation.done {
                *completed = true;
                return Ok(());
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
