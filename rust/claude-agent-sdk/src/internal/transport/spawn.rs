//! Process spawning for the Claude Code CLI (`spawnClaudeCodeProcess` in the TS SDK).
//!
//! The transport never starts the CLI itself: it builds a [`SpawnOptions`] (the program, its
//! arguments, the working directory and the complete environment) and hands it to a
//! [`ProcessSpawner`]. The default spawner, [`default_spawn`], starts a local child process. A
//! caller that must own the process tree (EO-493), or run the CLI somewhere else, installs its
//! own spawner with [`ClaudeAgentOptions::spawn_claude_code_process`] and returns the child's
//! stdio and a [`ProcessHandle`] the transport uses to wait for it and to stop it.
//!
//! [`ClaudeAgentOptions::spawn_claude_code_process`]: crate::ClaudeAgentOptions::spawn_claude_code_process

use async_trait::async_trait;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::Child;

/// What the transport asks a [`ProcessSpawner`] to start.
///
/// Mirrors the TS SDK's `SpawnOptions` (`command`, `args`, `cwd`, `env`). The TS `signal` has no
/// field here: the transport stops the process through [`ProcessHandle::kill`] instead, after its
/// own graceful-close path (stdin EOF, a grace period, then [`KillSignal::Terminate`], then
/// [`KillSignal::Kill`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnOptions {
    /// Program to execute: `ClaudeAgentOptions::cli_path`, or the CLI found on the machine.
    pub command: PathBuf,
    /// Arguments, not including the program itself.
    pub args: Vec<String>,
    /// Working directory.
    pub cwd: Option<PathBuf>,
    /// The process's **complete** environment. A spawner must not merge it into its own
    /// environment: it is already the inherited environment when `ClaudeAgentOptions::env` is
    /// `None`, and exactly what the caller asked for when it is `Some`.
    pub env: HashMap<String, String>,
}

impl SpawnOptions {
    /// Whether `flag` appears as an argument, either alone or in `--flag=value` form.
    pub fn has_flag(&self, flag: &str) -> bool {
        self.args
            .iter()
            .any(|a| a == flag || a.starts_with(&format!("{flag}=")))
    }

    /// The value given to `flag`, in either `--flag value` or `--flag=value` form (first match).
    pub fn flag_value(&self, flag: &str) -> Option<&str> {
        let prefix = format!("{flag}=");
        let mut iter = self.args.iter();
        while let Some(arg) = iter.next() {
            if arg == flag {
                return iter.next().map(String::as_str);
            }
            if let Some(v) = arg.strip_prefix(&prefix) {
                return Some(v);
            }
        }
        None
    }
}

/// How hard to stop the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillSignal {
    /// Ask it to exit (SIGTERM on Unix). Sent after the grace period that follows stdin EOF.
    Terminate,
    /// Force it (SIGKILL on Unix, `TerminateProcess` on Windows). Sent if it ignores `Terminate`.
    Kill,
}

/// How the process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProcessExit {
    /// Exit code, if it exited normally.
    pub code: Option<i32>,
    /// Signal number that ended it, if any (Unix).
    pub signal: Option<i32>,
}

impl ProcessExit {
    /// Whether it exited with code 0.
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

impl From<std::process::ExitStatus> for ProcessExit {
    fn from(status: std::process::ExitStatus) -> Self {
        #[cfg(unix)]
        let signal = std::os::unix::process::ExitStatusExt::signal(&status);
        #[cfg(not(unix))]
        let signal = None;
        Self {
            code: status.code(),
            signal,
        }
    }
}

/// A running process the transport can wait for and stop.
///
/// The transport moves the handle into a supervising task, which calls [`wait`](Self::wait) and,
/// when asked to stop the process, [`kill`](Self::kill). `wait` must therefore be cancel-safe:
/// dropping its future before it completes must not lose the exit (tokio's `Child::wait` is).
#[async_trait]
pub trait ProcessHandle: Send {
    /// OS process id, if known.
    fn id(&self) -> Option<u32> {
        None
    }

    /// Send `signal` to the process (or the process tree the spawner owns). Must not block.
    fn kill(&mut self, signal: KillSignal) -> io::Result<()>;

    /// Wait for the process to exit. Cancel-safe.
    async fn wait(&mut self) -> io::Result<ProcessExit>;
}

/// Stdin of a spawned process.
pub type ProcessStdin = Box<dyn AsyncWrite + Send + Unpin>;
/// Stdout or stderr of a spawned process.
pub type ProcessOutput = Box<dyn AsyncRead + Send + Unpin>;

/// What a [`ProcessSpawner`] returns: the process's stdio and a handle on it.
pub struct SpawnedProcess {
    /// Where the transport writes stream-json input.
    pub stdin: ProcessStdin,
    /// Where the transport reads stream-json output.
    pub stdout: ProcessOutput,
    /// Stderr, if the spawner captured it. The transport drains it (so the CLI never blocks on
    /// a full pipe) and hands each line to `ClaudeAgentOptions::stderr_callback`.
    pub stderr: Option<ProcessOutput>,
    /// Waits for and stops the process.
    pub handle: Box<dyn ProcessHandle>,
}

impl std::fmt::Debug for SpawnedProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpawnedProcess")
            .field("pid", &self.handle.id())
            .field("stderr", &self.stderr.is_some())
            .finish_non_exhaustive()
    }
}

/// Starts the Claude Code CLI (`spawnClaudeCodeProcess` in the TS SDK).
///
/// Called once per transport, inside the tokio runtime, from `connect()`. Implemented for every
/// `Fn(SpawnOptions) -> io::Result<SpawnedProcess> + Send + Sync`, so a closure works:
///
/// ```no_run
/// use std::sync::Arc;
/// use claude_agent_sdk_rs::{ClaudeAgentOptions, SpawnOptions, default_spawn};
///
/// let options = ClaudeAgentOptions::builder()
///     .spawn_claude_code_process(Arc::new(|spawn: SpawnOptions| {
///         // e.g. record the pid, put it in a process group, run it in a container...
///         default_spawn(spawn)
///     }))
///     .build();
/// ```
pub trait ProcessSpawner: Send + Sync {
    /// Start the process described by `options`.
    fn spawn(&self, options: SpawnOptions) -> io::Result<SpawnedProcess>;
}

impl<F> ProcessSpawner for F
where
    F: Fn(SpawnOptions) -> io::Result<SpawnedProcess> + Send + Sync,
{
    fn spawn(&self, options: SpawnOptions) -> io::Result<SpawnedProcess> {
        self(options)
    }
}

/// The spawner used when `ClaudeAgentOptions::spawn_claude_code_process` is not set: a local
/// child with piped stdin/stdout/stderr, `options.env` as its whole environment (`env_clear`
/// first), no console window on Windows, and killed if its handle is dropped.
pub fn default_spawn(options: SpawnOptions) -> io::Result<SpawnedProcess> {
    let mut cmd = super::subprocess::create_async_hidden_command(&options.command);
    cmd.args(&options.args)
        .env_clear()
        .envs(&options.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(ref cwd) = options.cwd {
        cmd.current_dir(cwd);
    }
    let mut child = cmd.spawn()?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("child has no stdin"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("child has no stdout"))?;
    let stderr = child.stderr.take().map(|s| Box::new(s) as ProcessOutput);
    Ok(SpawnedProcess {
        stdin: Box::new(stdin),
        stdout: Box::new(stdout),
        stderr,
        handle: Box::new(ChildHandle { child }),
    })
}

/// [`ProcessHandle`] over a tokio child.
struct ChildHandle {
    child: Child,
}

#[async_trait]
impl ProcessHandle for ChildHandle {
    fn id(&self) -> Option<u32> {
        self.child.id()
    }

    fn kill(&mut self, signal: KillSignal) -> io::Result<()> {
        match signal {
            KillSignal::Kill => self.child.start_kill(),
            KillSignal::Terminate => {
                #[cfg(unix)]
                {
                    // Not yet reaped (the supervisor reaps in `wait`), so the pid is still ours.
                    match self.child.id() {
                        Some(pid) => sigterm(pid),
                        None => Ok(()),
                    }
                }
                #[cfg(not(unix))]
                {
                    self.child.start_kill()
                }
            }
        }
    }

    async fn wait(&mut self) -> io::Result<ProcessExit> {
        self.child.wait().await.map(ProcessExit::from)
    }
}

/// SIGTERM without a `libc` dependency. `kill(2)` is in every Unix libc, `pid_t` is `i32` and
/// SIGTERM is 15 on Linux, macOS and the BSDs.
#[cfg(unix)]
fn sigterm(pid: u32) -> io::Result<()> {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGTERM: i32 = 15;
    let pid = i32::try_from(pid).map_err(|_| io::Error::other("pid out of range"))?;
    // SAFETY: kill(2) takes plain integers and touches no memory of ours.
    let rc = unsafe { kill(pid, SIGTERM) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
