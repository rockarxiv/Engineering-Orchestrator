//! Runs a user-configured check command (`test`, `lint`, `build`) and captures its output:
//! `runCommand.ts`, ported.
//!
//! Through a shell on purpose — the config holds command lines like `pnpm test -- --run`, which
//! people expect to behave as typed. Always answers, never fails: a check command failing is an
//! ordinary outcome that gets reported.
//!
//! Lengths are JavaScript's — UTF-16 code units — so the truncation note and the tail kept are
//! the ones the TypeScript writes. Output is decoded chunk by chunk, as Node's
//! `chunk.toString()` decodes it, so a character split across two reads is two replacement
//! characters in both.

use crate::kill_tree::kill_tree;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Output, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;

/// How long to wait for a killed process tree to actually die before giving up on it.
const KILL_GRACE_MS: u64 = 5_000;

#[derive(Clone, Debug)]
pub struct RunCommandOptions {
    pub cwd: PathBuf,
    pub timeout: Duration,
    /// Captured output is truncated to this many characters, keeping the tail.
    pub max_output_chars: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutcome {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub output: String,
    pub timed_out: bool,
    pub truncated: bool,
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `text.slice(from)` in UTF-16 code units.
fn utf16_tail(text: &str, from: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().skip(from).collect();
    String::from_utf16_lossy(&units)
}

/// Keeps the tail, which is where a failing suite prints what actually broke.
pub fn truncate_head(text: &str, max_chars: usize) -> (String, bool) {
    let length = utf16_len(text);
    if length <= max_chars {
        return (text.to_string(), false);
    }
    let kept = utf16_tail(text, length - max_chars);
    (
        format!(
            "[... {} earlier characters omitted ...]\n{kept}",
            length - max_chars
        ),
        true,
    )
}

/// What a check command has printed so far, bounded even while it runs: a runaway command can
/// print gigabytes, and only the tail is ever kept anyway.
struct Captured {
    text: String,
    hard_cap: usize,
}

impl Captured {
    fn append(&mut self, chunk: &str) {
        self.text.push_str(chunk);
        let length = utf16_len(&self.text);
        if length > self.hard_cap {
            self.text = utf16_tail(&self.text, length - self.hard_cap);
        }
    }
}

/// The shell a command line is run through, as Node's `shell: true` chooses it.
fn shell_command(command: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let shell = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".to_string());
        let mut process = tokio::process::Command::new(shell);
        process.raw_arg(format!("/d /s /c \"{command}\""));
        process
    }
    #[cfg(not(windows))]
    {
        let mut process = tokio::process::Command::new("/bin/sh");
        process.args(["-c", command]);
        process
    }
}

async fn pump(mut stream: impl tokio::io::AsyncRead + Unpin, captured: Arc<Mutex<Captured>>) {
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => {
                let chunk = String::from_utf8_lossy(buffer.get(..read).unwrap_or_default());
                captured
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .append(&chunk);
            }
        }
    }
}

/// Runs `command` through a shell in `options.cwd`, killing its whole tree at the timeout and
/// then waiting for it to have actually gone — up to a grace, so a truly unkillable process
/// cannot hang EO either.
pub async fn run_command(command: &str, options: &RunCommandOptions) -> CommandOutcome {
    let captured = Arc::new(Mutex::new(Captured {
        text: String::new(),
        hard_cap: options.max_output_chars.saturating_mul(4),
    }));
    let finish = |ok: bool, exit_code: Option<i32>, timed_out: bool| {
        let text = captured
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .text
            .clone();
        let (output, truncated) =
            truncate_head(crate::table::js_trim(&text), options.max_output_chars);
        CommandOutcome {
            ok,
            exit_code,
            output,
            timed_out,
            truncated,
        }
    };

    let mut process = shell_command(command);
    process
        .current_dir(&options.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::sys::hide_window(&mut process);
    // A process group of its own, so the whole tree can be killed on timeout.
    crate::sys::detach(&mut process);
    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(error) => {
            let shell = process
                .as_std()
                .get_program()
                .to_string_lossy()
                .into_owned();
            captured
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .append(&format!(
                    "\nError: spawn {shell} {}",
                    crate::sys::error_code(&error)
                ));
            return finish(false, None, false);
        }
    };
    let pid = child.id();
    let readers = {
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let out = Arc::clone(&captured);
        let err = Arc::clone(&captured);
        async move {
            tokio::join!(
                async move {
                    if let Some(stream) = stdout {
                        pump(stream, out).await;
                    }
                },
                async move {
                    if let Some(stream) = stderr {
                        pump(stream, err).await;
                    }
                }
            );
        }
    };
    // `close`: exited, and its output streams ended.
    let closed = async {
        let (status, ()) = tokio::join!(child.wait(), readers);
        status.ok().and_then(|status| status.code())
    };
    tokio::pin!(closed);
    tokio::select! {
        code = &mut closed => return finish(code == Some(0), code, false),
        () = tokio::time::sleep(options.timeout) => {}
    }
    if let Some(pid) = pid {
        kill_tree(pid);
    }
    // Killing is a request, not a completion: wait for the OS to have reaped it, which is what
    // lets a caller remove the directory it held, and no longer than the grace.
    match tokio::time::timeout(Duration::from_millis(KILL_GRACE_MS), &mut closed).await {
        Ok(code) => finish(false, code, true),
        Err(_) => finish(false, None, true),
    }
}

/// `execFileSync` with a timeout: its output, or `None` where it ran out of time and was killed.
pub(crate) fn output_within(
    mut command: std::process::Command,
    timeout: Option<Duration>,
) -> std::io::Result<Option<Output>> {
    let Some(limit) = timeout else {
        return command.output().map(Some);
    };
    let run = run_within(&mut command, limit)?;
    Ok((!run.timed_out)
        .then_some(())
        .and(run.status.map(|status| Output {
            status,
            stdout: run.stdout,
            stderr: run.stderr,
        })))
}

/// What a synchronous run came to.
pub(crate) struct SyncRun {
    pub status: Option<std::process::ExitStatus>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
}

/// Runs `command` with its stdout and stderr captured, killing it at `limit`.
pub(crate) fn run_within(
    command: &mut std::process::Command,
    limit: Duration,
) -> std::io::Result<SyncRun> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let drain = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut stream) = stream {
                let _ = stream.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = drain(
        child
            .stdout
            .take()
            .map(|stream| Box::new(stream) as Box<dyn Read + Send>),
    );
    let stderr = drain(
        child
            .stderr
            .take()
            .map(|stream| Box::new(stream) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + limit;
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= deadline {
            timed_out = true;
            let _ = child.kill();
            break child.wait().ok();
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    Ok(SyncRun {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
        timed_out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_tail_and_says_how_much_went() {
        assert_eq!(truncate_head("abc", 3), ("abc".to_string(), false));
        assert_eq!(
            truncate_head("abcdef", 2),
            (
                "[... 4 earlier characters omitted ...]\nef".to_string(),
                true
            )
        );
        // Lengths in UTF-16 code units, as JavaScript counts them.
        assert_eq!(
            truncate_head("😀😀", 2),
            (
                "[... 2 earlier characters omitted ...]\n😀".to_string(),
                true
            )
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn runs_a_command_line_and_reports_how_it_ended() {
        let options = RunCommandOptions {
            cwd: std::env::temp_dir(),
            timeout: Duration::from_secs(10),
            max_output_chars: 1_000,
        };
        let passed = run_command("echo out; echo err >&2", &options).await;
        assert!(passed.ok);
        assert_eq!(passed.exit_code, Some(0));
        assert!(passed.output.contains("out") && passed.output.contains("err"));
        let failed = run_command("exit 3", &options).await;
        assert_eq!((failed.ok, failed.exit_code), (false, Some(3)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kills_the_whole_tree_at_the_timeout() {
        let options = RunCommandOptions {
            cwd: std::env::temp_dir(),
            timeout: Duration::from_millis(300),
            max_output_chars: 1_000,
        };
        let began = Instant::now();
        let outcome = run_command("sleep 600 & sleep 600; wait", &options).await;
        assert!(outcome.timed_out);
        assert!(!outcome.ok);
        assert_eq!(outcome.exit_code, None);
        assert!(began.elapsed() < Duration::from_secs(5));
    }
}
