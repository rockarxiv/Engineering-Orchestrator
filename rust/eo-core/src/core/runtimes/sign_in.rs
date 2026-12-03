//! Signing a runtime in without a terminal (`runtimes/signIn.ts`, EO-83, EO-84, EO-665): the
//! CLI's own login spawned against the binary `runtime:status` resolves, its output read for the
//! URL (and Codex's device code), the code Claude's fallback page shows handed to its stdin, and
//! the exit waited on, or the child killed. Codex's API key is piped to `codex login
//! --with-api-key`; Claude's is stored by EO ([`super::status`]).
//!
//! Nothing here writes into `~/.claude` or `~/.codex`: every credential is written by the CLI that
//! owns it. Both Codex browser paths delete `~/.codex/auth.json` on the way in, so starting or
//! abandoning one forgets the cached answer, as the TypeScript does (the pinned decision on
//! EO-81: EO says so in the dialog and restores nothing behind the CLI's back).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use eo_process::EndableProcess;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch};

use super::Inner;
use super::catalog::Runtime;
use super::matchers;
use crate::ported::js_trim;

/// `SignInFlow`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Flow {
    pub argv: &'static [&'static str],
    pub needs_code: bool,
    pub cli_opens_browser: bool,
    pub prints_verification_code: bool,
}

/// `SIGN_IN_FLOWS[provider][mode]`.
fn flow(runtime: Runtime, mode: &str) -> Option<Flow> {
    Some(match (runtime, mode) {
        (Runtime::Claude, "browser") => Flow {
            argv: &["auth", "login"],
            needs_code: true,
            cli_opens_browser: true,
            prints_verification_code: false,
        },
        (Runtime::Claude, "console") => Flow {
            argv: &["auth", "login", "--console"],
            needs_code: true,
            cli_opens_browser: true,
            prints_verification_code: false,
        },
        (Runtime::Codex, "browser") => Flow {
            argv: &["login"],
            needs_code: false,
            cli_opens_browser: false,
            prints_verification_code: false,
        },
        (Runtime::Codex, "device") => Flow {
            argv: &["login", "--device-auth"],
            needs_code: false,
            cli_opens_browser: false,
            prints_verification_code: true,
        },
        _ => return None,
    })
}

/// `MODE_NAMES`.
fn mode_name(mode: &str) -> &str {
    match mode {
        "device" => "device-code",
        "console" => "Anthropic Console",
        other => other,
    }
}

/// `SIGN_IN_ENV`.
const SIGN_IN_ENV: [(&str, &str); 5] = [
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
    ("FORCE_COLOR", "0"),
    ("PAGER", "cat"),
    ("GIT_TERMINAL_PROMPT", "0"),
];

/// `URL_TIMEOUT_MS`.
const URL_TIMEOUT_MS: u64 = 30_000;
/// `CODE_GRACE_MS`.
const CODE_GRACE_MS: u64 = 2_000;
/// `COMPLETION_TIMEOUT_MS`.
const COMPLETION_TIMEOUT_MS: u64 = 5 * 60_000;
/// `API_KEY_TIMEOUT_MS`.
const API_KEY_TIMEOUT_MS: u64 = 60_000;
/// `API_KEY_ARGV`.
const API_KEY_ARGV: &[&str] = &["login", "--with-api-key"];

/// `SignInExit`: how the child exited, or that it never started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Exit {
    pub code: Option<i32>,
    pub signal: Option<String>,
    pub error: Option<String>,
}

/// What the child's input is told.
enum Stdin {
    Write(Vec<u8>),
    Close,
}

/// A running sign-in's child (`SignInProcess`): what it printed, its stdin, and its exit.
pub(crate) struct Child {
    process: Option<Arc<eo_process::ChildProcess>>,
    transcript: RefCell<String>,
    stdin: mpsc::UnboundedSender<Stdin>,
    exit: watch::Receiver<Option<Exit>>,
    /// Told after each chunk is added to the transcript, for a reader waiting on the URL.
    output: watch::Receiver<u64>,
}

impl Child {
    /// `child.write(text)`.
    fn write(&self, text: &str) {
        let _ = self.stdin.send(Stdin::Write(text.as_bytes().to_vec()));
    }

    /// `child.closeStdin()`.
    fn close_stdin(&self) {
        let _ = self.stdin.send(Stdin::Close);
    }

    /// `child.kill()`: SIGTERM, never to a process already collected.
    fn kill(&self) {
        if let Some(process) = &self.process {
            process.kill(eo_process::Signal::Term);
        }
    }

    fn transcript(&self) -> String {
        self.transcript.borrow().clone()
    }

    /// `await child.exit`.
    async fn exited(&self) -> Exit {
        let mut exit = self.exit.clone();
        loop {
            if let Some(exit) = exit.borrow_and_update().clone() {
                return exit;
            }
            if exit.changed().await.is_err() {
                return Exit {
                    code: None,
                    signal: None,
                    error: Some("the sign-in's process could not be watched".into()),
                };
            }
        }
    }
}

/// A sign-in in progress (`Session`).
pub(crate) struct Session {
    id: String,
    runtime: Runtime,
    flow: Flow,
    child: Rc<Child>,
    /// Set by `cancelSignIn`, so the exit that follows is a cancellation and not a failure.
    cancelled: Cell<bool>,
}

/// Node's `StringDecoder` for one stream: a character split across two reads is held until it is
/// whole; an invalid sequence is U+FFFD.
#[derive(Default)]
struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    fn decode(&mut self, chunk: &[u8]) -> String {
        self.pending.extend_from_slice(chunk);
        let mut out = String::new();
        let mut rest: &[u8] = &self.pending;
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    out.push_str(text);
                    rest = &[];
                    break;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    out.push_str(&String::from_utf8_lossy(&rest[..valid]));
                    match error.error_len() {
                        Some(length) => {
                            out.push('\u{fffd}');
                            rest = &rest[valid + length..];
                        }
                        None => {
                            rest = &rest[valid..];
                            break;
                        }
                    }
                }
            }
        }
        self.pending = rest.to_vec();
        out
    }

    fn end(&mut self) -> String {
        if self.pending.is_empty() {
            String::new()
        } else {
            self.pending.clear();
            "\u{fffd}".to_owned()
        }
    }
}

/// `createSignInSpawner()(command, args)`: no shell, stdin a pipe, both output streams read, the
/// window hidden.
fn spawn(command: &str, args: &[&str]) -> Rc<Child> {
    let (exit_sender, exit) = watch::channel(None);
    let (output_sender, output) = watch::channel(0_u64);
    let (stdin_sender, mut stdin_receiver) = mpsc::unbounded_channel::<Stdin>();
    let mut process = tokio::process::Command::new(command);
    process
        .args(args)
        .envs(SIGN_IN_ENV)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    eo_process::sys::hide_window(&mut process);
    let mut spawned = match process.spawn() {
        Ok(spawned) => spawned,
        Err(error) => {
            let _ = exit_sender.send(Some(Exit {
                code: None,
                signal: None,
                error: Some(format!(
                    "spawn {command} {}",
                    eo_process::sys::error_code(&error)
                )),
            }));
            return Rc::new(Child {
                process: None,
                transcript: RefCell::new(String::new()),
                stdin: stdin_sender,
                exit,
                output,
            });
        }
    };
    let stdout = spawned.stdout.take();
    let stderr = spawned.stderr.take();
    let mut stdin = spawned.stdin.take();
    let process = eo_process::ChildProcess::new(spawned);
    let child = Rc::new(Child {
        process: Some(Arc::clone(&process)),
        transcript: RefCell::new(String::new()),
        stdin: stdin_sender,
        exit,
        output,
    });
    // stdin, written in order; an unwritable one is not worth anything but the exit that says so.
    tokio::task::spawn_local(async move {
        while let Some(message) = stdin_receiver.recv().await {
            match message {
                Stdin::Write(bytes) => {
                    if let Some(pipe) = stdin.as_mut()
                        && pipe.write_all(&bytes).await.is_err()
                    {
                        stdin = None;
                    }
                }
                Stdin::Close => {
                    if let Some(mut pipe) = stdin.take() {
                        let _ = pipe.shutdown().await;
                    }
                }
            }
        }
    });
    let output_sender = Rc::new(output_sender);
    let read = |mut stream: Box<dyn tokio::io::AsyncRead + Unpin>| {
        let child = Rc::downgrade(&child);
        let told = Rc::clone(&output_sender);
        async move {
            let mut decoder = Utf8Stream::default();
            let mut buffer = vec![0_u8; 65_536];
            loop {
                let read = stream.read(&mut buffer).await.unwrap_or(0);
                let text = if read == 0 {
                    decoder.end()
                } else {
                    decoder.decode(&buffer[..read])
                };
                if !text.is_empty()
                    && let Some(child) = child.upgrade()
                {
                    // `transcript += String(chunk).replace(ANSI, "")`, then a look.
                    child
                        .transcript
                        .borrow_mut()
                        .push_str(&matchers::strip_ansi(&text));
                    told.send_modify(|count| *count += 1);
                }
                if read == 0 {
                    break;
                }
            }
        }
    };
    let out = stdout.map(|stream| read(Box::new(stream)));
    let err = stderr.map(|stream| read(Box::new(stream)));
    tokio::task::spawn_local(async move {
        let streams = async {
            if let Some(out) = out {
                out.await;
            }
        };
        let errors = async {
            if let Some(err) = err {
                err.await;
            }
        };
        let mut exited = process.exit_watch();
        let ended = async {
            while !*exited.borrow_and_update() {
                if exited.changed().await.is_err() {
                    break;
                }
            }
        };
        // `close`: exited, and both streams ended.
        tokio::join!(streams, errors, ended);
        let status = process.status();
        let _ = exit_sender.send(Some(Exit {
            code: status.as_ref().and_then(|status| status.code),
            signal: status.and_then(|status| status.signal),
            error: None,
        }));
    });
    child
}

/// `said(transcript)`: what the CLI printed, preferred over anything EO could say about it.
fn said(transcript: &str) -> String {
    let trimmed = js_trim(transcript);
    if trimmed.is_empty() {
        String::new()
    } else {
        format!(" It printed:\n{trimmed}")
    }
}

/// `failedStart(problem, transcript, flow)`.
fn failed_start(problem: String, transcript: &str, flow: Option<Flow>) -> Value {
    json!({
        "ok": false,
        "sessionId": null,
        "url": null,
        "verificationCode": null,
        "needsCode": flow.is_some_and(|flow| flow.needs_code),
        "cliOpensBrowser": flow.is_some_and(|flow| flow.cli_opens_browser),
        "opened": false,
        "transcript": transcript,
        "problem": problem,
    })
}

/// What the wait for a URL ended with.
enum Found {
    Url { url: String, code: Option<String> },
    Problem(String),
}

/// `withoutSecret(transcript, secret)`.
fn without_secret(transcript: &str, secret: &str) -> String {
    if secret.is_empty() {
        return transcript.to_owned();
    }
    transcript.replace(secret, "«api key»")
}

/// `exit.signal !== null ? "was killed (…)" : "exited with code …"`.
fn why(exit: &Exit) -> String {
    match &exit.signal {
        Some(signal) => format!("was killed ({signal})"),
        None => format!(
            "exited with code {}",
            exit.code
                .map_or_else(|| "unknown".to_owned(), |code| code.to_string())
        ),
    }
}

impl Inner {
    /// `startSignIn`: the CLI's login begun, and waited on only as far as its URL.
    pub(crate) async fn start_sign_in(&self, args: &Value) -> Result<Value, String> {
        let runtime = Runtime::of(args["provider"].as_str().unwrap_or_default())
            .ok_or("not a managed provider")?;
        let mode = args["mode"].as_str().unwrap_or("browser");
        let label = runtime.label();
        let target = self.auth_target(runtime, args["executablePath"].as_str())?;
        let Some(flow) = flow(runtime, mode) else {
            return Ok(failed_start(
                format!("{label} has no {} sign-in.", mode_name(mode)),
                "",
                None,
            ));
        };
        let executable = target
            .as_deref()
            .map(js_trim)
            .unwrap_or_default()
            .to_owned();
        if executable.is_empty() {
            return Ok(failed_start(
                format!(
                    "EO has no {label} executable to sign in with — nothing is installed and no executable path is set."
                ),
                "",
                None,
            ));
        }
        // A previous attempt holds the child's listener, and Codex's is a fixed port.
        self.cancel_sign_ins_for(runtime);
        // Both Codex login paths delete `~/.codex/auth.json` before the flow completes.
        self.invalidate_and_announce(Some(runtime));

        let core = self.core.upgrade().ok_or("EO's core has stopped")?;
        let child = spawn(&executable, flow.argv);
        let session = Rc::new(Session {
            id: core.ids.new_id(),
            runtime,
            flow,
            child: Rc::clone(&child),
            cancelled: Cell::new(false),
        });

        let found = {
            let mut output = child.output.clone();
            let mut exit = child.exit.clone();
            let url_timer = core.timers.sleep(URL_TIMEOUT_MS);
            tokio::pin!(url_timer);
            let mut code_timer: Option<(crate::core::timers::Sleep, String)> = None;
            // `look(final)`.
            let look = |is_final: bool,
                        code_timer: &mut Option<(crate::core::timers::Sleep, String)>|
             -> Option<Found> {
                let transcript = child.transcript();
                let url = matchers::find_sign_in_url(&transcript, !is_final)?;
                let code = if flow.prints_verification_code {
                    matchers::find_verification_code(&transcript)
                } else {
                    None
                };
                if flow.prints_verification_code && code.is_none() && !is_final {
                    if code_timer.is_none() {
                        *code_timer = Some((core.timers.sleep(CODE_GRACE_MS), url));
                    }
                    return None;
                }
                Some(Found::Url { url, code })
            };
            // Output already read before this looked.
            let mut found = if *output.borrow_and_update() > 0 {
                look(false, &mut code_timer)
            } else {
                None
            };
            let mut output_open = true;
            let mut exit_open = true;
            while found.is_none() {
                let grace = async {
                    match code_timer.as_mut() {
                        Some((timer, _)) => timer.as_mut().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    biased;
                    changed = output.changed(), if output_open => {
                        if changed.is_ok() {
                            found = look(false, &mut code_timer);
                        } else {
                            // The child's streams are gone; its exit says the rest.
                            output_open = false;
                        }
                    }
                    () = grace => {
                        let url = code_timer.take().map(|(_, url)| url).unwrap_or_default();
                        found = Some(Found::Url { url, code: matchers::find_verification_code(&child.transcript()) });
                    }
                    () = &mut url_timer => {
                        found = look(true, &mut code_timer).or_else(|| {
                            let transcript = child.transcript();
                            let printed = said(&transcript);
                            Some(Found::Problem(format!(
                                "{label} printed no sign-in URL within {} seconds.{}",
                                (URL_TIMEOUT_MS as f64 / 1000.0).round(),
                                if printed.is_empty() { " It printed nothing at all.".to_owned() } else { printed },
                            )))
                        });
                    }
                    changed = exit.changed(), if exit_open => {
                        let exited = if changed.is_ok() { exit.borrow().clone() } else { None };
                        if changed.is_err() {
                            exit_open = false;
                        }
                        if let Some(exited) = exited {
                            // Deliberately without a last look: a child that printed a URL and
                            // died has left nothing to finish the exchange with.
                            let because = exited.error.clone().unwrap_or_else(|| match &exited.signal {
                                Some(signal) => format!("it was killed ({signal})"),
                                None => format!("it exited with code {}", exited.code.map_or_else(|| "unknown".to_owned(), |code| code.to_string())),
                            });
                            found = Some(Found::Problem(format!(
                                "{label} stopped before the sign-in could start: {because}.{}",
                                said(&child.transcript())
                            )));
                        }
                    }
                }
            }
            found
        };
        let (url, code) = match found {
            Some(Found::Url { url, code }) => (url, code),
            Some(Found::Problem(problem)) => {
                child.kill();
                return Ok(failed_start(problem, &child.transcript(), Some(flow)));
            }
            None => return Err("the sign-in ended without an answer".into()),
        };
        // EO opens the page only where the CLI does not; the URL is on screen either way.
        let opened = if flow.cli_opens_browser {
            false
        } else {
            self.deps
                .machine
                .perform("openExternal", json!({ "url": url }));
            true
        };
        self.sessions.borrow_mut().push(Rc::clone(&session));
        Ok(json!({
            "ok": true,
            "sessionId": session.id,
            "url": url,
            "verificationCode": code,
            "needsCode": flow.needs_code,
            "cliOpensBrowser": flow.cli_opens_browser,
            "opened": opened,
            "transcript": child.transcript(),
            "problem": null,
        }))
    }

    fn session(&self, id: &str) -> Option<Rc<Session>> {
        self.sessions
            .borrow()
            .iter()
            .find(|session| session.id == id)
            .cloned()
    }

    fn forget_session(&self, id: &str) {
        self.sessions
            .borrow_mut()
            .retain(|session| session.id != id);
    }

    /// `submitSignInCode`: the code, when the flow takes one, and then the wait for the exit.
    pub(crate) async fn submit_sign_in_code(&self, args: &Value) -> Result<Value, String> {
        let id = args["sessionId"].as_str().unwrap_or_default();
        let Some(session) = self.session(id) else {
            let answer = json!({ "ok": false, "state": "failed", "transcript": "", "problem": "That sign-in is no longer running. Start it again." });
            self.deps.writer.push("config:changed", json!({}));
            return Ok(answer);
        };
        let label = session.runtime.label();
        let code = js_trim(args["code"].as_str().unwrap_or_default()).to_owned();
        if session.flow.needs_code && !code.is_empty() {
            session.child.write(&format!("{code}\n"));
        }
        let core = self.core.upgrade().ok_or("EO's core has stopped")?;
        let timeout = core.timers.sleep(COMPLETION_TIMEOUT_MS);
        drop(core);
        let exit = tokio::select! {
            exit = session.child.exited() => Some(exit),
            () = timeout => None,
        };
        self.forget_session(&session.id);
        self.invalidate_and_announce(Some(session.runtime));
        let transcript = session.child.transcript();
        let answer = match exit {
            None => {
                session.child.kill();
                json!({
                    "ok": false,
                    "state": "failed",
                    "transcript": transcript,
                    "problem": format!(
                        "{label} did not finish signing in within {} minutes, so EO stopped waiting.{}",
                        (COMPLETION_TIMEOUT_MS as f64 / 60_000.0).round(),
                        said(&transcript)
                    ),
                })
            }
            Some(_) if session.cancelled.get() => json!({
                "ok": false,
                "state": "cancelled",
                "transcript": transcript,
                "problem": format!("Sign-in was cancelled, so {label} is still signed out."),
            }),
            Some(Exit {
                error: Some(error), ..
            }) => json!({
                "ok": false,
                "state": "failed",
                "transcript": transcript,
                "problem": format!("EO could not run {label}: {error}"),
            }),
            Some(Exit { code: Some(0), .. }) => {
                // The CLI says it worked, so main code waiting on this runtime hears it (EO-795).
                self.signed_in(session.runtime);
                json!({ "ok": true, "state": "signed_in", "transcript": transcript, "problem": null })
            }
            Some(exit) => json!({
                "ok": false,
                "state": "failed",
                "transcript": transcript,
                "problem": format!("{label} {} without signing in.{}", why(&exit), said(&transcript)),
            }),
        };
        // The handler's: a cancelled sign-in has changed the machine as much as a finished one.
        self.deps.writer.push("config:changed", json!({}));
        Ok(answer)
    }

    /// `cancelSignIn(sessionId)`: marked, forgotten, killed.
    fn cancel_sign_in(&self, id: &str) -> bool {
        let Some(session) = self.session(id) else {
            return false;
        };
        session.cancelled.set(true);
        self.forget_session(id);
        session.child.kill();
        // Codex deleted its credentials on the way in.
        self.invalidate_and_announce(Some(session.runtime));
        true
    }

    /// `runtime:cancelSignIn`.
    pub(crate) fn cancel_sign_in_command(&self, args: &Value) -> Result<Value, String> {
        let cancelled = self.cancel_sign_in(args["sessionId"].as_str().unwrap_or_default());
        if cancelled {
            self.deps.writer.push("config:changed", json!({}));
        }
        Ok(json!({ "cancelled": cancelled }))
    }

    /// `cancelSignInsFor(provider)`.
    fn cancel_sign_ins_for(&self, runtime: Runtime) {
        let ids: Vec<String> = self
            .sessions
            .borrow()
            .iter()
            .filter(|session| session.runtime == runtime)
            .map(|session| session.id.clone())
            .collect();
        for id in ids {
            self.cancel_sign_in(&id);
        }
    }

    /// `signInWithRuntimeApiKey`: Codex's key to its CLI, Claude's to EO's keychain.
    pub(crate) async fn sign_in_with_api_key(&self, args: &Value) -> Result<Value, String> {
        let api_key = args["apiKey"].as_str().unwrap_or_default();
        let answer = if args["provider"] == "codex" {
            let target = self.auth_target(Runtime::Codex, args["executablePath"].as_str())?;
            let (ok, transcript, problem) = self.codex_api_key(target.as_deref(), api_key).await?;
            json!({ "ok": ok, "heldBy": if ok { Some("cli") } else { None }, "transcript": transcript, "problem": problem })
        } else {
            match self.store_api_key(js_trim(api_key)) {
                Err(reason) => {
                    json!({ "ok": false, "heldBy": null, "transcript": "", "problem": reason })
                }
                Ok(()) => {
                    // Signed in by something only EO knows about (EO-795).
                    self.signed_in(Runtime::Claude);
                    json!({ "ok": true, "heldBy": "eo", "transcript": "", "problem": null })
                }
            }
        };
        if answer["ok"] == true {
            self.deps.writer.push("config:changed", json!({}));
        }
        Ok(answer)
    }

    /// `signInWithApiKey({ provider: "codex", … })`: the key on stdin, the pipe closed, the exit
    /// waited for, and the key scrubbed from whatever the CLI printed.
    async fn codex_api_key(
        &self,
        executable: Option<&str>,
        api_key: &str,
    ) -> Result<(bool, String, Option<String>), String> {
        let label = Runtime::Codex.label();
        let executable = executable.map(js_trim).unwrap_or_default();
        if executable.is_empty() {
            return Ok((
                false,
                String::new(),
                Some(format!(
                    "EO has no {label} executable to sign in with — nothing is installed and no executable path is set."
                )),
            ));
        }
        let key = js_trim(api_key);
        if key.is_empty() {
            return Ok((
                false,
                String::new(),
                Some(format!(
                    "{label} needs an API key. Paste the one you want it to use."
                )),
            ));
        }
        self.cancel_sign_ins_for(Runtime::Codex);
        self.invalidate_and_announce(Some(Runtime::Codex));
        let child = spawn(executable, API_KEY_ARGV);
        child.write(&format!("{key}\n"));
        child.close_stdin();
        let core = self.core.upgrade().ok_or("EO's core has stopped")?;
        let timeout = core.timers.sleep(API_KEY_TIMEOUT_MS);
        drop(core);
        let exit = tokio::select! {
            exit = child.exited() => Some(exit),
            () = timeout => None,
        };
        self.invalidate_and_announce(Some(Runtime::Codex));
        let said = without_secret(&child.transcript(), key);
        let printed = |said: &str| {
            let trimmed = js_trim(said);
            if trimmed.is_empty() {
                String::new()
            } else {
                format!(" It printed:\n{trimmed}")
            }
        };
        Ok(match exit {
            None => {
                child.kill();
                let problem = format!(
                    "{label} did not finish within {} seconds, so EO stopped waiting.{}",
                    (API_KEY_TIMEOUT_MS as f64 / 1000.0).round(),
                    printed(&said)
                );
                (false, said, Some(problem))
            }
            Some(Exit {
                error: Some(error), ..
            }) => (
                false,
                said,
                Some(format!("EO could not run {label}: {error}")),
            ),
            Some(Exit { code: Some(0), .. }) => {
                self.signed_in(Runtime::Codex);
                (true, said, None)
            }
            Some(exit) => {
                let problem = format!(
                    "{label} {} without accepting the key.{}",
                    why(&exit),
                    printed(&said)
                );
                (false, said, Some(problem))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_split_character_waits_for_its_other_half() {
        let mut stream = Utf8Stream::default();
        let bytes = "é→".as_bytes();
        assert_eq!(stream.decode(&bytes[..1]), "");
        assert_eq!(stream.decode(&bytes[1..3]), "é");
        assert_eq!(stream.decode(&bytes[3..]), "→");
        assert_eq!(stream.decode(&[0xff, b'a']), "\u{fffd}a");
        assert_eq!(stream.decode(&[0xe2]), "");
        assert_eq!(stream.end(), "\u{fffd}");
    }

    #[test]
    fn the_key_never_comes_back_out() {
        assert_eq!(
            without_secret("x sk-1 y sk-1", "sk-1"),
            "x «api key» y «api key»"
        );
        assert_eq!(without_secret("x", ""), "x");
    }

    #[test]
    fn every_flow_is_the_typescript_s() {
        assert!(flow(Runtime::Codex, "console").is_none());
        assert!(flow(Runtime::Claude, "device").is_none());
        assert_eq!(
            flow(Runtime::Codex, "device").map(|flow| flow.argv),
            Some(&["login", "--device-auth"][..])
        );
        assert_eq!(mode_name("device"), "device-code");
    }
}
