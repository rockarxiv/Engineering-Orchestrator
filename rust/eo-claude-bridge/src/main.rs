//! `eo-claude-bridge`: one Claude Agent SDK query on the Rust SDK (`rust/claude-agent-sdk`),
//! served to EO's TypeScript adapter over stdio. `PROTOCOL.md` is the contract.
//!
//! The bridge reads `start`, starts the CLI through the Rust SDK and completes its `initialize`
//! handshake, then relays: EO's user messages, control requests and hook answers to the CLI,
//! and the CLI's messages, hook calls and control answers back, each as the JSON value it was.
//! When the CLI's output ends it reports the CLI's exit and exits 0.

use eo_claude_bridge::{options, process};

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claude_agent_sdk_rs::{
    CancellationToken, ClaudeClient, ClaudeSender, ControlAnswer, ProcessExit, RawHookCallback,
    RawHookMatcher, RawHooks,
};
use futures::StreamExt;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use eo_claude_bridge::options::HookPlan;

/// How long the bridge waits, after the CLI exited, for its stdout to end.
const STDOUT_GRACE: Duration = Duration::from_secs(2);
/// How long the bridge waits, after the CLI exited, for the last of its stderr.
const STDERR_GRACE: Duration = Duration::from_secs(2);
/// How long the bridge waits, after the CLI's output ended, for control answers in flight.
const CONTROL_GRACE: Duration = Duration::from_secs(2);
/// What the TypeScript SDK rejects a control request with once the query has closed.
const QUERY_CLOSED: &str = "Query closed before response received";

/// Lines for the bridge's stdout, written in the order sent.
enum Out {
    Line(Value),
    Flush(oneshot::Sender<()>),
}

#[derive(Clone)]
struct Writer(mpsc::UnboundedSender<Out>);

impl Writer {
    fn send(&self, line: Value) {
        let _ = self.0.send(Out::Line(line));
    }

    async fn flush(&self) {
        let (tx, rx) = oneshot::channel();
        if self.0.send(Out::Flush(tx)).is_ok() {
            let _ = rx.await;
        }
    }
}

fn start_writer() -> Writer {
    let (tx, mut rx) = mpsc::unbounded_channel::<Out>();
    tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(item) = rx.recv().await {
            match item {
                Out::Line(line) => {
                    let mut text = line.to_string();
                    text.push('\n');
                    if stdout.write_all(text.as_bytes()).await.is_err() {
                        continue;
                    }
                    let _ = stdout.flush().await;
                }
                Out::Flush(done) => {
                    let _ = stdout.flush().await;
                    let _ = done.send(());
                }
            }
        }
    });
    Writer(tx)
}

/// A line on the bridge's stderr, marked as the bridge's own.
fn diagnose(message: impl std::fmt::Display) {
    eprintln!("eo-claude-bridge: {message}");
}

/// The hooks EO answers: each call goes out as a `hook` line and waits for its `hook_result`.
///
/// The lines go through the message pump rather than straight out, so a hook call follows every
/// message the CLI wrote before it, in the order the CLI wrote them.
struct Hooks {
    lines: mpsc::UnboundedSender<Value>,
    next: AtomicU64,
    pending: Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>,
}

impl Hooks {
    fn callback(self: &Arc<Self>, number: usize) -> RawHookCallback {
        let hooks = Arc::clone(self);
        Arc::new(move |input: Value, tool_use_id: Option<String>| {
            let hooks = Arc::clone(&hooks);
            Box::pin(async move {
                let id = format!("h{}", hooks.next.fetch_add(1, Ordering::SeqCst) + 1);
                let (tx, rx) = oneshot::channel();
                hooks.lock().insert(id.clone(), tx);
                let _ = hooks.lines.send(json!({
                    "type": "hook",
                    "id": id,
                    "callback": number,
                    "input": input,
                    "toolUseId": tool_use_id,
                }));
                rx.await.unwrap_or_else(|_| {
                    Err("The hook was not answered: EO closed the bridge's input".to_string())
                })
            })
        })
    }

    fn lock(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<Result<Value, String>>>> {
        self.pending.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn answer(&self, id: &str, outcome: Result<Value, String>) {
        match self.lock().remove(id) {
            Some(waiter) => {
                let _ = waiter.send(outcome);
            }
            None => diagnose(format!("hook_result for {id:?}, which is not waiting")),
        }
    }

    /// Fail every hook still waiting (EO can no longer answer).
    fn abandon(&self) {
        self.lock().clear();
    }

    /// The raw hooks to register, numbered in plan order, and how many functions there are.
    fn register(self: &Arc<Self>, plan: HookPlan) -> (RawHooks, usize) {
        let mut number = 0usize;
        let hooks = plan
            .into_iter()
            .map(|(event, matchers)| {
                let matchers = matchers
                    .into_iter()
                    .map(|matcher| RawHookMatcher {
                        matcher: matcher.matcher,
                        timeout: matcher.timeout,
                        hooks: (0..matcher.callbacks)
                            .map(|_| {
                                let callback = self.callback(number);
                                number += 1;
                                callback
                            })
                            .collect(),
                    })
                    .collect();
                (event, matchers)
            })
            .collect();
        (hooks, number)
    }
}

fn exit_line(exit: ProcessExit) -> Value {
    json!({
        "type": "exit",
        "code": exit.code,
        "signal": exit.signal.map(process::signal_name),
    })
}

#[tokio::main]
async fn main() {
    let out = start_writer();
    let abort = CancellationToken::new();
    tokio::spawn(abort_on_signal(abort.clone()));
    let code = run(&out, abort).await;
    out.flush().await;
    std::process::exit(code);
}

/// EO aborts a query by ending the bridge (SIGTERM, or Ctrl-C on Windows). The first such
/// signal ends the CLI as the TypeScript SDK's `abortController` does (the Rust SDK's abort:
/// stdin closed, then SIGTERM after 2 s, then SIGKILL after 5 s more), and the bridge reports
/// the exit as usual; a second ends the bridge at once.
async fn abort_on_signal(abort: CancellationToken) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut term), Ok(mut int)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) else {
            return;
        };
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
        abort.cancel();
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
        std::process::exit(143);
    }
    #[cfg(not(unix))]
    {
        if tokio::signal::ctrl_c().await.is_ok() {
            abort.cancel();
        }
        if tokio::signal::ctrl_c().await.is_ok() {
            std::process::exit(1);
        }
    }
}

/// The bridge's environment, which is the query's (PROTOCOL.md, "The process").
fn own_environment() -> HashMap<String, String> {
    std::env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

async fn run(out: &Writer, abort: CancellationToken) -> i32 {
    let mut stdin = BufReader::new(tokio::io::stdin()).lines();

    // `start`, exactly once, first.
    let start = loop {
        match stdin.next_line().await {
            Ok(Some(line)) if line.trim().is_empty() => continue,
            Ok(Some(line)) => break line,
            Ok(None) => return 0,
            Err(e) => {
                out.send(json!({"type": "error", "message": format!("Could not read the bridge's input: {e}")}));
                return 1;
            }
        }
    };
    let fail = |message: String| {
        out.send(json!({"type": "error", "message": message}));
        1
    };
    let start: Map<String, Value> = match serde_json::from_str::<Value>(&start) {
        Ok(Value::Object(start)) if start.get("type").and_then(Value::as_str) == Some("start") => {
            start
        }
        _ => return fail("The bridge's first line must be a start object".to_string()),
    };
    if let Some(key) = start
        .keys()
        .find(|k| !["type", "options", "hooks"].contains(&k.as_str()))
    {
        return fail(format!(
            "start: the bridge does not translate the key {key:?}"
        ));
    }
    let empty = Map::new();
    let sdk_options = match start.get("options") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(options)) => options,
        Some(_) => return fail("start: options must be an object".to_string()),
    };
    let mut sdk_options = match options::translate(sdk_options, own_environment()) {
        Ok(options) => options,
        Err(message) => return fail(message),
    };
    let plan = match options::hook_plan(start.get("hooks")) {
        Ok(plan) => plan,
        Err(message) => return fail(message),
    };

    let (hook_lines_tx, mut hook_lines) = mpsc::unbounded_channel::<Value>();
    let hooks = Arc::new(Hooks {
        lines: hook_lines_tx,
        next: AtomicU64::new(0),
        pending: Mutex::new(HashMap::new()),
    });
    let mut hook_functions = 0usize;
    if let Some(plan) = plan {
        let (raw, count) = hooks.register(plan);
        sdk_options.raw_hooks = Some(raw);
        hook_functions = count;
    }
    let cli = process::Cli::new();
    sdk_options.spawn_claude_code_process = Some(cli.spawner());
    sdk_options.abort_controller = Some(abort.clone());

    let mut client = ClaudeClient::new(sdk_options);
    // The TypeScript SDK puts no time limit on a control request.
    client.set_control_timeout(Duration::MAX);
    if let Err(e) = client.connect().await {
        if let Some(words) = cli.spawn_error() {
            return fail(words);
        }
        if let Some(exit) = cli.exited() {
            // It ended before it answered `initialize`: report it as the TypeScript SDK would
            // see it, as the process exiting.
            let _ = tokio::time::timeout(STDERR_GRACE, cli.stderr_copied()).await;
            out.send(exit_line(exit));
            return 0;
        }
        return fail(e.to_string());
    }
    let sender = match client.sender() {
        Ok(sender) => sender,
        Err(e) => return fail(e.to_string()),
    };
    out.send(json!({
        "type": "initialized",
        "response": sender.initialization_result().unwrap_or_else(|| json!({})),
    }));

    // The CLI's messages, as they come. `results` counts `result` messages; `ended` is set when
    // the CLI's output ends.
    let (results_tx, results_rx) = watch::channel(0u64);
    let (ended_tx, ended_rx) = watch::channel(false);
    let pump = {
        let out = out.clone();
        let mut stream = client.raw_message_stream();
        tokio::spawn(async move {
            loop {
                // Messages first: those the CLI wrote before a hook call are already waiting.
                tokio::select! {
                    biased;
                    item = stream.next() => match item {
                        Some(Ok(message)) => {
                            let is_result =
                                message.get("type").and_then(Value::as_str) == Some("result");
                            out.send(json!({"type": "message", "message": message}));
                            if is_result {
                                results_tx.send_modify(|n| *n += 1);
                            }
                        }
                        // An abort is EO's own doing; the SDK's word for it is not news.
                        Some(Err(_)) if abort.is_cancelled() => {}
                        Some(Err(e)) => diagnose(e),
                        None => break,
                    },
                    Some(line) = hook_lines.recv() => out.send(line),
                }
            }
            let _ = ended_tx.send(true);
        })
    };

    let (controls_tx, mut controls_rx) = mpsc::unbounded_channel::<JoinHandle<()>>();
    let input = Input {
        out: out.clone(),
        sender: sender.clone(),
        hooks: Arc::clone(&hooks),
        hook_functions,
        results: results_rx,
        ended: ended_rx,
        controls: controls_tx,
        closing: None,
    };
    let reader = tokio::spawn(input.run(stdin));

    // The CLI's output ends when it exits, unless something it started still holds its stdout:
    // then the exit decides, after a moment for the last lines.
    let mut pump = pump;
    tokio::select! {
        _ = &mut pump => {}
        _ = async {
            cli.exit().await;
            tokio::time::sleep(STDOUT_GRACE).await;
        } => pump.abort(),
    }
    let exit = cli.exit().await;
    reader.abort();
    hooks.abandon();
    while let Ok(control) = controls_rx.try_recv() {
        let _ = tokio::time::timeout(CONTROL_GRACE, control).await;
    }
    let _ = client.disconnect().await;
    let _ = tokio::time::timeout(STDERR_GRACE, cli.stderr_copied()).await;
    out.send(exit_line(exit));
    0
}

/// What reads EO's lines after `start`.
struct Input {
    out: Writer,
    sender: ClaudeSender,
    hooks: Arc<Hooks>,
    hook_functions: usize,
    results: watch::Receiver<u64>,
    ended: watch::Receiver<bool>,
    controls: mpsc::UnboundedSender<JoinHandle<()>>,
    /// A close of the CLI's stdin waiting for the first result.
    closing: Option<JoinHandle<()>>,
}

impl Input {
    async fn run(mut self, mut stdin: tokio::io::Lines<BufReader<tokio::io::Stdin>>) {
        loop {
            let line = match stdin.next_line().await {
                Ok(Some(line)) => line,
                Ok(None) | Err(_) => break,
            };
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(&line) {
                Ok(Value::Object(line)) => self.handle(line).await,
                _ => diagnose(format!(
                    "ignored a line that is not a JSON object: {}",
                    line.chars().take(200).collect::<String>()
                )),
            }
        }
        // EO closed the bridge's stdin: close the CLI's now. Nothing can answer a hook any more.
        if let Some(closing) = self.closing.take() {
            closing.abort();
        }
        self.hooks.abandon();
        let _ = self.sender.end_input().await;
    }

    async fn handle(&mut self, mut line: Map<String, Value>) {
        let kind = line
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let id = || line.get("id").and_then(Value::as_str).map(str::to_string);
        match kind.as_str() {
            "user" => match line.remove("message") {
                Some(message) => {
                    if let Err(e) = self.sender.send_raw(&message).await {
                        diagnose(format!("could not send a user message: {e}"));
                    }
                }
                None => diagnose("a user line without a message"),
            },
            "end_input" => {
                let after_result = line.get("afterResult").and_then(Value::as_bool);
                self.end_input(after_result).await;
            }
            "control" => {
                let (Some(id), Some(request)) = (id(), line.remove("request")) else {
                    return diagnose("a control line needs an id and a request");
                };
                // Written now, so it keeps its place among EO's lines; answered when it comes.
                let pending = self.sender.write_control_request(request).await;
                let out = self.out.clone();
                let task = tokio::spawn(async move {
                    let answer = match pending {
                        Ok(pending) => pending.answer().await,
                        Err(e) => Err(e),
                    };
                    out.send(match answer {
                        Ok(ControlAnswer::Success(Some(response))) => {
                            json!({"type": "control_result", "id": id, "response": response})
                        }
                        Ok(ControlAnswer::Success(None)) => {
                            json!({"type": "control_result", "id": id})
                        }
                        Ok(ControlAnswer::Error(error)) => {
                            json!({"type": "control_result", "id": id, "error": error})
                        }
                        Err(_) => {
                            json!({"type": "control_result", "id": id, "error": QUERY_CLOSED})
                        }
                    });
                });
                let _ = self.controls.send(task);
            }
            "hook_result" => {
                let Some(id) = id() else {
                    return diagnose("a hook_result line needs an id");
                };
                let outcome = match (line.remove("output"), line.remove("error")) {
                    (_, Some(Value::String(error))) => Err(error),
                    (_, Some(error)) => Err(error.to_string()),
                    (Some(output), None) => Ok(output),
                    (None, None) => Ok(json!({})),
                };
                self.hooks.answer(&id, outcome);
            }
            other => diagnose(format!("ignored a line of type {other:?}")),
        }
    }

    /// Close the CLI's stdin as the TypeScript SDK does (PROTOCOL.md, `end_input`):
    /// `afterResult: true` (a string prompt) once the first `result` has arrived;
    /// `afterResult: false` (`return()`) now; without it (the prompt stream ended) now, or,
    /// while hooks are registered, once the first `result` has arrived, so the CLI can still
    /// ask for them. A close already waiting is replaced.
    async fn end_input(&mut self, after_result: Option<bool>) {
        if let Some(closing) = self.closing.take() {
            closing.abort();
        }
        let sender = self.sender.clone();
        let wait = after_result.unwrap_or(self.hook_functions > 0);
        if !wait {
            // Closed before the next line is read, as the TypeScript SDK closes it in order.
            let _ = sender.end_input().await;
            return;
        }
        let mut results = self.results.clone();
        let mut ended = self.ended.clone();
        self.closing = Some(tokio::spawn(async move {
            tokio::select! {
                _ = results.wait_for(|n| *n >= 1) => {}
                _ = ended.wait_for(|e| *e) => {}
            }
            let _ = sender.end_input().await;
        }));
    }
}
