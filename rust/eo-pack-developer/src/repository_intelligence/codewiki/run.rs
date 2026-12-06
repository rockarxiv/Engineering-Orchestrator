//! `codewiki/run.ts` (EO-146): the one place the developer pack in Rust starts the indexer's
//! binary. It knows argv, a process group, a timeout, cancellation and bounded capture, and
//! nothing about what a subcommand means: `mod.rs` decides what to run and what the result
//! amounts to.
//!
//! The binary is the one EO's cache holds at the pinned version (`binary::resolve`); nothing
//! configures another, so nothing here resolves one. Every way the run can end is an ordinary
//! answer with a sentence attached, in the TypeScript's words: it finished, it exited with a
//! status, it ran past its bound and was stopped, the run it was for was cancelled, or the
//! binary would not start.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use eo_core::core::supervisor::side_call_slots::AbortSignal;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::workspace::git::code_span;

/// `DEFAULT_CODEWIKI_TIMEOUT_MS`.
pub const DEFAULT_TIMEOUT_MS: u64 = 600_000;
/// `DEFAULT_MAX_OUTPUT_CHARS`.
pub const DEFAULT_MAX_OUTPUT_CHARS: usize = 64 * 1024;
/// `KILL_GRACE_MS`: how long a stopped process's pipes are waited for before EO answers anyway.
const KILL_GRACE_MS: u64 = 5000;

/// `CodeWikiStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Exit,
    Timeout,
    Cancelled,
    Unavailable,
}

/// `CodeWikiRunResult`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    pub status: Status,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub problem: Option<String>,
}

impl RunResult {
    /// `result.ok`.
    pub fn ok(&self) -> bool {
        self.status == Status::Ok
    }

    /// `unavailable(problem)`.
    pub fn unavailable(problem: String) -> Self {
        Self {
            status: Status::Unavailable,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            truncated: false,
            problem: Some(problem),
        }
    }
}

/// `CodeWikiRunRequest`, less the binary's resolution.
pub struct RunRequest<'a> {
    pub args: Vec<String>,
    pub cwd: &'a str,
    pub signal: Option<&'a AbortSignal>,
    pub timeout_ms: Option<u64>,
    /// Merged over the inherited environment.
    pub env: &'a [(String, String)],
}

/// `boundedCapture(maxChars)`: the last `max` UTF-16 units of what was written, and how many
/// went before them.
struct Capture {
    units: Vec<u16>,
    omitted: usize,
    max: usize,
}

impl Capture {
    fn new(max: usize) -> Self {
        Self {
            units: Vec::new(),
            omitted: 0,
            max,
        }
    }

    fn append(&mut self, chunk: &[u8]) {
        self.units
            .extend(String::from_utf8_lossy(chunk).encode_utf16());
        if self.units.len() > self.max {
            let excess = self.units.len() - self.max;
            self.units.drain(..excess);
            self.omitted += excess;
        }
    }

    fn read(&self) -> (String, bool) {
        let text = String::from_utf16_lossy(&self.units);
        let kept = eo_core::ported::js_trim(&text);
        if self.omitted == 0 {
            return (kept.to_owned(), false);
        }
        (
            format!(
                "[... {} earlier characters omitted ...]\n{kept}",
                self.omitted
            ),
            true,
        )
    }
}

async fn drain(pipe: Option<impl AsyncRead + Unpin>, capture: &std::cell::RefCell<Capture>) {
    let Some(mut pipe) = pipe else {
        return;
    };
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        match pipe.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => capture
                .borrow_mut()
                .append(buffer.get(..read).unwrap_or_default()),
        }
    }
}

/// A signal number by Node's name for it, as `close` names the signal that ended a child.
#[cfg(unix)]
fn signal_name(status: std::process::ExitStatus) -> Option<String> {
    use std::os::unix::process::ExitStatusExt;
    let number = status.signal()?;
    Some(
        match number {
            1 => "SIGHUP",
            2 => "SIGINT",
            3 => "SIGQUIT",
            4 => "SIGILL",
            6 => "SIGABRT",
            8 => "SIGFPE",
            9 => "SIGKILL",
            11 => "SIGSEGV",
            13 => "SIGPIPE",
            14 => "SIGALRM",
            15 => "SIGTERM",
            other => return Some(format!("SIG{other}")),
        }
        .to_owned(),
    )
}

#[cfg(not(unix))]
fn signal_name(_: std::process::ExitStatus) -> Option<String> {
    None
}

/// `spawnCodeWiki(binaryPath, request)`: the binary run to its end, or stopped.
pub async fn run(binary: &Path, request: RunRequest<'_>) -> RunResult {
    let timeout_ms = request.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
    let binary_text = binary.to_string_lossy().into_owned();
    let mut command = tokio::process::Command::new(binary);
    command
        .args(&request.args)
        .current_dir(request.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (name, value) in request.env {
        command.env(name, value);
    }
    // A process group of its own, so that stopping it stops what it started.
    eo_process::sys::detach(&mut command);
    eo_process::sys::hide_window(&mut command);

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let detail = if error.kind() == std::io::ErrorKind::NotFound {
                "there is no such file".to_owned()
            } else {
                code_span(&format!(
                    "spawn {binary_text} {}",
                    eo_process::sys::error_code(&error)
                ))
            };
            return RunResult::unavailable(format!(
                "EO could not start the CodeWiki binary at {}: {detail}.",
                code_span(&binary_text)
            ));
        }
    };
    let pid = child.id();
    let stdout = std::cell::RefCell::new(Capture::new(DEFAULT_MAX_OUTPUT_CHARS));
    let stderr = std::cell::RefCell::new(Capture::new(DEFAULT_MAX_OUTPUT_CHARS));
    let (out, err) = (child.stdout.take(), child.stderr.take());

    let finish = |status: Status, exit_code: Option<i32>, problem: Option<String>| {
        let (out, out_cut) = stdout.borrow().read();
        let (err, err_cut) = stderr.borrow().read();
        RunResult {
            status,
            exit_code,
            stdout: out,
            stderr: err,
            truncated: out_cut || err_cut,
            problem,
        }
    };
    let timeout_problem = format!(
        "CodeWiki ran for longer than {timeout_ms}ms and was stopped. It did not fail — it did not finish."
    );
    let cancelled_problem = "CodeWiki was cancelled.".to_owned();

    // `close`: the process gone and both pipes at their end.
    let closed = async {
        let (_, _, exited) = tokio::join!(drain(out, &stdout), drain(err, &stderr), child.wait());
        exited
    };
    tokio::pin!(closed);
    let aborted = async {
        match request.signal {
            Some(signal) if signal.aborted() => {}
            Some(signal) => signal.aborted_future().await,
            None => std::future::pending().await,
        }
    };
    let stopped = tokio::select! {
        exited = &mut closed => {
            return match exited {
                Ok(status) if status.success() => finish(Status::Ok, Some(0), None),
                Ok(status) => match status.code() {
                    Some(code) => finish(
                        Status::Exit,
                        Some(code),
                        Some(format!("CodeWiki exited with status {code}.")),
                    ),
                    None => finish(
                        Status::Exit,
                        None,
                        Some(format!(
                            "CodeWiki was killed by {}.",
                            signal_name(status).unwrap_or_else(|| "a signal".to_owned())
                        )),
                    ),
                },
                Err(error) => finish(
                    Status::Unavailable,
                    None,
                    Some(format!(
                        "EO could not start the CodeWiki binary at {}: {}.",
                        code_span(&binary_text),
                        code_span(&error.to_string())
                    )),
                ),
            };
        }
        () = aborted => Status::Cancelled,
        () = tokio::time::sleep(Duration::from_millis(timeout_ms)) => Status::Timeout,
    };
    // Stopped: the whole tree, then its pipes waited for a moment and no longer.
    if let Some(pid) = pid {
        eo_process::kill_tree::kill_tree(pid);
    }
    let _ = tokio::time::timeout(Duration::from_millis(KILL_GRACE_MS), &mut closed).await;
    match stopped {
        Status::Cancelled => finish(Status::Cancelled, None, Some(cancelled_problem)),
        _ => finish(Status::Timeout, None, Some(timeout_problem)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_keeps_the_end_and_says_what_went_before() {
        let mut capture = Capture::new(4);
        capture.append(b"  ab");
        assert_eq!(capture.read(), ("ab".to_owned(), false));
        capture.append(b"cdef\n");
        assert_eq!(
            capture.read(),
            (
                "[... 5 earlier characters omitted ...]\ndef".to_owned(),
                true
            )
        );
    }
}
