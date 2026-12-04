//! `providers/codexAppServer.ts`: one `codex app-server --stdio` process and its JSON-RPC — the
//! requests EO makes, the notifications it hears, the server requests it refuses — started as a
//! process tree of its own (inside the run's scope where there is one) and ended with it.

use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eo_process::run_scope::RunProcessScope;
use eo_process::{
    ChildProcess, EndableProcess, ProcessTree, ProcessTreeOptions, Signal, TREE_MARKER_VARIABLE,
    launch_tree,
};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};

use crate::link::Link;

const STDERR_LIMIT: usize = 4_000;
const EXIT_DRAIN: Duration = Duration::from_millis(250);
/// `END_PROCESS_GRACE_MS`.
pub const END_GRACE_MS: u64 = 5_000;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How the app-server exited.
#[derive(Debug, Clone, PartialEq)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<String>,
    pub stderr: String,
}

/// Why a request failed, as the TypeScript's errors say it: each carries its `name`.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub name: String,
    pub message: String,
    pub code: Option<i64>,
}

impl RpcError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            name: "Error".into(),
            message: message.into(),
            code: None,
        }
    }

    pub fn exited(exit: &Exit) -> Self {
        let detail = match &exit.signal {
            Some(signal) => format!("signal {signal}"),
            None => format!("code {}", exit.code.unwrap_or(1)),
        };
        let stderr = crate::text::js_trim(&exit.stderr);
        let tail = if stderr.is_empty() {
            String::new()
        } else {
            format!(": {stderr}")
        };
        Self {
            name: "AppServerExitedError".into(),
            message: format!("Codex app-server exited with {detail}{tail}"),
            code: None,
        }
    }

    pub fn abort() -> Self {
        Self {
            name: "AbortError".into(),
            message: "The operation was aborted".into(),
            code: None,
        }
    }

    pub fn turn_not_ended(pids: &[i64]) -> Self {
        let who = if pids.is_empty() {
            String::new()
        } else {
            format!(
                " (pid {})",
                pids.iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        Self {
            name: "TurnNotEndedError".into(),
            message: format!(
                "The \"codex\" turn EO stopped reading did not exit{who}, even after SIGKILL."
            ),
            code: Some(i64::MIN),
        }
    }

    /// What crosses the link, which Node makes the same error of.
    pub fn to_json(&self, pids: &[i64]) -> Value {
        if self.name == "TurnNotEndedError" {
            return json!({ "kind": "turn_not_ended", "provider": "codex", "pids": pids });
        }
        json!({ "kind": "error", "name": self.name, "message": self.message })
    }
}

/// The parity test's stand-in for the app-server (`testing/fakeCodexAppServer.ts`): what is
/// spawned in the CLI's place, and where what was launched and sent is reported.
#[derive(Debug, Clone)]
pub struct Fake {
    pub node: String,
    pub program: String,
    pub scenario: String,
    pub client: String,
    pub unkillable: bool,
}

/// A process the parity test's stand-in cannot be signalled through.
struct Unkillable(Arc<ChildProcess>);

impl EndableProcess for Unkillable {
    fn pid(&self) -> Option<u32> {
        self.0.pid()
    }
    fn has_exited(&self) -> bool {
        self.0.has_exited()
    }
    fn kill(&self, _signal: Signal) -> bool {
        true
    }
    fn exit_watch(&self) -> watch::Receiver<bool> {
        self.0.exit_watch()
    }
}

enum Out {
    Line(String),
    Close(oneshot::Sender<()>),
}

type Pending = (String, oneshot::Sender<Result<Value, RpcError>>);

/// One launch, as `AppServerLaunch` describes it.
pub struct Launch<'a> {
    pub executable: &'a str,
    pub args: Vec<String>,
    /// The whole environment (`launch.env ?? process.env`).
    pub env: Map<String, Value>,
    pub cwd: &'a str,
    pub scope: Option<RunProcessScope>,
    pub fake: Option<&'a Fake>,
}

pub struct Connection {
    pub pid: Option<u32>,
    out: mpsc::UnboundedSender<Out>,
    tree: Arc<ProcessTree>,
    pending: Mutex<HashMap<u64, Pending>>,
    next: AtomicU64,
    failure: Mutex<Option<RpcError>>,
    exit: watch::Receiver<Option<Exit>>,
    /// What the app-server says: notifications, in order, and nothing once it has gone.
    pub notifications: Mutex<Option<mpsc::UnboundedReceiver<Value>>>,
}

impl Connection {
    /// `new AppServerConnection(launch)`: spawned now; its lines read from now on.
    pub fn start(launch: Launch<'_>, link: &Arc<Link>) -> Arc<Self> {
        let mut args = vec!["app-server".to_string(), "--stdio".to_string()];
        args.extend(launch.args);
        let marker = ProcessTree::new_marker();
        let mut env = launch.env.clone();
        env.insert(TREE_MARKER_VARIABLE.into(), json!(marker));
        let env_strings: HashMap<String, String> = env
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
            .collect();
        let os_env: eo_process::Env = env_strings
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect();
        let os_args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let mut contained = launch_tree(
            &format!("eo-tree-{marker}"),
            launch.executable.as_ref(),
            &os_args,
            Some(&os_env),
            None,
            launch.scope.as_ref(),
        );
        // What the TypeScript's spawn seam is handed: the contained command in a scope, the
        // executable itself otherwise; the stand-in runs in its place either way.
        let (command, command_args): (String, Vec<String>) =
            match (&launch.fake, launch.scope.is_some()) {
                (Some(_), true) => (
                    contained.command.to_string_lossy().into_owned(),
                    contained
                        .args
                        .iter()
                        .map(|a| a.to_string_lossy().into_owned())
                        .collect(),
                ),
                (Some(_), false) => (launch.executable.to_string(), args.clone()),
                (None, _) => (
                    contained.command.to_string_lossy().into_owned(),
                    contained
                        .args
                        .iter()
                        .map(|a| a.to_string_lossy().into_owned())
                        .collect(),
                ),
            };
        let mut spawning = match &launch.fake {
            Some(fake) => {
                let mut c = tokio::process::Command::new(&fake.node);
                c.arg(&fake.program).arg(&fake.scenario).args(&command_args);
                c
            }
            None => {
                let mut c = tokio::process::Command::new(&command);
                c.args(&command_args);
                c
            }
        };
        spawning
            .env_clear()
            .envs(&env_strings)
            .current_dir(launch.cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        eo_process::sys::hide_window(&mut spawning);
        let (exit_tx, exit) = watch::channel(None);
        let (out, mut out_rx) = mpsc::unbounded_channel::<Out>();
        let (notes_tx, notes) = mpsc::unbounded_channel();
        let mut spawn_failure: Option<String> = None;
        let spawned = spawning.spawn();
        let (process, pid, stdin, stdout, stderr) = match spawned {
            Ok(mut child) => {
                let pid = child.id();
                let stdin = child.stdin.take();
                let stdout = child.stdout.take();
                let stderr = child.stderr.take();
                (ChildProcess::new(child), pid, stdin, stdout, stderr)
            }
            Err(error) => {
                // Node's own words for a spawn that failed, which is the connection's failure.
                let words = format!("spawn {command} {}", eo_process::sys::error_code(&error));
                let _ = exit_tx.send(Some(Exit {
                    code: None,
                    signal: None,
                    stderr: words.clone(),
                }));
                spawn_failure = Some(words);
                (ChildProcess::not_started(), None, None, None, None)
            }
        };
        if let Some(fake) = &launch.fake {
            link.send(json!({ "t": "appServerLaunch", "client": fake.client, "command": command, "args": command_args, "env": env, "pid": pid }));
        }
        let root: Arc<dyn EndableProcess> = if launch.fake.as_ref().is_some_and(|f| f.unkillable) {
            Arc::new(Unkillable(Arc::clone(&process)))
        } else {
            process.clone()
        };
        let tree = ProcessTree::new(
            root,
            &marker,
            ProcessTreeOptions {
                containment: Some(contained.adopt(pid)),
                ..ProcessTreeOptions::default()
            },
        );
        let connection = Arc::new(Self {
            pid,
            out,
            tree,
            pending: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
            failure: Mutex::new(None),
            exit,
            notifications: Mutex::new(Some(notes)),
        });
        if let Some(words) = spawn_failure {
            connection.fail(RpcError::plain(words));
        }
        // The writer: lines in the order they were written, then stdin's close.
        let sent_link = launch
            .fake
            .as_ref()
            .map(|f| (Arc::clone(link), f.client.clone()));
        tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(item) = out_rx.recv().await {
                match item {
                    Out::Line(line) => {
                        if let Some((link, client)) = &sent_link {
                            link.send(
                                json!({ "t": "appServerSent", "client": client, "line": line }),
                            );
                        }
                        if let Some(writer) = stdin.as_mut() {
                            let _ = writer.write_all(format!("{line}\n").as_bytes()).await;
                            let _ = writer.flush().await;
                        }
                    }
                    Out::Close(done) => {
                        if let Some(mut writer) = stdin.take() {
                            let _ = writer.shutdown().await;
                        }
                        let _ = done.send(());
                    }
                }
            }
        });
        let stderr_text = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = stderr {
            let kept = Arc::clone(&stderr_text);
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 4096];
                while let Ok(n) = stderr.read(&mut buffer).await {
                    if n == 0 {
                        break;
                    }
                    let mut text = lock(&kept);
                    if crate::text::js_len(&text) < STDERR_LIMIT {
                        text.push_str(&String::from_utf8_lossy(&buffer[..n]));
                    }
                }
            });
        }
        let (ended_tx, ended_rx) = watch::channel(false);
        if let Some(stdout) = stdout {
            let reading = Arc::clone(&connection);
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    reading.receive(&line, &notes_tx);
                }
                drop(notes_tx);
                let _ = ended_tx.send(true);
            });
        }
        if pid.is_some() {
            let watching = Arc::clone(&connection);
            let mut gone = process.exit_watch();
            tokio::spawn(async move {
                let _ = gone.wait_for(|g| *g).await;
                let mut ended = ended_rx;
                let _ = tokio::time::timeout(EXIT_DRAIN, ended.wait_for(|e| *e)).await;
                let status = process.status();
                let exit = Exit {
                    code: status.as_ref().and_then(|s| s.code),
                    signal: status.and_then(|s| s.signal),
                    stderr: lock(&stderr_text).clone(),
                };
                watching.fail(RpcError::exited(&exit));
                let _ = exit_tx.send(Some(exit));
            });
        }
        connection
    }

    /// The exit, once it has happened.
    pub fn exited_now(&self) -> Option<Exit> {
        self.exit.borrow().clone()
    }

    pub async fn exited(&self) -> Exit {
        let mut exit = self.exit.clone();
        exit.wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|e| e.clone())
            .unwrap_or(Exit {
                code: None,
                signal: None,
                stderr: String::new(),
            })
    }

    fn fail(&self, error: RpcError) {
        let failure = {
            let mut failure = lock(&self.failure);
            failure.get_or_insert(error).clone()
        };
        for (_, (_, waiter)) in lock(&self.pending).drain() {
            let _ = waiter.send(Err(failure.clone()));
        }
    }

    fn write(&self, message: &Value) {
        let _ = self.out.send(Out::Line(message.to_string()));
    }

    pub async fn request(&self, method: &str, params: Option<Value>) -> Result<Value, RpcError> {
        if let Some(failure) = lock(&self.failure).clone() {
            return Err(failure);
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id, (method.to_string(), tx));
        let mut message = Map::new();
        message.insert("id".into(), json!(id));
        message.insert("method".into(), json!(method));
        if let Some(params) = params {
            message.insert("params".into(), params);
        }
        self.write(&Value::Object(message));
        rx.await
            .unwrap_or_else(|_| Err(RpcError::plain("Codex app-server connection closed")))
    }

    pub fn notify(&self, method: &str) {
        if lock(&self.failure).is_some() {
            return;
        }
        self.write(&json!({ "method": method }));
    }

    pub async fn initialize(&self, capabilities: Value) -> Result<Value, RpcError> {
        let result = self.request("initialize", Some(json!({ "clientInfo": { "name": "eo", "title": "EO", "version": "0.0.0" }, "capabilities": capabilities }))).await?;
        self.notify("initialized");
        Ok(result)
    }

    async fn close_stdin(&self) {
        let (tx, rx) = oneshot::channel();
        if self.out.send(Out::Close(tx)).is_ok() {
            let _ = rx.await;
        }
    }

    /// `close`: ended in the background, a survivor said on stderr.
    pub fn close(self: &Arc<Self>) {
        let connection = Arc::clone(self);
        // Its going is work nothing outside the host can see (`quiet`).
        let busy = crate::quiet::Busy::start();
        tokio::spawn(async move {
            let _busy = busy;
            if let Err(error) = connection.terminate(END_GRACE_MS).await {
                eprintln!(
                    "[codex] the app-server did not exit: TurnNotEndedError: {}",
                    error.0.message
                );
            }
        });
    }

    /// `terminate`: its stdin closed and its tree ended; the survivors as `TurnNotEndedError`.
    pub async fn terminate(&self, grace_ms: u64) -> Result<(), (RpcError, Vec<i64>)> {
        self.fail(RpcError::plain("Codex app-server connection closed"));
        self.tree.refresh().await;
        self.close_stdin().await;
        let survivors = self.tree.end(Duration::from_millis(grace_ms)).await;
        if survivors.is_empty() {
            Ok(())
        } else {
            Err((RpcError::turn_not_ended(&survivors), survivors))
        }
    }

    /// `shutdown`: let it exit on its own within the grace, then `terminate`.
    pub async fn shutdown(
        &self,
        grace_ms: u64,
        kill_grace_ms: u64,
    ) -> Result<(), (RpcError, Vec<i64>)> {
        if self.exited_now().is_none() {
            self.tree.refresh().await;
            self.fail(RpcError::plain("Codex app-server connection closed"));
            self.close_stdin().await;
            let _ = tokio::time::timeout(Duration::from_millis(grace_ms), self.exited()).await;
        }
        self.terminate(kill_grace_ms).await
    }

    fn receive(&self, line: &str, notes: &mpsc::UnboundedSender<Value>) {
        if crate::text::js_trim(line).is_empty() {
            return;
        }
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            self.fail(RpcError::plain("app-server returned invalid JSON"));
            return;
        };
        let Some(record) = message.as_object() else {
            return;
        };
        if let Some(method) = record.get("method").and_then(Value::as_str) {
            if record.get("id").is_some_and(|id| !id.is_null()) {
                eprintln!(
                    "[codex] the app-server asked EO for \"{method}\", which EO does not answer; refused."
                );
                self.write(&json!({ "id": record["id"], "error": { "code": -32601, "message": format!("EO does not handle {method}") } }));
                return;
            }
            let _ = notes.send(json!({ "method": method, "params": record.get("params").cloned().unwrap_or(Value::Null) }));
            return;
        }
        let Some(id) = record.get("id").and_then(Value::as_u64) else {
            return;
        };
        let Some((method, waiter)) = lock(&self.pending).remove(&id) else {
            return;
        };
        if let Some(error) = record.get("error").filter(|e| !e.is_null()) {
            let text = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("request failed");
            let code = error.get("code").and_then(Value::as_i64);
            let tail = code.map(|c| format!(" (code {c})")).unwrap_or_default();
            let _ = waiter.send(Err(RpcError {
                name: "AppServerRequestError".into(),
                message: format!("{method} failed: {text}{tail}"),
                code,
            }));
            return;
        }
        let _ = waiter.send(Ok(record.get("result").cloned().unwrap_or(Value::Null)));
    }

    /// Whether its process is gone without its exit having been heard (`goneUnreported`).
    pub fn gone_unreported(&self) -> bool {
        self.pid
            .is_some_and(|pid| !eo_process::sys::alive(i64::from(pid)))
    }
}
