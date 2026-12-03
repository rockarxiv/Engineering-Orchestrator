//! Whether the runtime EO resolved is signed in (`runtimes/auth.ts`, EO-82): the probe, what each
//! CLI's answer means, and the short-lived cache in front of it.
//!
//! The question goes to the binary dispatch would spawn — `claude auth status --json`,
//! `codex login status` — and `unknown` never collapses to `signed_out`. A key EO holds for
//! Claude is the answer without asking (EO-84). Answers are kept for fifteen seconds per
//! provider, executable and stored key; a question asked while one is being probed joins it; and
//! an invalidation drops both and bumps the provider's generation, so a probe that was running
//! is not written back over the cache when it lands.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Map, Value, json};
use tokio::io::AsyncReadExt;
use tokio::sync::oneshot;

use super::catalog::{RUNTIMES, Runtime};
use super::matchers;
use crate::core::timers::Timers;
use crate::ported::js_trim;

/// `AUTH_PROBE_ARGV`.
pub fn probe_argv(runtime: Runtime) -> &'static [&'static str] {
    match runtime {
        Runtime::Claude => &["auth", "status", "--json"],
        Runtime::Codex => &["login", "status"],
    }
}

/// `PROBE_ENV`.
const PROBE_ENV: [(&str, &str); 4] = [
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
    ("PAGER", "cat"),
    ("GIT_TERMINAL_PROMPT", "0"),
];

/// `PROBE_TIMEOUT_MS`.
pub const PROBE_TIMEOUT_MS: u64 = 15_000;

/// `AUTH_CACHE_TTL_MS`.
pub const AUTH_CACHE_TTL_MS: i64 = 15_000;

/// `execFile`'s `maxBuffer`.
const MAX_BUFFER: usize = 1024 * 1024;

/// `AuthProbeResult`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeResult {
    pub ok: bool,
    pub stdout: String,
    pub error: String,
    pub not_found: bool,
}

/// `UNASKED`: EO has not asked yet.
pub fn unasked() -> Value {
    json!({ "state": "unknown", "method": null, "kind": "unknown", "storedKey": false, "account": null, "problem": null })
}

fn unknown_auth(problem: String) -> Value {
    json!({ "state": "unknown", "method": null, "kind": "unknown", "storedKey": false, "account": null, "problem": problem })
}

/// `storedKeyAuth()`.
fn stored_key_auth() -> Value {
    json!({ "state": "signed_in", "method": "API key", "kind": "api_key", "storedKey": true, "account": null, "problem": null })
}

/// `authKindOf(...said)`.
pub fn auth_kind_of(said: &[Option<&str>]) -> &'static str {
    let text = said
        .iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        return "unknown";
    }
    if matchers::api_key_method(&text) {
        return "api_key";
    }
    if matchers::subscription_method(&text) {
        "subscription"
    } else {
        "unknown"
    }
}

/// `text(value)`: a string with something in it, trimmed.
fn text(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) if !js_trim(text).is_empty() => Some(js_trim(text).to_owned()),
        _ => None,
    }
}

/// `problemFrom(result, provider)`.
fn problem_from(result: &ProbeResult, runtime: Runtime) -> String {
    let command = format!("{} {}", runtime.label(), probe_argv(runtime).join(" "));
    if result.not_found {
        return format!("EO could not run `{command}` — the executable it resolved is not there.");
    }
    let said = if result.error.is_empty() {
        &result.stdout
    } else {
        &result.error
    };
    let tail = |said: &str| {
        if said.is_empty() {
            ".".to_owned()
        } else {
            format!(": {said}")
        }
    };
    if !result.ok {
        return format!("`{command}` failed{}", tail(said));
    }
    format!(
        "EO could not make sense of what `{command}` answered{}",
        tail(said)
    )
}

/// `readClaudeAuth(result)`.
pub fn read_claude_auth(result: &ProbeResult) -> Value {
    let parsed: Option<Map<String, Value>> = if result.stdout.is_empty() {
        None
    } else {
        match serde_json::from_str(&result.stdout) {
            Ok(Value::Object(fields)) => Some(fields),
            _ => None,
        }
    };
    let field = |name: &str| parsed.as_ref().and_then(|fields| fields.get(name));
    let Some(Value::Bool(logged_in)) = field("loggedIn") else {
        return unknown_auth(problem_from(result, Runtime::Claude));
    };
    let method = text(field("authMethod"))
        .or_else(|| text(field("apiProvider")))
        .or_else(|| text(field("subscriptionType")));
    let kind = if *logged_in {
        auth_kind_of(&[
            text(field("authMethod")).as_deref(),
            text(field("apiProvider")).as_deref(),
            text(field("subscriptionType")).as_deref(),
        ])
    } else {
        "unknown"
    };
    json!({
        "state": if *logged_in { "signed_in" } else { "signed_out" },
        "method": method,
        "kind": kind,
        "storedKey": false,
        "account": text(field("email")).or_else(|| text(field("orgName"))),
        "problem": null,
    })
}

/// `readCodexAuth(result)`.
pub fn read_codex_auth(result: &ProbeResult) -> Value {
    let said = [result.stdout.as_str(), result.error.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if !said.is_empty() && matchers::codex_signed_out(&said) {
        return json!({ "state": "signed_out", "method": null, "kind": "unknown", "storedKey": false, "account": null, "problem": null });
    }
    if matchers::codex_api_key_configured(&said) {
        return json!({ "state": "signed_in", "method": "API key", "kind": "api_key", "storedKey": false, "account": null, "problem": null });
    }
    let Some(method) = matchers::codex_signed_in(&said) else {
        return unknown_auth(problem_from(result, Runtime::Codex));
    };
    let account = matchers::email(&said);
    let mut method = method.unwrap_or_default();
    // `.replace(account ?? "", "")`: the first occurrence only.
    if let Some(account) = &account
        && let Some(at) = method.find(account.as_str())
    {
        method.replace_range(at..at + account.len(), "");
    }
    let method = matchers::trim_method(&method);
    let method = text(Some(&Value::String(method)));
    let kind = auth_kind_of(&[method.as_deref()]);
    json!({ "state": "signed_in", "method": method, "kind": kind, "storedKey": false, "account": account, "problem": null })
}

/// How `execFile` would have run the probe: the CLI's own words, captured even on failure, with
/// "the binary is not there" kept apart from "the binary said no".
pub async fn run_probe(command: &str, args: &[&str], timers: &dyn Timers) -> ProbeResult {
    let mut process = tokio::process::Command::new(command);
    process
        .args(args)
        .envs(PROBE_ENV)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    eo_process::sys::hide_window(&mut process);
    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(error) => {
            let code = eo_process::sys::error_code(&error);
            return ProbeResult {
                ok: false,
                stdout: String::new(),
                error: format!("spawn {command} {code}"),
                not_found: error.kind() == std::io::ErrorKind::NotFound,
            };
        }
    };
    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    // execFile leaves stdin a pipe nobody writes to; it is kept open as long as the child runs.
    let stdin = child.stdin.take();
    let read = |stream: Option<tokio::process::ChildStdout>| async move {
        let mut bytes = Vec::new();
        if let Some(mut stream) = stream {
            let _ = (&mut stream)
                .take(MAX_BUFFER as u64 + 1)
                .read_to_end(&mut bytes)
                .await;
        }
        bytes
    };
    let read_err = |stream: Option<tokio::process::ChildStderr>| async move {
        let mut bytes = Vec::new();
        if let Some(mut stream) = stream {
            let _ = (&mut stream)
                .take(MAX_BUFFER as u64 + 1)
                .read_to_end(&mut bytes)
                .await;
        }
        bytes
    };
    let finished = async {
        let (out, err) = tokio::join!(read(stdout), read_err(stderr));
        // Past `maxBuffer` Node ends the child rather than read on.
        if (out.len() > MAX_BUFFER || err.len() > MAX_BUFFER)
            && let Some(pid) = pid
        {
            let _ = eo_process::sys::signal(i64::from(pid), eo_process::Signal::Term);
        }
        let status = child.wait().await.ok();
        (out, err, status)
    };
    tokio::pin!(finished);
    let timeout = timers.sleep(PROBE_TIMEOUT_MS);
    let (out, err, status, timed_out) = tokio::select! {
        (out, err, status) = &mut finished => (out, err, status, false),
        () = timeout => {
            // `killSignal: "SIGTERM"`, and then the exit it causes.
            if let Some(pid) = pid {
                let _ = eo_process::sys::signal(i64::from(pid), eo_process::Signal::Term);
            }
            let (out, err, status) = finished.await;
            (out, err, status, true)
        }
    };
    drop(stdin);
    let over = out.len() > MAX_BUFFER || err.len() > MAX_BUFFER;
    let stdout_text = String::from_utf8_lossy(&out[..out.len().min(MAX_BUFFER)]).into_owned();
    let stderr_text = String::from_utf8_lossy(&err[..err.len().min(MAX_BUFFER)]).into_owned();
    let succeeded = !timed_out && !over && status.is_some_and(|status| status.success());
    let message = if succeeded {
        String::new()
    } else if over {
        let stream = if out.len() > MAX_BUFFER {
            "stdout"
        } else {
            "stderr"
        };
        format!("{stream} maxBuffer length exceeded")
    } else {
        // `Command failed: <file> <args>\n<stderr>`, which is only read when stderr was blank.
        format!(
            "Command failed: {command} {}\n{stderr_text}",
            args.join(" ")
        )
    };
    let trimmed_error = js_trim(&stderr_text);
    ProbeResult {
        ok: succeeded,
        stdout: js_trim(&stdout_text).to_owned(),
        error: if trimmed_error.is_empty() {
            message
        } else {
            trimmed_error.to_owned()
        },
        not_found: false,
    }
}

/// `probeRuntimeAuth(options)`: the probe, once, unconditionally.
pub async fn probe_runtime_auth(
    runtime: Runtime,
    executable_path: Option<&str>,
    stored_key: bool,
    timers: &dyn Timers,
) -> Value {
    if runtime == Runtime::Claude && stored_key {
        return stored_key_auth();
    }
    let path = match executable_path {
        Some(path) if !js_trim(path).is_empty() => path,
        _ => {
            return unknown_auth(format!(
                "EO has no {} executable to ask — nothing is installed and no executable path is set.",
                runtime.label()
            ));
        }
    };
    let result = run_probe(path, probe_argv(runtime), timers).await;
    match runtime {
        Runtime::Claude => read_claude_auth(&result),
        Runtime::Codex => read_codex_auth(&result),
    }
}

/// `cacheKey(provider, executablePath, storedKey)`.
fn cache_key(runtime: Runtime, executable_path: Option<&str>, stored_key: bool) -> String {
    format!(
        "{}\u{0}{}\u{0}{}",
        runtime.id(),
        executable_path.unwrap_or(""),
        if stored_key { "key" } else { "" }
    )
}

/// A probe others may join: the answer, sent to everyone who asked while it ran.
struct Asking {
    waiting: RefCell<Vec<oneshot::Sender<Value>>>,
}

/// The cache, on the actor.
#[derive(Default)]
pub struct AuthCache {
    answers: RefCell<HashMap<String, (i64, Value)>>,
    asking: RefCell<HashMap<String, Rc<Asking>>>,
    generations: RefCell<HashMap<Runtime, u64>>,
}

impl AuthCache {
    fn generation(&self, runtime: Runtime) -> u64 {
        self.generations
            .borrow()
            .get(&runtime)
            .copied()
            .unwrap_or(0)
    }

    /// `cachedRuntimeAuth`: the last answer, without asking again; unasked when there is none
    /// fresh.
    pub fn cached(
        &self,
        runtime: Runtime,
        executable_path: Option<&str>,
        stored_key: bool,
        now: i64,
    ) -> Value {
        let key = cache_key(runtime, executable_path, stored_key);
        match self.answers.borrow().get(&key) {
            Some((at, answer)) if now - at < AUTH_CACHE_TTL_MS => answer.clone(),
            _ => unasked(),
        }
    }

    /// `runtimeAuth`: from the cache when fresh, joined when a probe is running, and asked of
    /// the binary otherwise.
    pub fn runtime_auth(
        self: &Rc<Self>,
        runtime: Runtime,
        executable_path: Option<String>,
        stored_key: bool,
        core: &Rc<crate::core::Core>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Value>>> {
        let key = cache_key(runtime, executable_path.as_deref(), stored_key);
        let now = core.clock.now_ms();
        if let Some((at, answer)) = self.answers.borrow().get(&key)
            && now - at < AUTH_CACHE_TTL_MS
        {
            let answer = answer.clone();
            return Box::pin(async move { answer });
        }
        let (answer, answered) = oneshot::channel();
        let pending = self.asking.borrow().get(&key).cloned();
        if let Some(pending) = pending {
            pending.waiting.borrow_mut().push(answer);
            return Box::pin(async move { answered.await.unwrap_or_else(|_| unasked()) });
        }
        let asking = Rc::new(Asking {
            waiting: RefCell::new(vec![answer]),
        });
        self.asking
            .borrow_mut()
            .insert(key.clone(), Rc::clone(&asking));
        let generation = self.generation(runtime);
        let cache = Rc::clone(self);
        let core = Rc::clone(core);
        tokio::task::spawn_local(async move {
            let busy = core.busy();
            let answer = probe_runtime_auth(
                runtime,
                executable_path.as_deref(),
                stored_key,
                &*core.timers,
            )
            .await;
            if cache.generation(runtime) == generation {
                cache
                    .answers
                    .borrow_mut()
                    .insert(key.clone(), (core.clock.now_ms(), answer.clone()));
            }
            let owns_slot = cache
                .asking
                .borrow()
                .get(&key)
                .is_some_and(|slot| Rc::ptr_eq(slot, &asking));
            if owns_slot {
                cache.asking.borrow_mut().remove(&key);
            }
            for waiting in asking.waiting.borrow_mut().drain(..) {
                let _ = waiting.send(answer.clone());
            }
            drop(busy);
        });
        Box::pin(async move { answered.await.unwrap_or_else(|_| unasked()) })
    }

    /// `invalidateRuntimeAuth(provider?)`, without telling anyone: the runtimes it forgot, for
    /// the caller to announce.
    pub fn invalidate(&self, runtime: Option<Runtime>) -> Vec<Runtime> {
        let runtimes: Vec<Runtime> = runtime.map_or_else(|| RUNTIMES.to_vec(), |one| vec![one]);
        {
            let mut generations = self.generations.borrow_mut();
            for one in &runtimes {
                *generations.entry(*one).or_insert(0) += 1;
            }
        }
        match runtime {
            None => {
                self.answers.borrow_mut().clear();
                self.asking.borrow_mut().clear();
            }
            Some(one) => {
                let prefix = format!("{}\u{0}", one.id());
                self.answers
                    .borrow_mut()
                    .retain(|key, _| !key.starts_with(&prefix));
                self.asking
                    .borrow_mut()
                    .retain(|key, _| !key.starts_with(&prefix));
            }
        }
        runtimes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(ok: bool, stdout: &str, error: &str) -> ProbeResult {
        ProbeResult {
            ok,
            stdout: stdout.into(),
            error: error.into(),
            not_found: false,
        }
    }

    #[test]
    fn claude_s_json_is_trusted_over_its_exit() {
        let signed_in = read_claude_auth(&result(
            true,
            r#"{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"someone@example.com","subscriptionType":"max"}"#,
            "",
        ));
        assert_eq!(
            signed_in,
            json!({ "state": "signed_in", "method": "claude.ai", "kind": "subscription", "storedKey": false, "account": "someone@example.com", "problem": null })
        );
        let out = read_claude_auth(&result(false, r#"{"loggedIn":false}"#, "nope"));
        assert_eq!(out["state"], "signed_out");
        let unknown = read_claude_auth(&result(false, "", ""));
        assert_eq!(
            unknown["problem"],
            "`Claude Code auth status --json` failed."
        );
        let console = read_claude_auth(&result(
            true,
            r#"{"loggedIn":true,"authMethod":"console","subscriptionType":"max"}"#,
            "",
        ));
        assert_eq!(console["kind"], "api_key");
    }

    #[test]
    fn codex_s_sentences_are_read_signed_out_first() {
        assert_eq!(
            read_codex_auth(&result(true, "Logged in using ChatGPT", ""))["method"],
            "ChatGPT"
        );
        assert_eq!(
            read_codex_auth(&result(false, "", "Not logged in"))["state"],
            "signed_out"
        );
        let email = read_codex_auth(&result(true, "Logged in as a@b.co (ChatGPT Plus)", ""));
        assert_eq!(email["account"], "a@b.co");
        assert_eq!(email["method"], "ChatGPT Plus");
        assert_eq!(email["kind"], "subscription");
        let key = read_codex_auth(&result(
            true,
            "API key configured - sk-abc\nAuthentication is checked when you send a request.",
            "",
        ));
        assert_eq!(key["kind"], "api_key");
        let odd = read_codex_auth(&result(true, "hello", ""));
        assert_eq!(
            odd["problem"],
            "EO could not make sense of what `Codex login status` answered: hello"
        );
    }
}
