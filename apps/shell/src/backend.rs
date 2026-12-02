//! EO's TypeScript backend, as a child process on the far end of the link (LINK.md, "The
//! process").
//!
//! `node <entry>` with stdin and stdout piped and stderr inherited. What it writes is decoded
//! into [`FromBackend`] lines for the shell to act on; what the shell writes goes through one
//! writer task so lines never interleave. Closing [`Link::close_stdin`] is how the backend is
//! told to stop, and it is killed if it has not exited ten seconds later.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

use crate::core::CoreHandle;
use crate::link::{FromBackend, ToBackend, ipc_error};
use crate::router::{Answer, Fallback, Request};

/// How long the backend has to exit once its stdin is closed.
pub const EXIT_GRACE: Duration = Duration::from_secs(10);

/// Which `node` runs which script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendCommand {
    pub node: OsString,
    pub entry: PathBuf,
}

/// The backend this shell runs: `EO_SHELL_NODE` or `node` from `PATH`, and `EO_SHELL_BACKEND`
/// or the development build at `apps/desktop/out/shell/index.js`.
pub fn backend_command(env: &dyn Fn(&str) -> Option<OsString>) -> BackendCommand {
    let non_empty = |name: &str| env(name).filter(|value| !value.is_empty());
    BackendCommand {
        node: non_empty("EO_SHELL_NODE").unwrap_or_else(|| "node".into()),
        entry: non_empty("EO_SHELL_BACKEND")
            .map(PathBuf::from)
            .unwrap_or_else(development_entry),
    }
}

/// `apps/desktop/out/shell/index.js`, found from this crate's own directory.
pub fn development_entry() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../desktop/out/shell/index.js")
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The shell's half of the link: writing lines, and waiting for the answers to invokes.
pub struct Link {
    writer: Mutex<Option<mpsc::UnboundedSender<String>>>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    asked: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    next_id: AtomicU64,
    kill: Mutex<Option<oneshot::Sender<()>>>,
    exited: AtomicBool,
    /// The newest comment the core has been told of, stamped on each push (`ToBackend::Pushed`'s
    /// `heard`, S13b).
    heard: Mutex<Option<String>>,
}

impl Link {
    /// A comment the core heard of (`eo_core::Relay::comment_heard`).
    pub fn comment_heard(&self, comment_id: &str) {
        crate::core::bus::newest_comment(&mut lock(&self.heard), comment_id);
    }

    /// The newest comment the core has heard of, for a push it sends now.
    pub fn heard(&self) -> Option<String> {
        lock(&self.heard).clone()
    }

    /// Writes one line. False once stdin is closed or the backend has gone.
    pub fn send(&self, message: &ToBackend) -> bool {
        match lock(&self.writer).as_ref() {
            Some(writer) => writer.send(message.encode()).is_ok(),
            None => false,
        }
    }

    /// Whether the backend is still there to answer.
    pub fn alive(&self) -> bool {
        !self.exited.load(Ordering::SeqCst) && lock(&self.writer).is_some()
    }

    /// Whether the backend process has exited.
    pub fn exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }

    /// A fresh id for something the shell asks (an invoke, a close).
    pub fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Sends a window's contract call and answers with the `IpcResult` that comes back.
    pub fn invoke(&self, request: Request) -> Answer {
        let id = self.next_id();
        let (answer, answered) = oneshot::channel();
        lock(&self.pending).insert(id, answer);
        let sent = self.send(&ToBackend::Invoke {
            id,
            window: request.window,
            channel: request.channel,
            payload: request.payload,
        });
        if !sent {
            lock(&self.pending).remove(&id);
            return Box::pin(async {
                ipc_error("EO's backend is not running, so this could not be answered.")
            });
        }
        Box::pin(async move {
            answered
                .await
                .unwrap_or_else(|_| ipc_error("EO's backend stopped before it answered."))
        })
    }

    /// Asks the backend a question about its memory (`ask`), and resolves with its answer.
    pub fn ask(
        &self,
        question: &str,
        args: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>> {
        let id = self.next_id();
        let (answer, answered) = oneshot::channel();
        lock(&self.asked).insert(id, answer);
        let sent = self.send(&ToBackend::Ask {
            id,
            question: question.to_owned(),
            args,
        });
        if !sent {
            lock(&self.asked).remove(&id);
            return Box::pin(async { Err("EO's backend is not running".to_owned()) });
        }
        Box::pin(async move {
            answered
                .await
                .unwrap_or_else(|_| Err("EO's backend stopped before it answered".to_owned()))
        })
    }

    /// Hands an `answered` line to whoever asked.
    pub fn answered(&self, id: u64, outcome: Result<Value, String>) {
        if let Some(waiting) = lock(&self.asked).remove(&id) {
            let _ = waiting.send(outcome);
        }
    }

    /// Answers a backend `call` of `core.<subsystem>.<method>` (LINK.md) from the core, with the
    /// one `reply` every call gets: its value, or its error, an unknown method included.
    pub fn answer_core(self: &Arc<Self>, core: &CoreHandle, id: u64, method: &str, args: Value) {
        let answer = core.call(method, args);
        let link = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let outcome = answer.await;
            link.send(&ToBackend::Reply { id, outcome });
        });
    }

    /// Hands a `result` line to whoever is waiting on it.
    pub fn resolve(&self, id: u64, result: Value) {
        if let Some(waiting) = lock(&self.pending).remove(&id) {
            let _ = waiting.send(result);
        }
    }

    /// Closes the backend's stdin, which asks it to exit, and kills it if it has not exited
    /// within [`EXIT_GRACE`].
    pub fn close_stdin(&self) {
        if lock(&self.writer).take().is_none() {
            return;
        }
        if let Some(kill) = lock(&self.kill).take() {
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(EXIT_GRACE).await;
                let _ = kill.send(());
            });
        }
    }

    fn backend_exited(&self) {
        self.exited.store(true, Ordering::SeqCst);
        lock(&self.writer).take();
        // Every invoke still waiting is answered, rather than left hanging in a window.
        lock(&self.pending).clear();
        lock(&self.asked).clear();
    }
}

impl Fallback for Arc<Link> {
    fn forward(&self, request: Request) -> Answer {
        self.invoke(request)
    }
}

/// A running backend.
pub struct Spawned {
    pub link: Arc<Link>,
    /// Every line the backend writes, decoded. Closed when its stdout closes.
    pub lines: mpsc::UnboundedReceiver<FromBackend>,
    /// The backend's exit code once it has exited (`None` when a signal ended it).
    pub exit: oneshot::Receiver<Option<i32>>,
}

/// Starts the backend and writes `hello` as its first line.
pub fn spawn(command: &BackendCommand, hello: &ToBackend) -> std::io::Result<Spawned> {
    // tokio's child pipes register with a reactor as they are made, so the spawn happens inside
    // the runtime every task here runs on, whoever calls this.
    let runtime = tauri::async_runtime::handle();
    let _entered = runtime.inner().enter();
    let mut child = Command::new(&command.node)
        .arg(&command.entry)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(std::io::Error::other("the backend's pipes were not opened"));
    };

    let (writer, mut to_write) = mpsc::unbounded_channel::<String>();
    let (kill, killed) = oneshot::channel::<()>();
    let link = Arc::new(Link {
        writer: Mutex::new(Some(writer)),
        pending: Mutex::new(HashMap::new()),
        asked: Mutex::new(HashMap::new()),
        next_id: AtomicU64::new(1),
        kill: Mutex::new(Some(kill)),
        exited: AtomicBool::new(false),
        heard: Mutex::new(None),
    });
    link.send(hello);

    // One writer, so lines never interleave; the stdin it holds is closed when the link's
    // sender is dropped and the queue has drained.
    tauri::async_runtime::spawn(async move {
        while let Some(mut line) = to_write.recv().await {
            line.push('\n');
            if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                break;
            }
        }
        drop(stdin);
    });

    let (lines_in, lines) = mpsc::unbounded_channel();
    tauri::async_runtime::spawn(async move {
        let mut reader = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            if line.trim().is_empty() {
                continue;
            }
            match FromBackend::decode(&line) {
                Ok(message) => {
                    if lines_in.send(message).is_err() {
                        break;
                    }
                }
                // stdout is the link's alone (LINK.md); anything else on it is said, not obeyed.
                Err(error) => eprintln!(
                    "[eo-shell] ignored a line from the backend that is not the link's ({error}): {line}"
                ),
            }
        }
    });

    let (exited, exit) = oneshot::channel();
    let watching = Arc::clone(&link);
    tauri::async_runtime::spawn(async move {
        let status = tokio::select! {
            status = child.wait() => status,
            _ = killed => {
                eprintln!("[eo-shell] the backend had not exited {}s after its stdin closed; killing it", EXIT_GRACE.as_secs());
                let _ = child.start_kill();
                child.wait().await
            }
        };
        watching.backend_exited();
        let _ = exited.send(status.ok().and_then(|status| status.code()));
    });

    Ok(Spawned { link, lines, exit })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backend_is_node_on_the_development_build_unless_told_otherwise() {
        let command = backend_command(&|_| None);
        assert_eq!(command.node, OsString::from("node"));
        assert!(command.entry.ends_with("desktop/out/shell/index.js"));

        let command = backend_command(&|name| match name {
            "EO_SHELL_NODE" => Some("/opt/node/bin/node".into()),
            "EO_SHELL_BACKEND" => Some("/tmp/backend.mjs".into()),
            _ => None,
        });
        assert_eq!(
            command,
            BackendCommand {
                node: "/opt/node/bin/node".into(),
                entry: "/tmp/backend.mjs".into()
            }
        );

        let command = backend_command(&|_| Some(OsString::new()));
        assert_eq!(command.node, OsString::from("node"));
    }
}
