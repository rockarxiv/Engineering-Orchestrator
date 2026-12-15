//! An agent's sandbox, answered by the core (rust/W8.md R2): `supervisor/agentSandbox.ts`'s
//! `withAgentSandbox` (EO-934), what a sandboxed turn is handed — what it may write, the
//! credential files and sign-in sockets it may not read, the variables it starts without
//! (`providers/sandboxCredentials.ts`) — and `providers/sandboxAvailability.ts`, whether the
//! backend's sandbox can start on this machine at all (EO-935), which `engine.withAgentSandbox`
//! asks before a sandboxed turn so a sandbox that cannot start refuses the run rather than running
//! it unsandboxed.
//!
//! Both backends are asked: Claude's sandbox on Linux is bubblewrap with socat, Codex's is the
//! bubblewrap it carries (invariant 12). Neither is established on Windows, which says so.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

use super::composition::{require_agent, require_item};
use super::run_supervisor::{Supervisor, text};
use super::seams::LocalFuture;
use crate::core::providers::engine::ManagedEnabledFn;

/// `FORGE_TOKEN_VARIABLES`.
pub const FORGE_TOKEN_VARIABLES: [&str; 6] = [
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
    "GITLAB_TOKEN",
    "GL_TOKEN",
];

/// `SIGN_IN_CHANNEL_VARIABLES`.
pub const SIGN_IN_CHANNEL_VARIABLES: [&str; 2] = ["SSH_AUTH_SOCK", "DBUS_SESSION_BUS_ADDRESS"];

const SEATBELT: &str = "/usr/bin/sandbox-exec";
const PROBE_TIMEOUT: Duration = Duration::from_millis(20_000);

/// What a sandbox's paths are read from: a variable of the environment, as `process.env` has it.
pub type Environment<'e> = &'e dyn Fn(&str) -> Option<String>;

/// This process's own environment.
pub fn process_environment(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
}

/// This process's home (`homedir()`).
pub fn process_home() -> String {
    std::env::home_dir()
        .map(|home| home.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A home and environment named in place of this process's (the replay of
/// `ported-composition.json`, which records them as the TypeScript read them).
#[derive(Clone, Debug, Default)]
pub struct Surroundings {
    pub home: String,
    pub variables: std::collections::HashMap<String, String>,
}

/// The variable, where it is set and not empty (`environment[name] || …`).
fn set(environment: Environment<'_>, name: &str) -> Option<String> {
    environment(name).filter(|value| !value.is_empty())
}

fn joined(base: &str, parts: &[&str]) -> String {
    let mut path = PathBuf::from(base);
    for part in parts {
        path.push(part);
    }
    path.to_string_lossy().into_owned()
}

/// `credentialFiles(home, environment)`.
pub fn credential_files(home: &str, environment: Environment<'_>) -> Vec<String> {
    let config = set(environment, "XDG_CONFIG_HOME").unwrap_or_else(|| joined(home, &[".config"]));
    let gh = set(environment, "GH_CONFIG_DIR").unwrap_or_else(|| joined(&config, &["gh"]));
    let glab =
        set(environment, "GLAB_CONFIG_DIR").unwrap_or_else(|| joined(&config, &["glab-cli"]));
    vec![
        joined(&gh, &["hosts.yml"]),
        joined(&glab, &["config.yml"]),
        joined(home, &[".git-credentials"]),
        joined(&config, &["git", "credentials"]),
        joined(home, &[".ssh"]),
    ]
}

/// `signInSockets(environment)`.
pub fn sign_in_sockets(environment: Environment<'_>) -> Vec<String> {
    let mut sockets = Vec::new();
    if let Some(agent) = set(environment, "SSH_AUTH_SOCK") {
        sockets.push(agent);
    }
    if let Some(runtime) = set(environment, "XDG_RUNTIME_DIR") {
        sockets.push(joined(&runtime, &["bus"]));
    }
    sockets
}

/// `agentSandboxFor(writable, home, environment)`.
pub fn agent_sandbox_for(writable: Vec<Value>, home: &str, environment: Environment<'_>) -> Value {
    let mut hidden = credential_files(home, environment);
    hidden.extend(sign_in_sockets(environment));
    let withheld: Vec<&str> = FORGE_TOKEN_VARIABLES
        .iter()
        .chain(SIGN_IN_CHANNEL_VARIABLES.iter())
        .copied()
        .collect();
    json!({ "writable": writable, "hidden": hidden, "withheld": withheld })
}

/// `withAgentSandbox(attachment, agent, cwd)`: the attachment with the sandbox a sandboxed agent
/// runs in, else as it was.
pub fn with_sandbox(
    attachment: &Value,
    agent: &Value,
    cwd: Option<&str>,
    home: &str,
    environment: Environment<'_>,
) -> Result<Value, String> {
    if !core_domain_rs::port::agent_sandboxed(agent.clone())? {
        return Ok(attachment.clone());
    }
    let writable = match attachment.get("sandboxWritable") {
        Some(Value::Null) | None => cwd.map_or_else(Vec::new, |cwd| vec![json!(cwd)]),
        Some(Value::Array(writable)) => writable.clone(),
        Some(other) => vec![other.clone()],
    };
    let mut attached = attachment.as_object().cloned().unwrap_or_default();
    attached.insert(
        "sandbox".into(),
        agent_sandbox_for(writable, home, environment),
    );
    Ok(Value::Object(attached))
}

/// `engine.withAgentSandbox`: the sandbox, and where it cannot start, the refusal that keeps the
/// turn from running unsandboxed. A prewarm (`checkSandbox: false`) is not checked: it never
/// launches a sandboxed turn.
pub fn with_agent_sandbox(
    supervisor: Rc<Supervisor>,
    runtime_root: String,
    managed_enabled: ManagedEnabledFn,
    surroundings: Option<Rc<Surroundings>>,
    args: Value,
) -> LocalFuture<Result<Value, String>> {
    Box::pin(async move {
        let agent = require_agent(&supervisor, &args["agentId"])?;
        let item = require_item(&supervisor, &args["itemId"])?;
        let attached = match &surroundings {
            Some(given) => with_sandbox(
                &args["attachment"],
                &agent,
                args["cwd"].as_str(),
                &given.home,
                &|name: &str| given.variables.get(name).cloned(),
            )?,
            None => with_sandbox(
                &args["attachment"],
                &agent,
                args["cwd"].as_str(),
                &process_home(),
                &process_environment,
            )?,
        };
        if attached.get("sandbox").is_none() || args["checkSandbox"] == false {
            return Ok(attached);
        }
        let mut running = agent.clone();
        if !item["previewAt"].is_null() {
            running["provider"] = json!("fake");
        }
        let provider = text(&running, "provider").to_owned();
        let configured = crate::core::providers::engine::configured_executable_path(&running);
        let answer = match crate::core::providers::engine::runtime_path_for(
            &provider,
            &runtime_root,
            managed_enabled.as_ref(),
            configured.as_deref(),
        ) {
            Ok(path) => sandbox_availability(&provider, path.as_deref()).await,
            Err(error) => Some(json!({
                "available": false,
                "reason": format!("EO could not check whether it can start: {}.", error.0),
                "fix": "Check again from the agent's settings.",
            })),
        };
        let Some(answer) = answer.filter(|answer| answer["available"] != true) else {
            return Ok(attached);
        };
        let name = text(&running, "name");
        let mut refused = attached.as_object().cloned().unwrap_or_default();
        refused.insert(
            "sandboxRefusal".into(),
            json!(format!(
                "{name} runs sandboxed, and its \"{provider}\" sandbox cannot start on this machine, so EO did not start the run: it never runs a sandboxed agent unsandboxed. {} {} Or turn the sandbox off in {name}'s settings. Nothing was sent to the backend.",
                text(&answer, "reason"),
                text(&answer, "fix"),
            )),
        );
        Ok(Value::Object(refused))
    })
}

fn backend_name(provider: &str) -> &'static str {
    if provider == "claude" {
        "Claude"
    } else {
        "Codex"
    }
}

fn unavailable(reason: String, fix: String) -> Option<Value> {
    Some(json!({ "available": false, "reason": reason, "fix": fix }))
}

/// `sandboxAvailability(provider, executablePath)`: whether this backend's sandbox can start here,
/// or `None` for a backend with no sandbox of its own (`fake`).
pub async fn sandbox_availability(provider: &str, executable_path: Option<&str>) -> Option<Value> {
    if provider != "claude" && provider != "codex" {
        return None;
    }
    let name = backend_name(provider);
    let platform = std::env::consts::OS;
    if cfg!(windows) {
        return unavailable(
            format!(
                "EO has not established {name}'s sandbox on Windows, so it does not run a sandboxed agent there."
            ),
            "Run this agent unsandboxed, or run it on Linux or macOS.".into(),
        );
    }
    if platform == "macos" {
        return if executable(Path::new(SEATBELT)) {
            Some(json!({ "available": true, "how": "macOS's Seatbelt (sandbox-exec)" }))
        } else {
            unavailable(
                format!("{SEATBELT} is missing, and {name}'s sandbox on macOS is Seatbelt."),
                "Repair or reinstall macOS, which ships it.".into(),
            )
        };
    }
    if platform != "linux" {
        return unavailable(
            format!("EO has not established {name}'s sandbox on {platform}."),
            "Run this agent unsandboxed, or run it on Linux or macOS.".into(),
        );
    }
    Some(if provider == "claude" {
        claude_on_linux().await
    } else {
        codex_on_linux(executable_path).await
    })
}

/// `isExecutable(path)`.
fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.exists()
    }
}

fn search_options() -> eo_process::search_path::SearchPathOptions {
    eo_process::search_path::SearchPathOptions::default()
}

/// The first executable of this name on the search PATH an agent is spawned with.
fn find_on_path(name: &str) -> Option<String> {
    eo_process::search_path::search_directories(&search_options())
        .into_iter()
        .map(|directory| Path::new(&directory).join(name))
        .find(|candidate| executable(candidate))
        .map(|found| found.to_string_lossy().into_owned())
}

/// A directory of its own for the check (`mkdtempSync(join(tmpdir(), "eo-sandbox-check-"))`).
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Option<Self> {
        let base = std::env::temp_dir();
        for attempt in 0..16u32 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.subsec_nanos());
            let path = base.join(format!(
                "eo-sandbox-check-{:x}{:x}{attempt}",
                std::process::id(),
                nanos
            ));
            if std::fs::create_dir(&path).is_ok() {
                return Some(Self(path));
            }
        }
        None
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `run(command, args, { cwd, env })`: `ok` is a zero exit within the time allowed; `output` is
/// what it wrote to stderr, then stdout.
async fn run(command: &str, args: &[&str], cwd: &Path, extra: &[(&str, String)]) -> (bool, String) {
    let mut process = tokio::process::Command::new(command);
    process
        .args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    for (name, value) in extra {
        process.env(name, value);
    }
    eo_process::sys::hide_window(&mut process);
    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(error) => {
            return (
                false,
                format!(
                    "\n\nspawn {command} {}",
                    eo_process::sys::error_code(&error)
                ),
            );
        }
    };
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let finished = async {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let read_out = async {
            if let Some(mut stream) = stdout {
                let _ = stream.read_to_end(&mut out).await;
            }
        };
        let read_err = async {
            if let Some(mut stream) = stderr {
                let _ = stream.read_to_end(&mut err).await;
            }
        };
        tokio::join!(read_out, read_err);
        let status = child.wait().await.ok();
        (out, err, status)
    };
    match tokio::time::timeout(PROBE_TIMEOUT, finished).await {
        Ok((out, err, status)) => {
            let ok = status.is_some_and(|status| status.success());
            let (out, err) = (String::from_utf8_lossy(&out), String::from_utf8_lossy(&err));
            let failed = if ok || !err.is_empty() {
                String::new()
            } else {
                format!("\nCommand failed: {command} {}\n", args.join(" "))
            };
            (ok, format!("{err}\n{out}{failed}"))
        }
        Err(_) => (false, String::new()),
    }
}

/// `said(output)`: the last two lines worth reading, cut at 300 characters.
fn said(output: &str) -> String {
    let lines: Vec<&str> = output
        .split('\n')
        .map(crate::ported::js_trim)
        .filter(|line| !line.is_empty() && !line.starts_with("WARNING:"))
        .collect();
    let last = lines[lines.len().saturating_sub(2)..].join(" ");
    if last.is_empty() {
        return ".".into();
    }
    let units: Vec<u16> = last.encode_utf16().collect();
    if units.len() > 300 {
        format!(": {}…", String::from_utf16_lossy(&units[..300]))
    } else {
        format!(": {last}")
    }
}

fn search_path() -> String {
    eo_process::search_path::search_path(&search_options())
}

async fn claude_on_linux() -> Value {
    let bwrap = find_on_path("bwrap");
    let socat = find_on_path("socat");
    let (Some(bwrap), Some(socat)) = (bwrap.clone(), socat.clone()) else {
        let missing: Vec<&str> = [
            bwrap.is_none().then_some("bubblewrap (bwrap)"),
            socat.is_none().then_some("socat"),
        ]
        .into_iter()
        .flatten()
        .collect();
        let packages: Vec<&str> = [
            bwrap.is_none().then_some("bubblewrap"),
            socat.is_none().then_some("socat"),
        ]
        .into_iter()
        .flatten()
        .collect();
        return json!({
            "available": false,
            "reason": format!(
                "Claude's sandbox on Linux needs bubblewrap and socat, and {} {} not installed on this machine.",
                missing.join(" and "),
                if missing.len() == 1 { "is" } else { "are" }
            ),
            "fix": format!(
                "Install {} (for example `sudo apt install {}`), then check again.",
                missing.join(" and "),
                packages.join(" ")
            ),
        });
    };
    let Some(scratch) = Scratch::new() else {
        return json!({
            "available": false,
            "reason": "EO could not check whether it can start: it could not make a directory for the check.",
            "fix": "Check again from the agent's settings.",
        });
    };
    let (ok, output) = run(
        &bwrap,
        &[
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--unshare-all",
            "--die-with-parent",
            "--",
            "true",
        ],
        &scratch.0,
        &[("PATH", search_path())],
    )
    .await;
    drop(scratch);
    if !ok {
        return json!({
            "available": false,
            "reason": format!("bubblewrap is installed but could not start a sandbox on this machine{}", said(&output)),
            "fix": "Allow unprivileged user namespaces for bubblewrap (a kernel setting or a security module such as AppArmor usually forbids them), then check again.",
        });
    }
    json!({ "available": true, "how": format!("bubblewrap ({bwrap}) and socat ({socat})") })
}

async fn codex_on_linux(executable_path: Option<&str>) -> Value {
    let missing = match executable_path {
        None => true,
        Some(path) => Path::new(path).is_absolute() && !executable(Path::new(path)),
    };
    let Some(path) = executable_path.filter(|_| !missing) else {
        let at = executable_path.map_or_else(String::new, |path| format!(" at {path}"));
        return json!({
            "available": false,
            "reason": format!("Codex is not installed{at}, so EO cannot start its sandbox to see whether it works here."),
            "fix": "Install Codex in Settings → Runtimes, then check again.",
        });
    };
    let Some(scratch) = Scratch::new() else {
        return json!({
            "available": false,
            "reason": "EO could not check whether it can start: it could not make a directory for the check.",
            "fix": "Check again from the agent's settings.",
        });
    };
    let home = scratch.0.to_string_lossy().into_owned();
    let (ok, output) = run(
        path,
        &["sandbox", "--", "true"],
        &scratch.0,
        &[("PATH", search_path()), ("CODEX_HOME", home)],
    )
    .await;
    drop(scratch);
    if !ok {
        return json!({
            "available": false,
            "reason": format!("Codex could not start its sandbox on this machine{}", said(&output)),
            "fix": "Allow unprivileged user namespaces (a kernel setting or a security module such as AppArmor usually forbids them; Codex does not sandbox under WSL1), then check again.",
        });
    }
    json!({ "available": true, "how": "Codex's bubblewrap, which it carries with it" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn said_keeps_the_last_two_lines_worth_reading() {
        assert_eq!(said("\n\n"), ".");
        assert_eq!(said("WARNING: x\nfirst\nsecond\nthird\n"), ": second third");
        let long = "x".repeat(400);
        assert_eq!(said(&long), format!(": {}…", "x".repeat(300)));
    }

    #[test]
    fn an_unsandboxed_agent_is_handed_its_attachment_unchanged() {
        let attachment = json!({ "cwd": "/w" });
        let agent = json!({ "config": {} });
        let none = |_: &str| None;
        assert_eq!(
            with_sandbox(&attachment, &agent, Some("/w"), "/h", &none).expect("unsandboxed"),
            attachment
        );
        let sandboxed = json!({ "config": { "sandboxed": true } });
        let attached =
            with_sandbox(&attachment, &sandboxed, Some("/w"), "/h", &none).expect("sandboxed");
        assert_eq!(
            attached["sandbox"]["hidden"],
            json!([
                "/h/.config/gh/hosts.yml",
                "/h/.config/glab-cli/config.yml",
                "/h/.git-credentials",
                "/h/.config/git/credentials",
                "/h/.ssh"
            ])
        );
        assert_eq!(attached["sandbox"]["writable"], json!(["/w"]));
        assert_eq!(
            attached["sandbox"]["withheld"],
            json!([
                "GH_TOKEN",
                "GITHUB_TOKEN",
                "GH_ENTERPRISE_TOKEN",
                "GITHUB_ENTERPRISE_TOKEN",
                "GITLAB_TOKEN",
                "GL_TOKEN",
                "SSH_AUTH_SOCK",
                "DBUS_SESSION_BUS_ADDRESS"
            ])
        );
    }
}
