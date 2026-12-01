//! Starting the CLI: the Rust SDK's own spawn, wrapped so the bridge sees what EO must be told.
//!
//! The wrapper is the Rust SDK's `spawn_claude_code_process` hook. It starts the CLI with the
//! SDK's `default_spawn` (the arguments, working directory and whole environment the SDK built),
//! then keeps two things for itself: the CLI's stderr, copied to the bridge's stderr byte for
//! byte, and the CLI's exit, which the SDK reaps and the bridge reports as its last line.

use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use claude_agent_sdk_rs::{
    KillSignal, ProcessExit, ProcessHandle, ProcessOutput, ProcessSpawner, SpawnOptions,
    default_spawn,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

/// What the bridge learns about the CLI process.
pub struct Cli {
    exit_tx: watch::Sender<Option<ProcessExit>>,
    exit_rx: watch::Receiver<Option<ProcessExit>>,
    stderr_done_tx: watch::Sender<bool>,
    stderr_done_rx: watch::Receiver<bool>,
    /// Why the CLI could not be started, in the TypeScript SDK's words.
    spawn_error: Mutex<Option<String>>,
}

impl Cli {
    pub fn new() -> Arc<Self> {
        let (exit_tx, exit_rx) = watch::channel(None);
        let (stderr_done_tx, stderr_done_rx) = watch::channel(false);
        Arc::new(Self {
            exit_tx,
            exit_rx,
            stderr_done_tx,
            stderr_done_rx,
            spawn_error: Mutex::new(None),
        })
    }

    /// The spawner to hand the Rust SDK.
    pub fn spawner(self: &Arc<Self>) -> Arc<dyn ProcessSpawner> {
        let cli = Arc::clone(self);
        Arc::new(move |options: SpawnOptions| cli.spawn(options))
    }

    fn spawn(
        self: &Arc<Self>,
        options: SpawnOptions,
    ) -> io::Result<claude_agent_sdk_rs::SpawnedProcess> {
        let command = options.command.clone();
        let mut spawned = match default_spawn(options) {
            Ok(spawned) => spawned,
            Err(e) => {
                *self.spawn_error.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(spawn_failure(&command, &e));
                return Err(e);
            }
        };
        match spawned.stderr.take() {
            Some(stderr) => {
                tokio::spawn(copy_stderr(stderr, self.stderr_done_tx.clone()));
            }
            None => {
                let _ = self.stderr_done_tx.send(true);
            }
        }
        spawned.handle = Box::new(Reporting {
            inner: spawned.handle,
            exit_tx: self.exit_tx.clone(),
        });
        Ok(spawned)
    }

    pub fn spawn_error(&self) -> Option<String> {
        self.spawn_error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// How the CLI exited, if it has.
    pub fn exited(&self) -> Option<ProcessExit> {
        *self.exit_rx.borrow()
    }

    /// Wait for the CLI to exit.
    pub async fn exit(&self) -> ProcessExit {
        let mut rx = self.exit_rx.clone();
        match rx.wait_for(Option::is_some).await {
            Ok(exit) => exit.unwrap_or_default(),
            Err(_) => ProcessExit::default(),
        }
    }

    /// Wait until everything the CLI wrote to stderr has been copied (its stderr closed).
    pub async fn stderr_copied(&self) {
        let mut rx = self.stderr_done_rx.clone();
        let _ = rx.wait_for(|done| *done).await;
    }
}

/// The TypeScript SDK's words for a CLI that could not be started (observed from 0.3.329).
pub fn spawn_failure(command: &Path, error: &io::Error) -> String {
    let path = command.display();
    if error.kind() == io::ErrorKind::NotFound && !command.exists() {
        format!(
            "Claude Code native binary not found at {path}. Please ensure Claude Code is installed \
             via native installer or specify a valid path with options.pathToClaudeCodeExecutable."
        )
    } else {
        format!(
            "Claude Code native binary at {path} exists but failed to launch. This usually means \
             the binary does not match this system's libc — e.g. spawning a musl-linked binary on \
             a glibc Linux host fails because the musl dynamic loader (/lib/ld-musl-*) is missing. \
             Specify a matching binary with options.pathToClaudeCodeExecutable."
        )
    }
}

/// Copy the CLI's stderr to the bridge's, as it arrives and unchanged.
async fn copy_stderr(mut stderr: ProcessOutput, done: watch::Sender<bool>) {
    let mut out = tokio::io::stderr();
    let mut buffer = vec![0u8; 8192];
    loop {
        match stderr.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if out.write_all(&buffer[..n]).await.is_err() {
                    // Nobody reads the bridge's stderr: keep draining so the CLI never blocks.
                    continue;
                }
                let _ = out.flush().await;
            }
        }
    }
    let _ = done.send(true);
}

/// The SDK's process handle, telling the bridge when the process exits.
struct Reporting {
    inner: Box<dyn ProcessHandle>,
    exit_tx: watch::Sender<Option<ProcessExit>>,
}

impl ProcessHandle for Reporting {
    fn id(&self) -> Option<u32> {
        self.inner.id()
    }

    fn kill(&mut self, signal: KillSignal) -> io::Result<()> {
        self.inner.kill(signal)
    }

    fn wait<'a, 'b>(
        &'a mut self,
    ) -> Pin<Box<dyn Future<Output = io::Result<ProcessExit>> + Send + 'b>>
    where
        'a: 'b,
        Self: 'b,
    {
        Box::pin(async move {
            let exit = self.inner.wait().await;
            if let Ok(exit) = &exit {
                let _ = self.exit_tx.send(Some(*exit));
            }
            exit
        })
    }
}

/// A signal's name as Node reports it (`SIGTERM`), from its number on this platform.
pub fn signal_name(signal: i32) -> String {
    let name = match signal {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        8 => "SIGFPE",
        9 => "SIGKILL",
        11 => "SIGSEGV",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        10 => "SIGBUS",
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        30 => "SIGUSR1",
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        31 => "SIGUSR2",
        #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "freebsd")))]
        7 => "SIGBUS",
        #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "freebsd")))]
        10 => "SIGUSR1",
        #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "freebsd")))]
        12 => "SIGUSR2",
        other => return format!("SIG{other}"),
    };
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_names_are_nodes() {
        assert_eq!(signal_name(15), "SIGTERM");
        assert_eq!(signal_name(9), "SIGKILL");
        assert_eq!(signal_name(64), "SIG64");
    }

    #[test]
    fn spawn_failures_are_worded_as_the_typescript_sdk_words_them() {
        let missing = spawn_failure(
            Path::new("/nope/claude"),
            &io::Error::from(io::ErrorKind::NotFound),
        );
        assert!(missing.starts_with("Claude Code native binary not found at /nope/claude."));
        let present = spawn_failure(
            Path::new("/"),
            &io::Error::from(io::ErrorKind::PermissionDenied),
        );
        assert!(present.starts_with("Claude Code native binary at / exists but failed to launch."));
    }
}
