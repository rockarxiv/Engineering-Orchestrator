//! One SDK query, as the adapter drives it: messages out, user messages and control requests in.
//!
//! Two ways to run one. **Local** is production: the Rust SDK in this process, handed the
//! options the bridge's translation makes of the TypeScript `Options` (so the CLI is spawned with
//! what `eo-claude-bridge` would spawn it with), its stdin closed as the TypeScript SDK closes it
//! (PROTOCOL.md of the bridge, `end_input`), and its exit worded as `claudeRustSdk.ts` words it.
//! **Remote** is the parity test's seam, `runQuery` (`ClaudeProviderOptions.runQuery`): the
//! options go to Node, where a proof's stand-in for the SDK plays its messages back.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use claude_agent_sdk_rs::{
    CancellationToken, ClaudeClient, ControlAnswer, ProcessExit, RawHookCallback, RawHookMatcher,
    SpawnOptions,
};
use futures::StreamExt;
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot, watch};

use super::processes::{ClaudeProcesses, spawn_failure};
use crate::link::Link;

const STDOUT_GRACE: Duration = Duration::from_secs(2);

/// What a query says.
#[derive(Debug, Clone)]
pub enum Item {
    Message(Value),
    /// The query failed, after the messages before it: what the TypeScript SDK would throw.
    Failed(String),
}

enum Input {
    Push(Value),
    /// The prompt stream ended (`None`), a string prompt's end (`Some(true)`) or `return()`
    /// (`Some(false)`), as the bridge's `end_input` reads them.
    End(Option<bool>),
}

/// The query's input and controls.
pub struct Control {
    input: mpsc::UnboundedSender<Input>,
    closed: AtomicBool,
    abort: CancellationToken,
    kind: Kind,
}

enum Kind {
    Local {
        controls: mpsc::UnboundedSender<(Value, oneshot::Sender<Result<(), String>>)>,
    },
    Remote {
        link: Arc<Link>,
        id: String,
    },
}

impl Control {
    /// Queues a message for the CLI; false once the input has ended.
    pub fn push(&self, message: Value) -> bool {
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        self.input.send(Input::Push(message)).is_ok()
    }

    /// The prompt stream ends (`turnInput().close()`).
    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            let _ = self.input.send(Input::End(None));
        }
    }

    /// `return()`: the CLI's stdin closed now, even while an earlier close waits.
    pub fn return_now(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.input.send(Input::End(Some(false)));
    }

    pub fn abort(&self) {
        self.abort.cancel();
        if let Kind::Remote { link, id } = &self.kind {
            link.send(json!({ "t": "queryAbort", "query": id }));
        }
    }

    pub fn aborted(&self) -> bool {
        self.abort.is_cancelled()
    }

    /// `query.interrupt()`.
    pub async fn interrupt(&self) -> Result<(), String> {
        match &self.kind {
            Kind::Local { controls } => {
                let (tx, rx) = oneshot::channel();
                controls
                    .send((json!({ "subtype": "interrupt" }), tx))
                    .map_err(|_| "Query closed before response received".to_string())?;
                rx.await
                    .unwrap_or_else(|_| Err("Query closed before response received".to_string()))
            }
            Kind::Remote { link, id } => link
                .ask("queryInterrupt", json!({ "query": id }))
                .await
                .map(|_| ()),
        }
    }
}

pub struct Opened {
    pub messages: mpsc::UnboundedReceiver<Item>,
    pub control: Arc<Control>,
}

/// One hook: what EO's `PreToolUse` answers, given the call.
pub type HookFn = Arc<
    dyn Fn(Value, Option<String>) -> futures::future::BoxFuture<'static, Result<Value, String>>
        + Send
        + Sync,
>;

/// The hooks a query registers, in the options' order, each with its matcher.
pub type Hooks = Vec<(Option<String>, HookFn)>;

/// Opens a query in this process on the Rust SDK.
///
/// `processes` is where a turn's CLI is spawned (EO-493); a side call, whose CLI the SDK spawns
/// itself in the TypeScript, passes its own.
pub fn open_local(
    options: &Map<String, Value>,
    hooks: Hooks,
    processes: Arc<ClaudeProcesses>,
    stderr_tail: bool,
) -> Opened {
    let (items_tx, items) = mpsc::unbounded_channel();
    let (input_tx, input_rx) = mpsc::unbounded_channel();
    let (controls_tx, controls_rx) = mpsc::unbounded_channel();
    let abort = CancellationToken::new();
    let control = Arc::new(Control {
        input: input_tx,
        closed: AtomicBool::new(false),
        abort: abort.clone(),
        kind: Kind::Local {
            controls: controls_tx,
        },
    });
    let options = options.clone();
    tokio::spawn(async move {
        let failure = run_local(
            options,
            hooks,
            processes.clone(),
            abort.clone(),
            &items_tx,
            input_rx,
            controls_rx,
        )
        .await;
        let failure = failure.map(|message| {
            if stderr_tail {
                super::processes::with_stderr(&message, &processes.stderr())
            } else {
                message
            }
        });
        if let Some(message) = failure {
            let _ = items_tx.send(Item::Failed(message));
        }
    });
    Opened {
        messages: items,
        control,
    }
}

/// The CLI's exit, as a spawner saw it.
struct Exits {
    tx: watch::Sender<Option<ProcessExit>>,
    spawn_error: Mutex<Option<String>>,
}

async fn run_local(
    options: Map<String, Value>,
    hooks: Hooks,
    processes: Arc<ClaudeProcesses>,
    abort: CancellationToken,
    items: &mpsc::UnboundedSender<Item>,
    mut input: mpsc::UnboundedReceiver<Input>,
    mut controls: mpsc::UnboundedReceiver<(Value, oneshot::Sender<Result<(), String>>)>,
) -> Option<String> {
    let env: HashMap<String, String> = super::options::env_of(&options).into_iter().collect();
    let sent: Map<String, Value> = options
        .iter()
        .filter(|(k, _)| k.as_str() != "env")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut sdk_options = match eo_claude_bridge::options::translate(&sent, env) {
        Ok(translated) => translated,
        Err(message) => return Some(message),
    };
    let hook_count = hooks.len();
    if !hooks.is_empty() {
        let matchers = hooks
            .into_iter()
            .map(|(matcher, hook)| {
                let callback: RawHookCallback =
                    Arc::new(move |input: Value, tool_use_id: Option<String>| {
                        hook(input, tool_use_id)
                    });
                RawHookMatcher {
                    matcher,
                    timeout: None,
                    hooks: vec![callback],
                }
            })
            .collect();
        sdk_options.raw_hooks = Some(vec![("PreToolUse".to_string(), matchers)]);
    }
    let (exit_tx, exit_rx) = watch::channel(None);
    let exits = Arc::new(Exits {
        tx: exit_tx,
        spawn_error: Mutex::new(None),
    });
    let spawner_exits = Arc::clone(&exits);
    let spawner_processes = Arc::clone(&processes);
    sdk_options.spawn_claude_code_process = Some(Arc::new(move |spawn: SpawnOptions| {
        let command = spawn.command.clone();
        match spawner_processes.spawn(spawn) {
            Ok(mut spawned) => {
                spawned.handle = Box::new(Reporting {
                    inner: spawned.handle,
                    exits: Arc::clone(&spawner_exits),
                });
                Ok(spawned)
            }
            Err(error) => {
                *spawner_exits
                    .spawn_error
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) =
                    Some(spawn_failure(&command, &error));
                Err(error)
            }
        }
    }));
    sdk_options.abort_controller = Some(abort.clone());

    let mut client = ClaudeClient::new(sdk_options);
    client.set_control_timeout(Duration::MAX);
    // The CLI starting and answering `initialize`: work nothing outside the host can see.
    let connecting = crate::quiet::Busy::start();
    let exited = |rx: &watch::Receiver<Option<ProcessExit>>| *rx.borrow();
    if let Err(error) = client.connect().await {
        if let Some(words) = exits
            .spawn_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return Some(words);
        }
        if abort.is_cancelled() {
            return Some("Operation aborted".into());
        }
        if let Some(exit) = exited(&exit_rx) {
            return exit_failure(exit, false);
        }
        return Some(error.to_string());
    }
    drop(connecting);
    let Ok(sender) = client.sender() else {
        return Some("The Claude Code process could not be spoken to.".into());
    };

    let (results_tx, results_rx) = watch::channel(0u64);
    let (ended_tx, ended_rx) = watch::channel(false);
    let mut stream = client.raw_message_stream();
    let pump_items = items.clone();
    let pump_abort = abort.clone();
    let mut pump = tokio::spawn(async move {
        while let Some(item) = stream.next().await {
            match item {
                Ok(message) => {
                    let is_result = message.get("type").and_then(Value::as_str) == Some("result");
                    let _ = pump_items.send(Item::Message(message));
                    if is_result {
                        results_tx.send_modify(|n| *n += 1);
                    }
                }
                Err(_) if pump_abort.is_cancelled() => {}
                Err(error) => eprintln!("eo-provider-host: {error}"),
            }
        }
        let _ = ended_tx.send(true);
    });

    // EO's input, in order: messages written, closes made as the TypeScript SDK makes them.
    let input_sender = sender.clone();
    let reader = tokio::spawn(async move {
        let mut closing: Option<tokio::task::JoinHandle<()>> = None;
        while let Some(line) = input.recv().await {
            match line {
                Input::Push(message) => {
                    let _ = input_sender.send_raw(&message).await;
                }
                Input::End(after_result) => {
                    if let Some(waiting) = closing.take() {
                        waiting.abort();
                    }
                    let wait = after_result.unwrap_or(hook_count > 0);
                    if !wait {
                        let _ = input_sender.end_input().await;
                        continue;
                    }
                    let mut results = results_rx.clone();
                    let mut ended = ended_rx.clone();
                    let closer = input_sender.clone();
                    closing = Some(tokio::spawn(async move {
                        tokio::select! {
                            _ = results.wait_for(|n| *n >= 1) => {}
                            _ = ended.wait_for(|e| *e) => {}
                        }
                        let _ = closer.end_input().await;
                    }));
                }
            }
        }
    });
    let control_sender = sender.clone();
    let controller = tokio::spawn(async move {
        while let Some((request, answer)) = controls.recv().await {
            let pending = control_sender.write_control_request(request).await;
            tokio::spawn(async move {
                let outcome = match pending {
                    Ok(pending) => match pending.answer().await {
                        Ok(ControlAnswer::Success(_)) => Ok(()),
                        Ok(ControlAnswer::Error(error)) => Err(error),
                        Err(_) => Err("Query closed before response received".to_string()),
                    },
                    Err(_) => Err("Query closed before response received".to_string()),
                };
                let _ = answer.send(outcome);
            });
        }
    });

    let mut exit_watch = exit_rx.clone();
    tokio::select! {
        _ = &mut pump => {}
        _ = async {
            let _ = exit_watch.wait_for(Option::is_some).await;
            tokio::time::sleep(STDOUT_GRACE).await;
        } => pump.abort(),
    }
    let mut exit_watch = exit_rx.clone();
    let exit = exit_watch
        .wait_for(Option::is_some)
        .await
        .ok()
        .and_then(|e| *e)
        .unwrap_or_default();
    reader.abort();
    controller.abort();
    let _ = client.disconnect().await;
    exit_failure(exit, abort.is_cancelled())
}

/// `claudeRustSdk.ts`'s `exitError`, without the stderr the adapter adds.
fn exit_failure(exit: ProcessExit, aborted: bool) -> Option<String> {
    if aborted {
        return Some("Operation aborted".into());
    }
    super::processes::exit_error(exit, "")
}

/// The SDK's handle, telling the query when the CLI exits.
struct Reporting {
    inner: Box<dyn claude_agent_sdk_rs::ProcessHandle>,
    exits: Arc<Exits>,
}

impl claude_agent_sdk_rs::ProcessHandle for Reporting {
    fn id(&self) -> Option<u32> {
        self.inner.id()
    }
    fn kill(&mut self, signal: claude_agent_sdk_rs::KillSignal) -> std::io::Result<()> {
        self.inner.kill(signal)
    }
    fn wait<'a, 'b>(
        &'a mut self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = std::io::Result<ProcessExit>> + Send + 'b>,
    >
    where
        'a: 'b,
        Self: 'b,
    {
        Box::pin(async move {
            let exit = self.inner.wait().await;
            if let Ok(exit) = &exit {
                let _ = self.exits.tx.send(Some(*exit));
            }
            exit
        })
    }
}

// ───────────────────────────── the remote seam ─────────────────────────────

/// The remote queries open, by id: where Node's messages for each go.
#[derive(Default)]
pub struct RemoteQueries {
    next: AtomicU64,
    open: Mutex<HashMap<String, RemoteQuery>>,
}

struct RemoteQuery {
    items: Option<mpsc::UnboundedSender<Item>>,
    hooks: Vec<HookFn>,
}

impl RemoteQueries {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, RemoteQuery>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens a query in Node (`runQuery`): `options` are what the TypeScript adapter would hand
    /// `sdk.query`, hooks named by their count, the spawn and the abort by a flag.
    pub fn open(
        self: &Arc<Self>,
        link: &Arc<Link>,
        provider: &str,
        turn: &str,
        options: &Map<String, Value>,
        hooks: Hooks,
    ) -> Opened {
        let id = format!("q{}", self.next.fetch_add(1, Ordering::SeqCst) + 1);
        let (items_tx, items) = mpsc::unbounded_channel();
        let (input_tx, mut input_rx) = mpsc::unbounded_channel::<Input>();
        let plan: Vec<Value> = hooks
            .iter()
            .map(|(m, _)| match m {
                Some(m) => json!({ "matcher": m, "callbacks": 1 }),
                None => json!({ "callbacks": 1 }),
            })
            .collect();
        self.lock().insert(
            id.clone(),
            RemoteQuery {
                items: Some(items_tx),
                hooks: hooks.into_iter().map(|(_, h)| h).collect(),
            },
        );
        let mut line = Map::new();
        line.insert("t".into(), json!("query"));
        line.insert("query".into(), json!(id));
        line.insert("provider".into(), json!(provider));
        line.insert("turn".into(), json!(turn));
        line.insert("options".into(), Value::Object(options.clone()));
        if !plan.is_empty() {
            line.insert("hooks".into(), json!({ "PreToolUse": plan }));
        }
        link.send(Value::Object(line));
        let forward = Arc::clone(link);
        let query = id.clone();
        tokio::spawn(async move {
            while let Some(line) = input_rx.recv().await {
                match line {
                    Input::Push(message) => forward
                        .send(json!({ "t": "queryInput", "query": query, "message": message })),
                    Input::End(None) => {
                        forward.send(json!({ "t": "queryInputEnd", "query": query }))
                    }
                    Input::End(Some(after)) => forward.send(
                        json!({ "t": "queryInputEnd", "query": query, "afterResult": after }),
                    ),
                }
            }
        });
        let control = Arc::new(Control {
            input: input_tx,
            closed: AtomicBool::new(false),
            abort: CancellationToken::new(),
            kind: Kind::Remote {
                link: Arc::clone(link),
                id,
            },
        });
        Opened {
            messages: items,
            control,
        }
    }

    /// A message the stand-in played.
    pub fn message(&self, id: &str, message: Value) {
        if let Some(items) = self.lock().get(id).and_then(|q| q.items.as_ref()) {
            let _ = items.send(Item::Message(message));
        }
    }

    /// The stand-in ended, or threw.
    pub fn end(&self, id: &str, error: Option<String>) {
        // The hooks stay: a proof may call them once the query is over, as it may the
        // TypeScript adapter's. Only the parity test opens remote queries.
        let items = self.lock().get_mut(id).and_then(|q| q.items.take());
        if let (Some(items), Some(error)) = (items, error) {
            let _ = items.send(Item::Failed(error));
        }
    }

    /// A proof called one of the query's hooks.
    pub fn hook(&self, id: &str, callback: usize) -> Option<HookFn> {
        self.lock()
            .get(id)
            .and_then(|q| q.hooks.get(callback).cloned())
    }
}
