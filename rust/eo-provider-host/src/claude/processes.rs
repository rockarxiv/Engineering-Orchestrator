//! `providers/claudeProcess.ts`: the CLI a turn spawns, started by EO rather than by the SDK so
//! the turn can end it and know when it has gone (EO-493) — in a tree of its own, inside the
//! run's systemd scope where the machine has one (EO-738), with its stderr's tail kept for the
//! error a failed exit is reported with (EO-93).

use std::ffi::OsString;
use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use claude_agent_sdk_rs::{
    KillSignal, ProcessExit, ProcessHandle, ProcessOutput, SpawnOptions, SpawnedProcess,
};
use eo_process::run_scope::RunProcessScope;
use eo_process::{
    ChildProcess, EndableProcess, ProcessTree, ProcessTreeOptions, Signal, TREE_MARKER_VARIABLE,
    launch_tree,
};
use tokio::io::{AsyncReadExt, AsyncWrite};
use tokio::process::{ChildStdin, Command};
use tokio::sync::watch;

const STDERR_LIMIT: usize = 4_000;

/// Every turn's processes, for `open_exited`.
static ALL: Mutex<Vec<std::sync::Weak<ClaudeProcesses>>> = Mutex::new(Vec::new());

/// How many open turns have a CLI that has exited: each is a turn the host is about to end.
pub fn open_exited() -> i64 {
    let all: Vec<Arc<ClaudeProcesses>> = lock(&ALL)
        .iter()
        .filter_map(std::sync::Weak::upgrade)
        .collect();
    let exited = all
        .iter()
        .filter(|p| {
            p.open.load(std::sync::atomic::Ordering::SeqCst)
                && lock(&p.roots).iter().any(|root| root.has_exited())
        })
        .count();
    i64::try_from(exited).unwrap_or(i64::MAX)
}
const STDERR_DRAIN_MS: u64 = 250;
/// The SDK's own figure for how long a CLI is given after SIGTERM.
pub const DEFAULT_GRACE_MS: u64 = 5_000;

/// Every CLI one turn spawned, and the tail of what they wrote to stderr.
pub struct ClaudeProcesses {
    scope: Option<RunProcessScope>,
    trees: Mutex<Vec<Arc<ProcessTree>>>,
    roots: Mutex<Vec<Arc<ChildProcess>>>,
    /// Whether the turn these are for is still open.
    open: std::sync::atomic::AtomicBool,
    tail: Arc<Mutex<String>>,
    /// A seam for the parity test: a CLI no signal EO sends reaches (`child.kill = () => true`).
    unkillable: bool,
    /// Closes of a CLI's stdin started and finished.
    closing: watch::Sender<(u32, u32)>,
}

/// A process the parity test's stub cannot be signalled through.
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

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ClaudeProcesses {
    pub fn new(scope: Option<RunProcessScope>, unkillable: bool) -> Arc<Self> {
        let processes = Arc::new(Self {
            scope,
            trees: Mutex::new(Vec::new()),
            roots: Mutex::new(Vec::new()),
            open: std::sync::atomic::AtomicBool::new(true),
            tail: Arc::new(Mutex::new(String::new())),
            unkillable,
            closing: watch::Sender::new((0, 0)),
        });
        let mut all = lock(&ALL);
        all.retain(|p| p.strong_count() > 0);
        all.push(Arc::downgrade(&processes));
        processes
    }

    /// The turn is over, or there is none yet: whatever its CLIs do now is no work of the host's.
    pub fn close(&self) {
        self.open.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// A turn has taken these over (a warm query adopted).
    pub fn reopen(&self) {
        self.open.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// The tail of what the turn's CLIs wrote to stderr.
    pub fn stderr(&self) -> String {
        lock(&self.tail).clone()
    }

    /// `end`: every tree ended, and the pids still there after SIGKILL.
    pub async fn end(&self, grace: Duration) -> Vec<i64> {
        let trees: Vec<Arc<ProcessTree>> = lock(&self.trees).clone();
        let mut survivors = Vec::new();
        for ended in futures::future::join_all(trees.iter().map(|tree| tree.end(grace))).await {
            survivors.extend(ended);
        }
        survivors
    }

    /// The SDK's `spawnClaudeCodeProcess`.
    pub fn spawn(self: &Arc<Self>, options: SpawnOptions) -> io::Result<SpawnedProcess> {
        let marker = ProcessTree::new_marker();
        let mut env = options.env.clone();
        env.insert(TREE_MARKER_VARIABLE.to_string(), marker.clone());
        let os_env: eo_process::Env = env
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect();
        let args: Vec<OsString> = options.args.iter().map(OsString::from).collect();
        let mut launch = launch_tree(
            &format!("eo-tree-{marker}"),
            options.command.as_os_str(),
            &args,
            Some(&os_env),
            options.cwd.as_deref(),
            self.scope.as_ref(),
        );
        let mut command = Command::new(&launch.command);
        command
            .args(&launch.args)
            .env_clear()
            .envs(&env)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if let Some(cwd) = &options.cwd {
            command.current_dir(cwd);
        }
        eo_process::sys::hide_window(&mut command);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                launch.adopt(None);
                return Err(error);
            }
        };
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("child has no stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("child has no stdout"))?;
        let stderr = child.stderr.take();
        let pid = child.id();
        let containment = launch.adopt(pid);
        let process = ChildProcess::new(child);
        lock(&self.roots).push(Arc::clone(&process));
        let root: Arc<dyn EndableProcess> = if self.unkillable {
            Arc::new(Unkillable(Arc::clone(&process)))
        } else {
            process.clone()
        };
        let tree = ProcessTree::new(
            root,
            &marker,
            ProcessTreeOptions {
                containment: Some(containment),
                ..ProcessTreeOptions::default()
            },
        );
        lock(&self.trees).push(Arc::clone(&tree));

        let (drained_tx, drained_rx) = watch::channel(false);
        match stderr {
            Some(stderr) => {
                tokio::spawn(keep_tail(stderr, Arc::clone(&self.tail), drained_tx));
            }
            None => {
                let _ = drained_tx.send(true);
            }
        }
        Ok(SpawnedProcess {
            stdin: Box::new(RefreshingStdin {
                inner: stdin,
                tree: Arc::clone(&tree),
                refreshing: None,
                refreshed: false,
                closing: self.closing.clone(),
                counted: false,
                done: false,
            }),
            stdout: Box::new(stdout) as ProcessOutput,
            stderr: None,
            handle: Box::new(Handle {
                process,
                unkillable: self.unkillable,
                drained: drained_rx,
            }),
        })
    }
}

async fn keep_tail(
    mut stderr: tokio::process::ChildStderr,
    tail: Arc<Mutex<String>>,
    drained: watch::Sender<bool>,
) {
    let mut buffer = vec![0u8; 8192];
    loop {
        match stderr.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let mut kept = lock(&tail);
                kept.push_str(&String::from_utf8_lossy(&buffer[..n]));
                let units: Vec<u16> = kept.encode_utf16().collect();
                if units.len() > STDERR_LIMIT {
                    *kept = String::from_utf16_lossy(&units[units.len() - STDERR_LIMIT..]);
                }
            }
        }
    }
    let _ = drained.send(true);
}

/// The CLI's stdin, which looks for the tree's descendants once more before it is closed: the
/// CLI may exit as soon as its input ends, and what it started is found by parentage.
struct RefreshingStdin {
    inner: ChildStdin,
    tree: Arc<ProcessTree>,
    refreshing: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
    refreshed: bool,
    closing: watch::Sender<(u32, u32)>,
    /// Whether this close is counted among those started.
    counted: bool,
    /// Whether it is counted among those done.
    done: bool,
}

impl RefreshingStdin {
    fn finish(&mut self) {
        if self.counted && !self.done {
            self.done = true;
            self.closing.send_modify(|(_, done)| *done += 1);
        }
    }
}

impl Drop for RefreshingStdin {
    fn drop(&mut self) {
        self.finish();
    }
}

impl AsyncWrite for RefreshingStdin {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if !self.counted {
            self.counted = true;
            self.closing.send_modify(|(started, _)| *started += 1);
        }
        if !self.refreshed {
            if self.refreshing.is_none() {
                let tree = Arc::clone(&self.tree);
                self.refreshing = Some(Box::pin(async move { tree.refresh().await }));
            }
            if let Some(refreshing) = self.refreshing.as_mut() {
                match refreshing.as_mut().poll(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(()) => {
                        self.refreshing = None;
                        self.refreshed = true;
                    }
                }
            }
        }
        let shut = Pin::new(&mut self.inner).poll_shutdown(cx);
        if shut.is_ready() {
            self.finish();
        }
        shut
    }
}

/// The SDK's handle on the CLI: its exit reported once the last of its stderr is in, or a
/// quarter of a second after (`claudeProcess.ts`'s `deliver`).
struct Handle {
    process: Arc<ChildProcess>,
    unkillable: bool,
    drained: watch::Receiver<bool>,
}

impl ProcessHandle for Handle {
    fn id(&self) -> Option<u32> {
        self.process.pid()
    }

    fn kill(&mut self, signal: KillSignal) -> io::Result<()> {
        if self.unkillable {
            return Ok(());
        }
        self.process.kill(match signal {
            KillSignal::Terminate => Signal::Term,
            KillSignal::Kill => Signal::Kill,
        });
        Ok(())
    }

    fn wait<'a, 'b>(
        &'a mut self,
    ) -> Pin<Box<dyn Future<Output = io::Result<ProcessExit>> + Send + 'b>>
    where
        'a: 'b,
        Self: 'b,
    {
        Box::pin(async move {
            let mut exited = self.process.exit_watch();
            let _ = exited.wait_for(|gone| *gone).await;
            let mut drained = self.drained.clone();
            let _ = tokio::time::timeout(
                Duration::from_millis(STDERR_DRAIN_MS),
                drained.wait_for(|d| *d),
            )
            .await;
            let status = self.process.status();
            Ok(ProcessExit {
                code: status.as_ref().and_then(|s| s.code),
                signal: status
                    .and_then(|s| s.signal)
                    .and_then(|name| signal_number(&name)),
            })
        })
    }
}

/// A signal's number from Node's name, for the SDK's exit.
fn signal_number(name: &str) -> Option<i32> {
    Some(match name {
        "SIGHUP" => 1,
        "SIGINT" => 2,
        "SIGQUIT" => 3,
        "SIGILL" => 4,
        "SIGTRAP" => 5,
        "SIGABRT" => 6,
        "SIGFPE" => 8,
        "SIGKILL" => 9,
        "SIGSEGV" => 11,
        "SIGPIPE" => 13,
        "SIGALRM" => 14,
        "SIGTERM" => 15,
        other => other.strip_prefix("SIG")?.parse().ok()?,
    })
}

/// The error a failed CLI is reported with, as the TypeScript SDK and `withStderr` word it.
pub fn exit_error(exit: ProcessExit, stderr: &str) -> Option<String> {
    let message = match (exit.code.filter(|c| *c != 0), exit.signal) {
        (Some(code), _) => format!("Claude Code process exited with code {code}"),
        (None, Some(signal)) => format!(
            "Claude Code process terminated by signal {}",
            eo_claude_bridge::process::signal_name(signal)
        ),
        (None, None) => return None,
    };
    Some(with_stderr(&message, stderr))
}

/// `withStderr`: the CLI's stderr appended to a failed exit, once.
pub fn with_stderr(message: &str, stderr: &str) -> String {
    let tail = crate::text::js_trim(stderr);
    if tail.is_empty() || message.contains(" stderr: ") {
        return message.to_string();
    }
    if !(message.starts_with("Claude Code process exited with code")
        || message.starts_with("Claude Code process terminated by signal"))
    {
        return message.to_string();
    }
    format!("{message}. stderr: {tail}")
}

/// The TypeScript SDK's words for a CLI that could not be started.
pub fn spawn_failure(command: &Path, error: &io::Error) -> String {
    eo_claude_bridge::process::spawn_failure(command, error)
}
