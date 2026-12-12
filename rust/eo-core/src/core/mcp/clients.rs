//! `mcpHost/clients.ts` and the two channels of `ipc/mcpCommands.ts` that run on this machine
//! (`mcp:detectClients`, `mcp:registerWith`; rust/W8.md LF-1): registering EO with the MCP
//! clients a person already has.
//!
//! The TypeScript's two rules hold here unchanged. **Ambient, not managed**: the `claude` and
//! `codex` on the person's search PATH, never EO's own copies. **Their mechanism, not ours**:
//! both CLIs are driven through their own `mcp add`, and only Claude Desktop, which ships no CLI,
//! has its configuration file merged key by key with everything already in it kept.
//!
//! The token never appears in an argument EO runs or shows (EO-601): the arguments and the
//! commands shown come from the gated port of `@eo/core`'s `mcpConnect` (`core-mcpconnect-rs`,
//! CORE.md rule 6), so the two cannot drift.
//!
//! Two seams, so nothing here needs a person's CLIs or home to be tested: [`Runner`] runs a CLI
//! (`createRunner`: `execFile` with an argument array, the search PATH, the non-interactive
//! environment, a hidden window, twenty seconds), and [`Files`] reads and writes the one file
//! EO edits. The paths are pure functions of the home, the platform and `APPDATA`
//! ([`claude_desktop_config`]), joined the way that platform joins them, so every platform's
//! answer is held on any machine. Held to the TypeScript by `apps/shell/tests/ported/mcp_clients.rs`,
//! which replays `ported-mcp-clients.json` (`apps/desktop/src/main/shell/ported.mcpClients.test.ts`).

use std::cell::RefCell;
use std::process::Stdio;
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::core::supervisor::seams::LocalFuture;
use crate::ported::js_pretty;
use crate::ported::js_trim;

/// `SERVER_KEY` (`MCP_HOST_SERVER_KEY`): the name EO registers under, everywhere.
pub const SERVER_KEY: &str = "eo";

/// `TOKEN_VAR` (`MCP_TOKEN_VAR`).
pub const TOKEN_VAR: &str = "EO_MCP_TOKEN";

/// `ClientId`, in `McpClientSchema`'s order.
pub const CLIENT_IDS: [&str; 3] = ["claude-code", "codex", "claude-desktop"];

/// `createRunner`'s timeout.
const RUN_TIMEOUT_MS: u64 = 20_000;

/// `createRunner`'s `maxBuffer`.
const MAX_BUFFER: usize = 4 * 1024 * 1024;

/// `NON_INTERACTIVE_ENV`: nothing may sit waiting on a prompt nobody can see, or reach a pager.
const NON_INTERACTIVE_ENV: [(&str, &str); 4] = [
    ("PAGER", "cat"),
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
    ("CI", "1"),
];

/// `RunResult`: a CLI that answered, or did not.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunResult {
    pub ok: bool,
    pub stdout: String,
    pub error: String,
    /// The binary is not there at all. Distinct from "it said no".
    pub not_found: bool,
}

/// `Runner`: `(cli, args) => Promise<RunResult>`.
pub trait Runner {
    fn run(&self, cli: &str, args: &[String]) -> LocalFuture<RunResult>;
}

/// The file system as the one file EO edits needs it.
pub trait Files {
    /// `existsSync(path)`.
    fn exists(&self, path: &str) -> bool;
    /// `readFileSync(path, "utf8")`, or `None` where that throws.
    fn read(&self, path: &str) -> Option<String>;
    /// `mkdirSync(directory, { recursive: true })` then `writeFileSync(file, text, { mode:
    /// 0o600 })`, or `String(error)` of the first that throws.
    fn write(&self, directory: &str, file: &str, text: &str) -> Result<(), String>;
}

/// `ClientContext`, with the `APPDATA` the TypeScript reads from `process.env` and the file
/// system it reaches through `node:fs`.
#[derive(Clone)]
pub struct ClientContext {
    pub run: Rc<dyn Runner>,
    pub files: Rc<dyn Files>,
    pub home: String,
    /// `process.platform`'s name: `linux`, `darwin`, `win32`, …
    pub platform: String,
    pub app_data: Option<String>,
}

/// `Registration`: where EO's MCP server listens, and its token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub url: String,
    pub token: String,
}

// ── The paths ────────────────────────────────────────────────────────────────────────────────

/// `paths.join(...)` with `paths` the platform's own (`win32` or `posix`).
fn join_for(platform: &str, parts: &[&str]) -> String {
    if platform == "win32" {
        eo_process::system_exe::win32_join(parts)
    } else {
        eo_process::posix_join(parts)
    }
}

/// `claudeDesktopConfig(home, platform)`: where Claude Desktop keeps the file it reads on launch,
/// joined the way `platform` joins paths (EO-598).
pub fn claude_desktop_config(home: &str, platform: &str, app_data: Option<&str>) -> String {
    match platform {
        "darwin" => join_for(
            platform,
            &[
                home,
                "Library",
                "Application Support",
                "Claude",
                "claude_desktop_config.json",
            ],
        ),
        "win32" => {
            let roaming = match app_data {
                Some(app_data) => app_data.to_owned(),
                None => join_for(platform, &[home, "AppData", "Roaming"]),
            };
            join_for(
                platform,
                &[&roaming, "Claude", "claude_desktop_config.json"],
            )
        }
        _ => join_for(
            platform,
            &[home, ".config", "Claude", "claude_desktop_config.json"],
        ),
    }
}

/// `join(claudeDesktopConfig(…), "..")`: the directory the app creates on install, joined as the
/// machine the platform names joins it.
pub fn claude_desktop_directory(home: &str, platform: &str, app_data: Option<&str>) -> String {
    join_for(
        platform,
        &[&claude_desktop_config(home, platform, app_data), ".."],
    )
}

// ── What EO writes and shows ─────────────────────────────────────────────────────────────────

fn connect_args(client: &str, url: &str) -> Vec<String> {
    let made = if client == "claude-code" {
        core_mcpconnect_rs::port::claude_code_add_args(url.to_owned())
    } else {
        core_mcpconnect_rs::port::codex_add_args(url.to_owned())
    };
    made.unwrap_or_default()
}

/// `desktopEntry(registration)`: `npx mcp-remote`, with the token in `env` rather than `args`.
fn desktop_entry(registration: &Registration) -> Value {
    json!({
        "command": "npx",
        "args": core_mcpconnect_rs::port::mcp_remote_args(registration.url.clone()).unwrap_or_default(),
        "env": core_mcpconnect_rs::port::mcp_remote_env(registration.token.clone()).unwrap_or(Value::Null),
    })
}

/// `manualFor(id, registration, home, platform)`: what to do by hand, or `null` where there is
/// no server to connect to yet.
pub fn manual_for(
    id: &str,
    registration: Option<&Registration>,
    home: &str,
    platform: &str,
    app_data: Option<&str>,
) -> Value {
    let Some(registration) = registration else {
        return Value::Null;
    };
    if id == "claude-code" || id == "codex" {
        let text = core_mcpconnect_rs::port::mcp_connect_command(
            id.to_owned(),
            registration.url.clone(),
            registration.token.clone(),
        )
        .unwrap_or_default();
        return json!({ "label": "Run these in a terminal", "text": text });
    }
    let mut servers = Map::new();
    servers.insert(SERVER_KEY.to_owned(), desktop_entry(registration));
    json!({
        "label": format!("Add this to {}", claude_desktop_config(home, platform, app_data)),
        "text": js_pretty(&json!({ "mcpServers": Value::Object(servers) })),
    })
}

fn tool_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `/(^|\s)eo\b/m.test(stdout)`: `mcp list` names a server called `eo`.
pub fn lists_server(stdout: &str) -> bool {
    let mut previous: Option<char> = None;
    for (at, c) in stdout.char_indices() {
        if stdout[at..].starts_with(SERVER_KEY)
            && previous.is_none_or(crate::ported::is_js_space)
            && !stdout[at + SERVER_KEY.len()..]
                .chars()
                .next()
                .is_some_and(tool_word)
        {
            return true;
        }
        previous = Some(c);
    }
    false
}

/// `/Bearer\s+[^\s$]/i`: a bearer credential written into an argument.
fn names_a_bearer(argument: &str) -> bool {
    let chars: Vec<char> = argument.chars().collect();
    (0..chars.len()).any(|start| {
        let word: String = chars[start..].iter().take(6).collect();
        if !word.eq_ignore_ascii_case("bearer") {
            return false;
        }
        let rest = &chars[start + 6..];
        let spaces = rest
            .iter()
            .take_while(|c| crate::ported::is_js_space(**c))
            .count();
        spaces > 0
            && rest
                .get(spaces)
                .is_some_and(|c| !crate::ported::is_js_space(*c) && *c != '$')
    })
}

/// `desktopEntryLeaksToken(entry, registration)`: the shape EO wrote before EO-601, with a bearer
/// on `mcp-remote`'s command line.
fn desktop_entry_leaks_token(entry: Option<&Value>, registration: Option<&Registration>) -> bool {
    let Some(Value::Array(args)) = entry.and_then(|entry| entry.as_object()?.get("args")) else {
        return false;
    };
    args.iter().any(|argument| {
        argument.as_str().is_some_and(|argument| {
            names_a_bearer(argument)
                || registration.is_some_and(|registration| {
                    !registration.token.is_empty() && argument.contains(&registration.token)
                })
        })
    })
}

/// `readDesktopConfig(file)`: the object the file holds, or `{}` for anything else.
fn read_desktop_config(files: &dyn Files, file: &str) -> Map<String, Value> {
    match files
        .read(file)
        .map(|text| serde_json::from_str::<Value>(&text))
    {
        Some(Ok(Value::Object(config))) => config,
        _ => Map::new(),
    }
}

fn token_var_caveat(client: &str) -> String {
    format!(
        "{client} reads the token from {TOKEN_VAR} rather than storing it, so add `export {TOKEN_VAR}=…` to your shell profile with the token above. Until you do, {client} will connect and be refused."
    )
}

const DESKTOP_CAVEAT: &str = "Claude Desktop reads this file at launch, so quit and reopen it. It bridges to EO with npx, which needs Node installed.";

fn label_of(id: &str) -> &'static str {
    match id {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        _ => "Claude Desktop",
    }
}

fn cli_of(id: &str) -> &'static str {
    if id == "claude-code" {
        "claude"
    } else {
        "codex"
    }
}

// ── Detection ────────────────────────────────────────────────────────────────────────────────

/// `detectClaudeCode` and `detectCodex`.
async fn detect_cli(
    context: &ClientContext,
    id: &str,
    registration: Option<&Registration>,
) -> Value {
    let manual = manual_for(
        id,
        registration,
        &context.home,
        &context.platform,
        context.app_data.as_deref(),
    );
    let cli = cli_of(id);
    let state = |installed: bool, registered: Value, caveat: Value| {
        json!({
            "id": id,
            "label": label_of(id),
            "problem": null,
            "manual": manual.clone(),
            "installed": installed,
            "registered": registered,
            "caveat": caveat,
        })
    };
    let version = context.run.run(cli, &["--version".to_owned()]).await;
    if version.not_found {
        return state(false, Value::Null, Value::Null);
    }
    let listed = context
        .run
        .run(cli, &["mcp".to_owned(), "list".to_owned()])
        .await;
    // A command that failed is "cannot tell", not "not registered".
    let registered = listed.ok.then(|| lists_server(&listed.stdout));
    let caveat = match registered {
        Some(true) => json!(token_var_caveat(label_of(id))),
        _ => Value::Null,
    };
    state(true, json!(registered), caveat)
}

/// `detectClaudeDesktop`.
fn detect_claude_desktop(context: &ClientContext, registration: Option<&Registration>) -> Value {
    let app_data = context.app_data.as_deref();
    let file = claude_desktop_config(&context.home, &context.platform, app_data);
    let manual = manual_for(
        "claude-desktop",
        registration,
        &context.home,
        &context.platform,
        app_data,
    );
    let state = |installed: bool, registered: Value, caveat: Value, problem: Value| {
        json!({
            "id": "claude-desktop",
            "label": "Claude Desktop",
            "caveat": caveat,
            "problem": problem,
            "manual": manual.clone(),
            "installed": installed,
            "registered": registered,
        })
    };
    // The directory rather than the file: the app makes the directory on install.
    let directory = claude_desktop_directory(&context.home, &context.platform, app_data);
    if !context.files.exists(&directory) {
        return state(false, Value::Null, Value::Null, Value::Null);
    }
    let config = read_desktop_config(context.files.as_ref(), &file);
    // `servers !== null && typeof servers === "object" ? SERVER_KEY in servers : false`.
    let servers = config.get("mcpServers");
    let entry = match servers {
        Some(Value::Object(servers)) => servers.get(SERVER_KEY),
        _ => None,
    };
    if entry.is_some() && desktop_entry_leaks_token(entry, registration) {
        return state(
            true,
            json!(false),
            Value::Null,
            json!(
                "EO's entry in Claude Desktop's configuration is an older one that puts the token on mcp-remote's command line, where other users on this machine can read it. Add EO again to replace it."
            ),
        );
    }
    let registered = entry.is_some();
    state(
        true,
        json!(registered),
        if registered {
            json!(DESKTOP_CAVEAT)
        } else {
            Value::Null
        },
        Value::Null,
    )
}

/// `detectClients(context, registration)`: Claude Code, Codex, Claude Desktop, in that order.
pub async fn detect_clients(
    context: &ClientContext,
    registration: Option<&Registration>,
) -> Vec<Value> {
    vec![
        detect_cli(context, "claude-code", registration).await,
        detect_cli(context, "codex", registration).await,
        detect_claude_desktop(context, registration),
    ]
}

// ── Registration ─────────────────────────────────────────────────────────────────────────────

/// `failed(id, label, problem, manual)`: a failure that still leaves the command to run by hand.
fn failed(id: &str, problem: &str, manual: Value) -> Value {
    json!({
        "id": id,
        "label": label_of(id),
        "installed": false,
        "registered": false,
        "caveat": null,
        "problem": problem,
        "manual": manual,
    })
}

/// `registerWith(context, id, registration)`.
pub async fn register_with(
    context: &ClientContext,
    id: &str,
    registration: &Registration,
) -> Value {
    let app_data = context.app_data.as_deref();
    let manual = manual_for(
        id,
        Some(registration),
        &context.home,
        &context.platform,
        app_data,
    );
    if id == "claude-code" || id == "codex" {
        let label = label_of(id);
        let added = context
            .run
            .run(cli_of(id), &connect_args(id, &registration.url))
            .await;
        if !added.ok {
            let problem = if added.not_found {
                format!("{label} is not installed.")
            } else {
                added.error
            };
            return failed(id, &problem, manual);
        }
        return json!({
            "id": id,
            "label": label,
            "installed": true,
            "registered": true,
            "caveat": token_var_caveat(label),
            "problem": null,
            "manual": manual,
        });
    }
    register_with_desktop(context, registration, manual)
}

/// `registerWithDesktop`: read, add one key, write the whole file back; a file that will not
/// parse is left alone.
fn register_with_desktop(
    context: &ClientContext,
    registration: &Registration,
    manual: Value,
) -> Value {
    let app_data = context.app_data.as_deref();
    let file = claude_desktop_config(&context.home, &context.platform, app_data);
    let state = |registered: bool, caveat: Value, problem: Value| {
        json!({
            "id": "claude-desktop",
            "label": "Claude Desktop",
            "installed": true,
            "manual": manual.clone(),
            "registered": registered,
            "caveat": caveat,
            "problem": problem,
        })
    };
    if context.files.exists(&file) {
        let parsed = context
            .files
            .read(&file)
            .map(|text| serde_json::from_str::<Value>(&text));
        if !matches!(parsed, Some(Ok(_))) {
            return state(
                false,
                Value::Null,
                json!(
                    "Claude Desktop's configuration file is not valid JSON, so EO has left it untouched. Fix or remove it and try again."
                ),
            );
        }
    }
    let mut config = read_desktop_config(context.files.as_ref(), &file);
    let mut servers = match config.get("mcpServers") {
        Some(Value::Object(existing)) => existing.clone(),
        _ => Map::new(),
    };
    servers.insert(SERVER_KEY.to_owned(), desktop_entry(registration));
    // `{ ...config, mcpServers: servers }`: the key keeps its place where it was already there.
    config.insert("mcpServers".to_owned(), Value::Object(servers));
    let text = format!("{}\n", js_pretty(&Value::Object(config)));
    let directory = claude_desktop_directory(&context.home, &context.platform, app_data);
    if let Err(error) = context.files.write(&directory, &file, &text) {
        return state(
            false,
            Value::Null,
            json!(format!(
                "EO could not write Claude Desktop's configuration: {error}"
            )),
        );
    }
    state(true, json!(DESKTOP_CAVEAT), Value::Null)
}

// ── The channels (`ipc/mcpCommands.ts`) ──────────────────────────────────────────────────────

/// `readAliasUse(db)`: the entries a reader can use, most recently heard from first.
fn read_alias_use(stored: Option<&Value>) -> Vec<Value> {
    let mut entries = super::alias_use::alias_entries(stored);
    entries.sort_by(|left, right| {
        let at = |entry: &Value| entry["lastCalledAt"].as_str().unwrap_or("").to_owned();
        at(right).cmp(&at(left))
    });
    entries
}

/// `clientIdFor(reported)`: which client EO can register with is one calling itself this.
pub fn client_id_for(reported: &str) -> Option<&'static str> {
    let mut normalised = String::new();
    let mut in_run = false;
    for c in reported.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            normalised.push(c);
            in_run = false;
        } else if !in_run {
            normalised.push('-');
            in_run = true;
        }
    }
    if normalised.contains("claude-desktop") || normalised.contains("claude-ai") {
        Some("claude-desktop")
    } else if normalised.contains("claude-code") {
        Some("claude-code")
    } else if normalised.contains("codex") {
        Some("codex")
    } else {
        None
    }
}

/// `oldNameUse`: each client still on an old name, with what to call instead (KAN-178).
pub fn old_name_use(stored: Option<&Value>) -> Vec<Value> {
    read_alias_use(stored)
        .into_iter()
        .filter_map(|record| {
            let names: Vec<Value> = desktop_mcphost_rs::port::deprecations::DEPRECATED_TOOL_NAMES
                .iter()
                .filter(|(deprecated, replacement, _)| {
                    record["spellings"].is_object()
                        && record["spellings"][*replacement].as_str() == Some(*deprecated)
                })
                .map(|(deprecated, replacement, _)| {
                    json!({ "deprecated": deprecated, "replacement": replacement })
                })
                .collect();
            if names.is_empty() {
                return None;
            }
            let client = record["client"].as_str().unwrap_or_default();
            Some(json!({
                "client": client,
                "clientId": client_id_for(client),
                "names": names,
                "lastCalledAt": record["lastCalledAt"],
            }))
        })
        .collect()
}

/// `detectMcpClients(db, context)`: `{ clients, oldNameUse }`.
pub async fn detect_answer(
    context: &ClientContext,
    registration: Option<&Registration>,
    alias_use: Option<&Value>,
) -> Value {
    let old_name_use = old_name_use(alias_use);
    json!({
        "clients": detect_clients(context, registration).await,
        "oldNameUse": old_name_use,
    })
}

/// `registerMcpWith(context, input)`: `{ client }`, refused while the server is down rather than
/// writing a URL nothing answers on.
pub async fn register_answer(
    context: &ClientContext,
    id: &str,
    registration: Option<&Registration>,
) -> Value {
    let Some(registration) = registration else {
        return json!({
            "client": {
                "id": id,
                "label": id,
                "installed": true,
                "registered": false,
                "caveat": null,
                "problem": "Turn the MCP server on first — there is nothing for a client to connect to yet.",
                "manual": null,
            }
        });
    };
    json!({ "client": register_with(context, id, registration).await })
}

/// `mcp:registerWith`'s request: `{ id: McpClientSchema.shape.id }`, in zod's words.
pub fn check_register_with(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let fields = crate::ported::object(payload)?;
    match fields.get("id").and_then(Value::as_str) {
        Some(id) if CLIENT_IDS.contains(&id) => Ok(json!({ "id": id })),
        _ => {
            let listed: Vec<String> = CLIENT_IDS.iter().map(|id| format!("\"{id}\"")).collect();
            Err(vec![format!(
                "Invalid option: expected one of {}",
                listed.join("|")
            )])
        }
    }
}

// ── This machine ─────────────────────────────────────────────────────────────────────────────

/// `createRunner(home)`: the person's own CLI, on the search PATH (EO-655), with an argument
/// array and never a shell.
pub struct MachineRunner {
    pub home: String,
}

impl Runner for MachineRunner {
    fn run(&self, cli: &str, args: &[String]) -> LocalFuture<RunResult> {
        let cli = cli.to_owned();
        let args = args.to_vec();
        let path =
            eo_process::search_path::search_path(&eo_process::search_path::SearchPathOptions {
                home: Some(self.home.clone()),
                ..eo_process::search_path::SearchPathOptions::default()
            });
        Box::pin(async move { run_cli(&cli, &args, &path, RUN_TIMEOUT_MS).await })
    }
}

/// `execFileAsync(cli, args, { timeout, maxBuffer, env })` read as `createRunner` reads it.
pub async fn run_cli(cli: &str, args: &[String], path: &str, timeout_ms: u64) -> RunResult {
    let mut command = tokio::process::Command::new(cli);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (name, value) in NON_INTERACTIVE_ENV {
        command.env(name, value);
    }
    command.env("PATH", path);
    eo_process::sys::hide_window(&mut command);
    let failed = |error: String, not_found: bool| RunResult {
        ok: false,
        stdout: String::new(),
        error,
        not_found,
    };
    let child = match command.spawn() {
        Ok(child) => child,
        // What Node's `spawn` says of a binary that is not there, or not runnable.
        Err(error) => {
            let code = eo_process::sys::error_code(&error);
            return failed(format!("spawn {cli} {code}"), code == "ENOENT");
        }
    };
    let command_line = std::iter::once(cli)
        .chain(args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    let output = tokio::select! {
        output = child.wait_with_output() => output,
        () = tokio::time::sleep(Duration::from_millis(timeout_ms)) => {
            return failed(format!("Command failed: {command_line}\n"), false);
        }
    };
    let output = match output {
        Ok(output) => output,
        Err(error) => return failed(error.to_string(), false),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // Node ends the child at the limit and says which stream ran over.
    for (stream, held) in [("stdout", &output.stdout), ("stderr", &output.stderr)] {
        if held.len() > MAX_BUFFER {
            return failed(format!("{stream} maxBuffer length exceeded"), false);
        }
    }
    if output.status.success() {
        return RunResult {
            ok: true,
            stdout: js_trim(&stdout).to_owned(),
            error: String::new(),
            not_found: false,
        };
    }
    let said = js_trim(&stderr);
    RunResult {
        ok: false,
        stdout: js_trim(&stdout).to_owned(),
        error: if said.is_empty() {
            format!("Command failed: {command_line}\n{stderr}")
        } else {
            said.to_owned()
        },
        not_found: false,
    }
}

/// `node:fs`, on this machine's disk.
pub struct DiskFiles;

/// An `fs` call's error as `String(error)` says it: `Error: ENOTDIR: not a directory, mkdir '/x'`.
fn fs_error(error: &std::io::Error, syscall: &str, path: &str) -> String {
    let code = eo_process::sys::error_code(error);
    let words = match code.as_str() {
        "ENOENT" => "no such file or directory",
        "EACCES" => "permission denied",
        "EPERM" => "operation not permitted",
        "EEXIST" => "file already exists",
        "ENOTDIR" => "not a directory",
        "EISDIR" => "illegal operation on a directory",
        "ENOSPC" => "no space left on device",
        "EROFS" => "read-only file system",
        "EBUSY" => "resource busy or locked",
        "ENAMETOOLONG" => "name too long",
        "ELOOP" => "too many symbolic links encountered",
        _ => "unknown error",
    };
    format!("Error: {code}: {words}, {syscall} '{path}'")
}

impl Files for DiskFiles {
    fn exists(&self, path: &str) -> bool {
        !path.is_empty() && std::fs::metadata(path).is_ok()
    }

    fn read(&self, path: &str) -> Option<String> {
        std::fs::read(path)
            .ok()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    fn write(&self, directory: &str, file: &str, text: &str) -> Result<(), String> {
        std::fs::create_dir_all(directory).map_err(|error| fs_error(&error, "mkdir", directory))?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut opened = options
            .open(file)
            .map_err(|error| fs_error(&error, "open", file))?;
        std::io::Write::write_all(&mut opened, text.as_bytes())
            .map_err(|error| fs_error(&error, "write", file))
    }
}

/// `process.platform`'s name for this machine.
pub fn this_platform() -> String {
    eo_process::Platform::current().name().to_owned()
}

thread_local! {
    /// The context the channels answer with on this thread: a seam for the replays, which never
    /// run a person's CLI or touch their home (`McpContext.clients`). Unset in the app.
    static CONTEXT: RefCell<Option<ClientContext>> = const { RefCell::new(None) };
}

/// Sets the context the channels answer with on this thread (`McpContext.clients`).
pub fn set_context(context: Option<ClientContext>) {
    CONTEXT.with(|held| *held.borrow_mut() = context);
}

/// `clientContext(context)`: the one set on this thread, or this machine's.
pub fn context() -> ClientContext {
    if let Some(context) = CONTEXT.with(|held| held.borrow().clone()) {
        return context;
    }
    let home = std::env::home_dir()
        .map(|home| home.to_string_lossy().into_owned())
        .unwrap_or_default();
    ClientContext {
        run: Rc::new(MachineRunner { home: home.clone() }),
        files: Rc::new(DiskFiles),
        home,
        platform: this_platform(),
        app_data: std::env::var("APPDATA").ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_desktop_lives_where_each_platform_keeps_it() {
        assert_eq!(
            claude_desktop_config("/home/a", "linux", None),
            "/home/a/.config/Claude/claude_desktop_config.json"
        );
        assert_eq!(
            claude_desktop_config("/Users/a/", "darwin", None),
            "/Users/a/Library/Application Support/Claude/claude_desktop_config.json"
        );
        assert_eq!(
            claude_desktop_config("C:\\Users\\a", "win32", None),
            "C:\\Users\\a\\AppData\\Roaming\\Claude\\claude_desktop_config.json"
        );
        assert_eq!(
            claude_desktop_config("C:\\Users\\a", "win32", Some("D:/Roam/")),
            "D:\\Roam\\Claude\\claude_desktop_config.json"
        );
        assert_eq!(
            claude_desktop_config("C:\\Users\\a", "win32", Some("")),
            "Claude\\claude_desktop_config.json"
        );
        assert_eq!(
            claude_desktop_config("/home/a", "freebsd", None),
            "/home/a/.config/Claude/claude_desktop_config.json"
        );
        assert_eq!(
            claude_desktop_directory("/home/a", "linux", None),
            "/home/a/.config/Claude"
        );
        assert_eq!(
            claude_desktop_directory("C:\\Users\\a", "win32", Some("C:\\R")),
            "C:\\R\\Claude"
        );
    }

    #[test]
    fn a_listing_names_eo_only_as_a_whole_word() {
        assert!(lists_server(
            "eo: http://127.0.0.1:4319/mcp (HTTP) - ✓ Connected"
        ));
        assert!(lists_server("Name  Url\n  eo  http://x"));
        assert!(lists_server("other\neo"));
        assert!(!lists_server("geo: x"));
        assert!(!lists_server("eo_host: x"));
        assert!(!lists_server("eos x"));
        assert!(lists_server("x eo-host"));
        assert!(!lists_server(""));
    }

    #[test]
    fn a_bearer_on_the_command_line_is_found() {
        assert!(names_a_bearer("Authorization: Bearer abc"));
        assert!(names_a_bearer("authorization:bearer\tX"));
        assert!(!names_a_bearer("Authorization:${EO_MCP_HEADER}"));
        assert!(!names_a_bearer("Bearer ${EO_MCP_TOKEN}"));
        assert!(!names_a_bearer("Bearer"));
    }

    #[test]
    fn a_client_is_named_by_what_it_calls_itself() {
        assert_eq!(client_id_for("claude-ai"), Some("claude-desktop"));
        assert_eq!(client_id_for("Claude Desktop"), Some("claude-desktop"));
        assert_eq!(client_id_for("claude-code"), Some("claude-code"));
        assert_eq!(client_id_for("Codex_CLI"), Some("codex"));
        assert_eq!(client_id_for("mcp-remote"), None);
    }

    #[tokio::test]
    async fn the_machine_runner_reads_as_exec_file_does() {
        let missing = run_cli(
            "/nonexistent/eo-claude",
            &["--version".to_owned()],
            "",
            5_000,
        )
        .await;
        assert_eq!(
            missing,
            RunResult {
                ok: false,
                stdout: String::new(),
                error: "spawn /nonexistent/eo-claude ENOENT".to_owned(),
                not_found: true,
            }
        );
    }
}
