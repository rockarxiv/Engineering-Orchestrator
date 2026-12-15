//! Subprocess transport implementation for Claude Code CLI
//!
//! Options are turned into CLI flags and environment variables here. Where the Python SDK
//! (`claude_agent_sdk/_internal/transport/subprocess_cli.py`, MIT, © Anthropic, PBC) has the
//! option, the mapping is ported from it; the rest follow `claude --help` and the TS SDK's
//! documented option shapes. `eo-changes/options.md` lists each option and its source.

use async_trait::async_trait;
use futures::stream::Stream;
use std::collections::HashMap;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, mpsc, watch};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

/// Windows flag to prevent console window from appearing when spawning subprocess
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// Create a std::process::Command that won't show a console window on Windows
#[cfg(target_os = "windows")]
fn create_sync_hidden_command<S: AsRef<std::ffi::OsStr>>(program: S) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[cfg(not(target_os = "windows"))]
fn create_sync_hidden_command<S: AsRef<std::ffi::OsStr>>(program: S) -> std::process::Command {
    std::process::Command::new(program)
}

/// Create a tokio::process::Command that won't show a console window on Windows
#[cfg(target_os = "windows")]
pub(crate) fn create_async_hidden_command<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
    let mut cmd = Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn create_async_hidden_command<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
    Command::new(program)
}

use crate::errors::{
    ClaudeError, CliNotFoundError, ConnectionError, JsonDecodeError, ProcessError, Result,
};
use crate::types::config::{
    ClaudeAgentOptions, CliDialect, McpServersDelivery, SdkBeta, SettingSource, Skills,
    SystemPrompt, ThinkingConfig, Tools,
};
use crate::types::mcp::{McpServerConfig, McpServers};
use crate::types::messages::UserContentBlock;
use crate::version::{
    ENTRYPOINT, MIN_CLI_VERSION, SDK_VERSION, SKIP_VERSION_CHECK_ENV, check_version,
};

use super::Transport;
use super::spawn::{
    KillSignal, ProcessExit, ProcessHandle, ProcessOutput, ProcessStdin, SpawnOptions,
    default_spawn,
};

const DEFAULT_MAX_BUFFER_SIZE: usize = 10 * 1024 * 1024; // 10MB, per message

/// After stdin EOF, how long the CLI gets to exit by itself before `Terminate` (the TS SDK's
/// 2 s grace window).
const GRACEFUL_EXIT_TIMEOUT: Duration = Duration::from_secs(2);
/// After `Terminate`, how long before `Kill` (the TS SDK's 5 s).
const TERMINATE_TIMEOUT: Duration = Duration::from_secs(5);
/// After `Kill`, how long to wait for the exit to be reported.
const KILL_TIMEOUT: Duration = Duration::from_secs(5);
/// How long closing waits for a writer blocked on a full stdin pipe (the Python SDK's 5 s).
const STDIN_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// Query prompt type
#[derive(Clone)]
pub enum QueryPrompt {
    /// Text prompt (one-shot mode)
    Text(String),
    /// Structured content blocks (supports images and text)
    Content(Vec<UserContentBlock>),
    /// Streaming mode (no initial prompt)
    Streaming,
}

impl From<String> for QueryPrompt {
    fn from(text: String) -> Self {
        QueryPrompt::Text(text)
    }
}

impl From<&str> for QueryPrompt {
    fn from(text: &str) -> Self {
        QueryPrompt::Text(text.to_string())
    }
}

impl From<Vec<UserContentBlock>> for QueryPrompt {
    fn from(blocks: Vec<UserContentBlock>) -> Self {
        QueryPrompt::Content(blocks)
    }
}

/// The spawn options a streaming session ([`QueryPrompt::Streaming`]) is started with.
pub(crate) fn streaming_spawn_options(options: &ClaudeAgentOptions) -> Result<SpawnOptions> {
    SubprocessTransport::new(QueryPrompt::Streaming, options.clone())?.spawn_options()
}

type SharedStdin = Arc<Mutex<Option<ProcessStdin>>>;

/// The transport's line to the supervising task that owns the [`ProcessHandle`].
#[derive(Clone)]
struct ProcessControl {
    kill_tx: mpsc::UnboundedSender<KillSignal>,
    exit_rx: watch::Receiver<Option<ProcessExit>>,
}

impl ProcessControl {
    /// Wait up to `timeout` for the exit; `None` if it has not come.
    async fn wait_exit(&self, timeout: Duration) -> Option<ProcessExit> {
        let mut rx = self.exit_rx.clone();
        let waited = tokio::time::timeout(timeout, async move {
            rx.wait_for(|exit| exit.is_some()).await.map(|exit| *exit)
        })
        .await;
        match waited {
            Ok(Ok(exit)) => exit,
            // Sender gone: the supervisor ended, so the process has been reaped (or abandoned).
            Ok(Err(_)) => self.exited(),
            Err(_) => None,
        }
    }

    fn exited(&self) -> Option<ProcessExit> {
        *self.exit_rx.borrow()
    }
}

/// Owns the handle: reaps the process and delivers kill requests until it has exited.
async fn supervise(
    mut handle: Box<dyn ProcessHandle>,
    mut kill_rx: mpsc::UnboundedReceiver<KillSignal>,
    exit_tx: watch::Sender<Option<ProcessExit>>,
) {
    loop {
        tokio::select! {
            biased;
            signal = kill_rx.recv() => match signal {
                Some(signal) => {
                    if let Err(e) = handle.kill(signal) {
                        debug!("Failed to send {:?} to Claude Code process: {}", signal, e);
                    }
                }
                None => {
                    // Every sender is gone: the transport was dropped without closing.
                    let _ = handle.kill(KillSignal::Kill);
                    let exit = handle.wait().await.unwrap_or_default();
                    let _ = exit_tx.send(Some(exit));
                    return;
                }
            },
            exit = handle.wait() => {
                let exit = exit.unwrap_or_else(|e| {
                    debug!("Failed to wait for Claude Code process: {}", e);
                    ProcessExit::default()
                });
                let _ = exit_tx.send(Some(exit));
                return;
            }
        }
    }
}

/// The TS SDK's close path: stdin EOF, a grace period, `Terminate`, then `Kill`.
async fn shut_down(stdin: &SharedStdin, control: &ProcessControl) -> Option<ProcessExit> {
    match tokio::time::timeout(STDIN_LOCK_TIMEOUT, stdin.lock()).await {
        Ok(mut guard) => {
            if let Some(mut stdin) = guard.take() {
                let _ = stdin.shutdown().await;
            }
        }
        Err(_) => debug!("stdin stayed locked by a blocked writer; stopping the process anyway"),
    }
    if let Some(exit) = control.wait_exit(GRACEFUL_EXIT_TIMEOUT).await {
        return Some(exit);
    }
    let _ = control.kill_tx.send(KillSignal::Terminate);
    if let Some(exit) = control.wait_exit(TERMINATE_TIMEOUT).await {
        return Some(exit);
    }
    let _ = control.kill_tx.send(KillSignal::Kill);
    control.wait_exit(KILL_TIMEOUT).await
}

/// Subprocess transport for communicating with Claude Code CLI
///
/// All internal state that requires mutation is wrapped in synchronization primitives,
/// allowing all trait methods to use `&self` instead of `&mut self`.
pub struct SubprocessTransport {
    cli_path: PathBuf,
    cwd: Option<PathBuf>,
    options: ClaudeAgentOptions,
    prompt: QueryPrompt,
    /// Handle on the supervising task, once spawned
    process: std::sync::Mutex<Option<ProcessControl>>,
    /// stdin for writing - uses tokio Mutex for async access
    stdin: SharedStdin,
    /// stdout for reading - uses tokio Mutex for async access
    stdout: Arc<Mutex<Option<BufReader<ProcessOutput>>>>,
    max_buffer_size: usize,
    /// Ready state - uses AtomicBool for lock-free access
    ready: Arc<AtomicBool>,
    /// Cancelled by `options.abort_controller` (a child of it) or never
    abort: CancellationToken,
}

impl SubprocessTransport {
    /// Create a new subprocess transport
    pub fn new(prompt: QueryPrompt, options: ClaudeAgentOptions) -> Result<Self> {
        let custom_spawn = options.spawn_claude_code_process.is_some();

        // Validate cwd early, before CLI lookup, for better error messages. A custom spawner
        // may run the CLI somewhere this path means something else, so it is not checked then.
        if let Some(ref cwd) = options.cwd
            && !custom_spawn
        {
            if !cwd.exists() {
                return Err(ClaudeError::InvalidConfig(format!(
                    "Working directory does not exist: {}. Please ensure the directory exists before connecting.",
                    cwd.display()
                )));
            }
            if !cwd.is_dir() {
                return Err(ClaudeError::InvalidConfig(format!(
                    "Working directory path is not a directory: {}",
                    cwd.display()
                )));
            }
        }

        let cli_path = if let Some(ref path) = options.cli_path {
            path.clone()
        } else if custom_spawn {
            PathBuf::from("claude")
        } else {
            Self::find_cli()?
        };

        let cwd = options.cwd.clone().or_else(|| std::env::current_dir().ok());
        let max_buffer_size = options.max_buffer_size.unwrap_or(DEFAULT_MAX_BUFFER_SIZE);
        let abort = options
            .abort_controller
            .as_ref()
            .map(CancellationToken::child_token)
            .unwrap_or_default();

        Ok(Self {
            cli_path,
            cwd,
            options,
            prompt,
            process: std::sync::Mutex::new(None),
            stdin: Arc::new(Mutex::new(None)),
            stdout: Arc::new(Mutex::new(None)),
            max_buffer_size,
            ready: Arc::new(AtomicBool::new(false)),
            abort,
        })
    }

    /// Find the Claude CLI executable
    fn find_cli() -> Result<PathBuf> {
        // Strategy 1: Try executing 'claude' directly from PATH
        // This is the most reliable method as it respects the shell's PATH resolution
        if let Ok(output) = create_sync_hidden_command("claude")
            .arg("--version")
            .output()
            && output.status.success()
        {
            // 'claude' is in PATH and executable, return it as-is
            // The OS will resolve it when we spawn the process
            return Ok(PathBuf::from("claude"));
        }

        // Strategy 2: Use 'which' command to locate claude in PATH (Unix-like systems)
        #[cfg(not(target_os = "windows"))]
        if let Ok(output) = std::process::Command::new("which").arg("claude").output()
            && output.status.success()
        {
            let path_str = String::from_utf8_lossy(&output.stdout);
            let path = PathBuf::from(path_str.trim());
            // Verify the path exists and is executable
            if path.exists() && path.is_file() {
                return Ok(path);
            }
        }

        // Strategy 3: Use 'where' command on Windows
        #[cfg(target_os = "windows")]
        if let Ok(output) = create_sync_hidden_command("where").arg("claude").output() {
            if output.status.success() {
                let path_str = String::from_utf8_lossy(&output.stdout);
                // 'where' returns all matches, take the first one
                if let Some(first_line) = path_str.lines().next() {
                    let path = PathBuf::from(first_line.trim());
                    if path.exists() && path.is_file() {
                        return Ok(path);
                    }
                }
            }
        }

        // Strategy 4: Check common installation locations
        // Get home directory for path expansion
        let home_dir = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE")) // Windows fallback
            .ok()
            .map(PathBuf::from);

        // Common installation locations
        let mut common_paths: Vec<PathBuf> = vec![];

        // Unix-like paths
        #[cfg(not(target_os = "windows"))]
        {
            common_paths.extend(vec![
                PathBuf::from("/usr/local/bin/claude"),
                PathBuf::from("/opt/homebrew/bin/claude"),
                PathBuf::from("/usr/bin/claude"),
            ]);

            // Add home-relative paths if home directory is available
            if let Some(ref home) = home_dir {
                common_paths.push(home.join(".local/bin/claude"));
                common_paths.push(home.join("bin/claude"));
            }
        }

        // Windows paths
        #[cfg(target_os = "windows")]
        {
            if let Some(ref home) = home_dir {
                common_paths.extend(vec![
                    home.join("AppData\\Local\\Programs\\Claude\\claude.exe"),
                    home.join("AppData\\Roaming\\npm\\claude.cmd"),
                    home.join("AppData\\Roaming\\npm\\claude.exe"),
                ]);
            }
            common_paths.extend(vec![
                PathBuf::from("C:\\Program Files\\Claude\\claude.exe"),
                PathBuf::from("C:\\Program Files (x86)\\Claude\\claude.exe"),
            ]);
        }

        // Check each common path
        for path in common_paths {
            if path.exists() && path.is_file() {
                return Ok(path);
            }
        }

        // Strategy 5: Check if CLAUDE_CLI_PATH environment variable is set
        if let Ok(cli_path) = std::env::var("CLAUDE_CLI_PATH") {
            let path = PathBuf::from(cli_path);
            if path.exists() && path.is_file() {
                return Ok(path);
            }
        }

        Err(ClaudeError::CliNotFound(CliNotFoundError::new(
            "Claude Code CLI not found. Please ensure 'claude' is in your PATH or set CLAUDE_CLI_PATH environment variable.",
            None,
        )))
    }

    /// Everything the spawner is handed: program, arguments, cwd and complete environment.
    pub(crate) fn spawn_options(&self) -> Result<SpawnOptions> {
        Ok(SpawnOptions {
            command: self.cli_path.clone(),
            args: self.build_command()?,
            cwd: self.cwd.clone(),
            env: self.build_env(),
        })
    }

    /// Build command arguments from options, in the order and spelling of the dialect.
    fn build_command(&self) -> Result<Vec<String>> {
        match self.options.cli_dialect {
            CliDialect::Python => self.build_command_python(),
            CliDialect::TypeScript => self.build_command_typescript(),
        }
    }

    /// Order and spelling follow the Python SDK's `_build_command` (subprocess_cli.py
    /// 519-744) for the options it has; the others are placed beside their relatives.
    fn build_command_python(&self) -> Result<Vec<String>> {
        let opts = &self.options;
        let mut args = vec!["--output-format".to_string(), "stream-json".to_string()];

        // --verbose is REQUIRED when using --output-format=stream-json
        // CLI enforces this: "When using --print, --output-format=stream-json requires --verbose"
        // So we always add --verbose regardless of the options.verbose setting
        args.push("--verbose".to_string());

        // System prompt (py 525-538). None is an empty custom prompt, as in both official
        // SDKs (the TS SDK sends "" in the initialize request; the Python SDK passes
        // `--system-prompt ""`); a preset without `append` is the CLI's default prompt.
        match &opts.system_prompt {
            None => {
                args.push("--system-prompt".to_string());
                args.push(String::new());
            }
            Some(SystemPrompt::Text(text)) => {
                args.push("--system-prompt".to_string());
                args.push(text.clone());
            }
            Some(SystemPrompt::Preset(preset)) => {
                if let Some(ref append) = preset.append {
                    args.push("--append-system-prompt".to_string());
                    args.push(append.clone());
                }
            }
        }

        // Tools (py 541-550): `[]` is `--tools ""`, no built-in tools.
        if let Some(ref tools) = opts.tools {
            args.push("--tools".to_string());
            match tools {
                Tools::List(list) => args.push(list.join(",")),
                Tools::Preset(_) => args.push("default".to_string()),
            }
        }

        // Allowed tools, with the skills rules added (py 552-557, 476-517).
        let allowed_tools = self.effective_allowed_tools()?;
        if !allowed_tools.is_empty() {
            args.push("--allowedTools".to_string());
            args.push(allowed_tools.join(","));
        }

        if let Some(max_turns) = opts.max_turns {
            args.push("--max-turns".to_string());
            args.push(max_turns.to_string());
        }

        if let Some(max_budget) = opts.max_budget_usd {
            args.push("--max-budget-usd".to_string());
            args.push(max_budget.to_string());
        }

        if !opts.disallowed_tools.is_empty() {
            args.push("--disallowedTools".to_string());
            args.push(opts.disallowed_tools.join(","));
        }

        if let Some(ref model) = opts.model {
            args.push("--model".to_string());
            args.push(model.clone());
        }

        if let Some(ref fallback_model) = opts.fallback_model {
            args.push("--fallback-model".to_string());
            args.push(fallback_model.clone());
        }

        if !opts.betas.is_empty() {
            let betas: Vec<&str> = opts
                .betas
                .iter()
                .map(|b| match b {
                    SdkBeta::Context1M => "context-1m-2025-08-07",
                })
                .collect();
            args.push("--betas".to_string());
            args.push(betas.join(","));
        }

        if let Some(ref tool_name) = opts.permission_prompt_tool_name {
            args.push("--permission-prompt-tool".to_string());
            args.push(tool_name.clone());
        }

        if let Some(mode) = opts.permission_mode {
            args.push("--permission-mode".to_string());
            args.push(mode.as_str().to_string());
        }

        // `claude --help`: "--allow-dangerously-skip-permissions  Enable bypassing all
        // permission checks as an option, without it being enabled by default."
        if opts.allow_dangerously_skip_permissions {
            args.push("--allow-dangerously-skip-permissions".to_string());
        }

        if opts.continue_conversation {
            args.push("--continue".to_string());
        }

        // Equals form (py 591-598): --resume takes an optional value, so in the two-token form
        // a value starting with `-` would be parsed as a flag of its own.
        if let Some(ref session_id) = opts.resume {
            args.push(format!("--resume={session_id}"));
        }

        // Settings, with the sandbox merged in (py 606-609, 451-474).
        if let Some(settings) = self.build_settings_value()? {
            args.push("--settings".to_string());
            args.push(settings);
        }

        for dir in &opts.add_dirs {
            args.push("--add-dir".to_string());
            args.push(dir.display().to_string());
        }

        // MCP servers (py 616-641). `alwaysLoad` and `timeout` ride inside each server's JSON.
        if let Some(config) = self.mcp_config_value()? {
            args.push("--mcp-config".to_string());
            args.push(config);
        }

        if opts.include_partial_messages {
            args.push("--include-partial-messages".to_string());
        }

        // py 649-650
        if opts.strict_mcp_config {
            args.push("--strict-mcp-config".to_string());
        }

        if opts.fork_session {
            args.push("--fork-session".to_string());
        }

        // `claude --help`: "--no-session-persistence  Don't save sessions to disk; they can't
        // be resumed (only works with --print)"
        if !opts.persist_session {
            args.push("--no-session-persistence".to_string());
        }

        // Agent definitions (this crate passes them as a flag; `claude --help`: --agents)
        if let Some(ref agents) = opts.agents
            && !agents.is_empty()
        {
            let agents_json = serde_json::to_string(agents).map_err(|e| {
                ClaudeError::InvalidConfig(format!("Failed to serialise agents: {e}"))
            })?;
            args.push("--agents".to_string());
            args.push(agents_json);
        }

        // Setting sources, equals form so `[]` is an explicit empty list (py 678-679).
        if let Some(ref sources) = opts.setting_sources {
            let sources: Vec<&str> = sources.iter().map(setting_source_name).collect();
            args.push(format!("--setting-sources={}", sources.join(",")));
        }

        // Plugins (py 681-687). `skipMcpDiscovery` is the CLI's `--plugin-dir-no-mcp`, which is
        // not in `--help`; it is the flag the TS SDK passes for it and both pinned CLIs parse it.
        for plugin in &opts.plugins {
            let crate::types::plugin::SdkPluginConfig::Local {
                path,
                skip_mcp_discovery,
            } = plugin;
            if *skip_mcp_discovery {
                args.push(format!("--plugin-dir-no-mcp={}", path.display()));
            } else {
                args.push("--plugin-dir".to_string());
                args.push(path.display().to_string());
            }
        }

        // Extra args (py 689-704), in key order so the command line is deterministic.
        push_extra_args(&mut args, &opts.extra_args);

        // Thinking (py 706-724): `thinking` wins over the deprecated `max_thinking_tokens`.
        if let Some(thinking) = opts.thinking {
            let display = match thinking {
                ThinkingConfig::Adaptive { display } => {
                    args.push("--thinking".to_string());
                    args.push("adaptive".to_string());
                    display
                }
                ThinkingConfig::Enabled {
                    budget_tokens: Some(budget),
                    display,
                } => {
                    args.push("--max-thinking-tokens".to_string());
                    args.push(budget.to_string());
                    display
                }
                // The TS type makes the budget optional; without one the TS SDK asks for
                // adaptive thinking.
                ThinkingConfig::Enabled {
                    budget_tokens: None,
                    display,
                } => {
                    args.push("--thinking".to_string());
                    args.push("adaptive".to_string());
                    display
                }
                ThinkingConfig::Disabled => {
                    args.push("--thinking".to_string());
                    args.push("disabled".to_string());
                    None
                }
            };
            if let Some(display) = display {
                args.push("--thinking-display".to_string());
                args.push(display.as_str().to_string());
            }
        } else if let Some(max_thinking) = opts.max_thinking_tokens {
            args.push("--max-thinking-tokens".to_string());
            args.push(max_thinking.to_string());
        }

        // py 726-727; `claude --help`: "--effort <level>  Effort level for the current session
        // (low, medium, high, xhigh, max)"
        if let Some(effort) = opts.effort {
            args.push("--effort".to_string());
            args.push(effort.as_str().to_string());
        }

        // Structured output (py 729-738): {"type": "json_schema", "schema": {...}}
        if let Some(schema) = json_schema(opts) {
            args.push("--json-schema".to_string());
            args.push(schema.to_string());
        }

        // `claude --help`: "--prompt-suggestions [value]  Turn on prompt suggestions. In
        // print/SDK mode, sends a prompt_suggestion message after each turn". The value is
        // optional, so it is always attached with `=`.
        if let Some(on) = opts.prompt_suggestions {
            args.push(format!("--prompt-suggestions={on}"));
        }

        // For streaming mode or content mode, enable stream-json input (py 740-742)
        if matches!(
            self.prompt,
            QueryPrompt::Streaming | QueryPrompt::Content(_)
        ) {
            args.push("--input-format".to_string());
            args.push("stream-json".to_string());
        }

        Ok(args)
    }

    /// The value of the one `--mcp-config` flag `mcp_servers` becomes, if any (py 616-641).
    fn mcp_config_value(&self) -> Result<Option<String>> {
        let opts = &self.options;
        let refuse_initialize = || {
            if opts.mcp_servers_delivery == Some(McpServersDelivery::Initialize) {
                return Err(ClaudeError::InvalidConfig(
                    "mcp_servers_delivery = Initialize is not supported by this SDK yet; \
                     use Argv (the default)"
                        .to_string(),
                ));
            }
            Ok(())
        };
        match &opts.mcp_servers {
            McpServers::Dict(servers) => {
                let mut servers_for_cli = serde_json::Map::new();

                for (name, config) in servers {
                    let value = match config {
                        McpServerConfig::Sdk(sdk_config) => {
                            // For SDK servers, pass type and name (instance stays in Rust)
                            serde_json::json!({ "type": "sdk", "name": sdk_config.name })
                        }
                        McpServerConfig::Stdio(c) => with_type(c, "stdio")?,
                        McpServerConfig::Sse(c) => with_type(c, "sse")?,
                        McpServerConfig::Http(c) => with_type(c, "http")?,
                    };
                    servers_for_cli.insert(name.clone(), value);
                }

                if servers_for_cli.is_empty() {
                    return Ok(None);
                }
                refuse_initialize()?;
                Ok(Some(
                    serde_json::json!({ "mcpServers": servers_for_cli }).to_string(),
                ))
            }
            McpServers::Json(servers) => {
                if servers.is_empty() {
                    return Ok(None);
                }
                if let Some((name, _)) = servers
                    .iter()
                    .find(|(_, server)| server.get("type").and_then(|t| t.as_str()) == Some("sdk"))
                {
                    return Err(ClaudeError::InvalidConfig(format!(
                        "MCP server {name:?} is an in-process (sdk) server, which McpServers::Json \
                         cannot carry; use McpServers::Dict"
                    )));
                }
                refuse_initialize()?;
                let mut wrapper = serde_json::Map::new();
                wrapper.insert(
                    "mcpServers".to_string(),
                    serde_json::Value::Object(servers.clone()),
                );
                Ok(Some(serde_json::Value::Object(wrapper).to_string()))
            }
            McpServers::Path(path) => Ok(Some(path.display().to_string())),
            McpServers::Empty => Ok(None),
        }
    }

    /// The TypeScript SDK's command line (0.3.329): its flag order, `--flag=value`, and
    /// nothing it sends in `initialize` instead (system prompt, prompt suggestions, agents).
    fn build_command_typescript(&self) -> Result<Vec<String>> {
        let opts = &self.options;
        let mut args: Vec<String> = vec![
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--verbose".to_string(),
        ];
        if matches!(
            self.prompt,
            QueryPrompt::Streaming | QueryPrompt::Content(_)
        ) {
            args.push("--input-format".to_string());
            args.push("stream-json".to_string());
        }

        // `thinking` wins over the deprecated `max_thinking_tokens`.
        if let Some(thinking) = opts.thinking {
            let display = match thinking {
                ThinkingConfig::Adaptive { display }
                | ThinkingConfig::Enabled {
                    budget_tokens: None,
                    display,
                } => {
                    args.push("--thinking=adaptive".to_string());
                    display
                }
                ThinkingConfig::Enabled {
                    budget_tokens: Some(budget),
                    display,
                } => {
                    args.push(format!("--max-thinking-tokens={budget}"));
                    display
                }
                ThinkingConfig::Disabled => {
                    args.push("--thinking=disabled".to_string());
                    None
                }
            };
            if let Some(display) = display {
                args.push(format!("--thinking-display={}", display.as_str()));
            }
        } else if let Some(max_thinking) = opts.max_thinking_tokens {
            args.push(format!("--max-thinking-tokens={max_thinking}"));
        }
        if let Some(effort) = opts.effort {
            args.push(format!("--effort={}", effort.as_str()));
        }
        if let Some(max_turns) = opts.max_turns {
            args.push(format!("--max-turns={max_turns}"));
        }
        if let Some(max_budget) = opts.max_budget_usd {
            args.push(format!("--max-budget-usd={max_budget}"));
        }
        if let Some(ref model) = opts.model {
            args.push(format!("--model={model}"));
        }
        if !opts.betas.is_empty() {
            let betas: Vec<&str> = opts
                .betas
                .iter()
                .map(|b| match b {
                    SdkBeta::Context1M => "context-1m-2025-08-07",
                })
                .collect();
            args.push(format!("--betas={}", betas.join(",")));
        }
        if let Some(schema) = json_schema(opts) {
            args.push(format!("--json-schema={schema}"));
        }
        if let Some(ref tool_name) = opts.permission_prompt_tool_name {
            args.push(format!("--permission-prompt-tool={tool_name}"));
        }
        if opts.continue_conversation {
            args.push("--continue".to_string());
        }
        if let Some(ref session_id) = opts.resume {
            args.push(format!("--resume={session_id}"));
        }
        let allowed_tools = self.effective_allowed_tools()?;
        if !allowed_tools.is_empty() {
            args.push(format!("--allowedTools={}", allowed_tools.join(",")));
        }
        if !opts.disallowed_tools.is_empty() {
            args.push(format!(
                "--disallowedTools={}",
                opts.disallowed_tools.join(",")
            ));
        }
        if let Some(ref tools) = opts.tools {
            args.push(match tools {
                Tools::List(list) => format!("--tools={}", list.join(",")),
                Tools::Preset(_) => "--tools=default".to_string(),
            });
        }
        if let Some(config) = self.mcp_config_value()? {
            args.push("--mcp-config".to_string());
            args.push(config);
        }
        if let Some(ref sources) = opts.setting_sources {
            let sources: Vec<&str> = sources.iter().map(setting_source_name).collect();
            args.push(format!("--setting-sources={}", sources.join(",")));
        }
        if opts.strict_mcp_config {
            args.push("--strict-mcp-config".to_string());
        }
        if let Some(mode) = opts.permission_mode {
            args.push(format!("--permission-mode={}", mode.as_str()));
        }
        if opts.allow_dangerously_skip_permissions {
            args.push("--allow-dangerously-skip-permissions".to_string());
        }
        if let Some(ref fallback_model) = opts.fallback_model {
            args.push(format!("--fallback-model={fallback_model}"));
        }
        if opts.include_partial_messages {
            args.push("--include-partial-messages".to_string());
        }
        for dir in &opts.add_dirs {
            args.push(format!("--add-dir={}", dir.display()));
        }
        for plugin in &opts.plugins {
            let crate::types::plugin::SdkPluginConfig::Local {
                path,
                skip_mcp_discovery,
            } = plugin;
            if *skip_mcp_discovery {
                args.push(format!("--plugin-dir-no-mcp={}", path.display()));
            } else {
                args.push(format!("--plugin-dir={}", path.display()));
            }
        }
        if opts.fork_session {
            args.push("--fork-session".to_string());
        }
        if !opts.persist_session {
            args.push("--no-session-persistence".to_string());
        }
        push_extra_args(&mut args, &opts.extra_args);
        let settings = match &opts.sandbox {
            None => opts.settings.clone(),
            Some(sandbox) => {
                let sandbox = serde_json::to_value(sandbox).map_err(|e| {
                    ClaudeError::InvalidConfig(format!("Failed to serialise sandbox: {e}"))
                })?;
                let serde_json::Value::Object(sandbox) = sandbox else {
                    return Err(ClaudeError::InvalidConfig(
                        "sandbox must serialise to a JSON object".to_string(),
                    ));
                };
                Some(merge_sandbox_typescript(
                    opts.settings.as_deref(),
                    &sandbox,
                )?)
            }
        };
        if let Some(settings) = settings {
            args.push("--settings".to_string());
            args.push(settings);
        }
        Ok(args)
    }

    /// `allowed_tools` plus the rules `skills` stands for (py `_apply_skills_defaults`,
    /// 476-517). Unlike the Python SDK, setting sources are not defaulted here: the TS SDK
    /// leaves them alone, so the CLI's own default applies.
    fn effective_allowed_tools(&self) -> Result<Vec<String>> {
        let mut allowed = self.options.allowed_tools.clone();
        match &self.options.skills {
            None => {}
            Some(Skills::All) => {
                if !allowed.iter().any(|t| t == "Skill") {
                    allowed.push("Skill".to_string());
                }
            }
            Some(Skills::List(names)) => {
                for name in names {
                    validate_skill_name(name)?;
                    let rule = format!("Skill({name})");
                    if !allowed.contains(&rule) {
                        allowed.push(rule);
                    }
                }
            }
        }
        Ok(allowed)
    }

    /// Build the --settings value, merging sandbox settings in if provided (py 451-474).
    ///
    /// Settings that can't be loaded are an error: launching without them would drop the
    /// caller's permission rules and hooks.
    fn build_settings_value(&self) -> Result<Option<String>> {
        let Some(sandbox) = &self.options.sandbox else {
            return Ok(self.options.settings.clone());
        };

        let fail = |e: String| ClaudeError::InvalidConfig(format!("Failed to load settings: {e}"));
        let mut settings_obj = serde_json::Map::new();
        if let Some(settings) = &self.options.settings {
            let trimmed = settings.trim();
            let text = if trimmed.starts_with('{') && trimmed.ends_with('}') {
                trimmed.to_string()
            } else {
                // A file path, read as the CLI reads it: relative to its cwd, BOM or not.
                let path = self.options.cwd.clone().unwrap_or_default().join(trimmed);
                let content = std::fs::read_to_string(&path)
                    .map_err(|e| fail(format!("{}: {e}", path.display())))?;
                content.trim_start_matches('\u{feff}').to_string()
            };
            match serde_json::from_str::<serde_json::Value>(&text)
                .map_err(|e| fail(e.to_string()))?
            {
                serde_json::Value::Object(obj) => settings_obj = obj,
                other => return Err(fail(format!("settings must be a JSON object, got {other}"))),
            }
        }
        let sandbox = serde_json::to_value(sandbox).map_err(|e| fail(e.to_string()))?;
        settings_obj.insert("sandbox".to_string(), sandbox);
        Ok(Some(serde_json::Value::Object(settings_obj).to_string()))
    }

    /// Check Claude CLI version
    async fn check_claude_version(&self) -> Result<()> {
        // Skip if option is set OR environment variable is set
        if self.options.skip_version_check || std::env::var(SKIP_VERSION_CHECK_ENV).is_ok() {
            return Ok(());
        }

        let output = create_async_hidden_command(&self.cli_path)
            .arg("--version")
            .output()
            .await
            .map_err(|e| {
                ClaudeError::Connection(ConnectionError::new(format!(
                    "Failed to get Claude version: {}",
                    e
                )))
            })?;

        let version_output = String::from_utf8_lossy(&output.stdout);
        let version = version_output
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().next())
            .unwrap_or("")
            .trim();

        if !check_version(version) {
            warn!(
                "Claude Code CLI ({}) version {} is below minimum required version {}. Some features may not work correctly.",
                self.cli_path.display(),
                version,
                MIN_CLI_VERSION
            );
        }

        Ok(())
    }

    /// Build the process environment, with the TS SDK's semantics for `env`: the options'
    /// map replaces the inherited environment rather than merging into it.
    fn build_env(&self) -> HashMap<String, String> {
        let mut env: HashMap<String, String> = match &self.options.env {
            Some(env) => env.clone(),
            None => std::env::vars().collect(),
        };
        env.entry("CLAUDE_CODE_ENTRYPOINT".to_string())
            .or_insert_with(|| ENTRYPOINT.to_string());
        env.entry("CLAUDE_AGENT_SDK_VERSION".to_string())
            .or_insert_with(|| SDK_VERSION.to_string());
        if self.options.enable_file_checkpointing {
            env.insert(
                "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING".to_string(),
                "true".to_string(),
            );
        }
        if self.options.cli_dialect == CliDialect::TypeScript {
            env.entry("CLAUDE_CODE_SDK_READS_SESSION_STATE".to_string())
                .or_insert_with(|| "1".to_string());
        }
        env.remove("NODE_OPTIONS");
        if env.get("DEBUG_CLAUDE_AGENT_SDK").is_some_and(|v| truthy(v)) {
            env.insert("DEBUG".to_string(), "1".to_string());
        } else {
            env.remove("DEBUG");
        }
        env
    }

    /// The supervising task's handle, if the process was spawned.
    fn control(&self) -> Option<ProcessControl> {
        self.process.lock().ok().and_then(|guard| guard.clone())
    }

    fn aborted_error() -> ClaudeError {
        ClaudeError::Transport("Claude Code process aborted by user".to_string())
    }
}

/// Serialise an external server's config with its `type` field.
fn with_type<T: serde::Serialize>(config: &T, kind: &str) -> Result<serde_json::Value> {
    let mut value = serde_json::to_value(config)
        .map_err(|e| ClaudeError::InvalidConfig(format!("Failed to serialise MCP server: {e}")))?;
    if let Some(obj) = value.as_object_mut() {
        obj.insert("type".to_string(), serde_json::json!(kind));
    }
    Ok(value)
}

/// `outputFormat`'s schema, when it is `{"type": "json_schema", "schema": ...}`.
pub(crate) fn json_schema(opts: &ClaudeAgentOptions) -> Option<&serde_json::Value> {
    let output_format = opts.output_format.as_ref()?;
    if output_format.get("type").and_then(|t| t.as_str()) != Some("json_schema") {
        return None;
    }
    output_format.get("schema")
}

fn setting_source_name(source: &SettingSource) -> &'static str {
    match source {
        SettingSource::User => "user",
        SettingSource::Project => "project",
        SettingSource::Local => "local",
    }
}

/// Extra args (py 689-704), in key order so the command line is deterministic: `--k` for no
/// value, `--k=v` for a value starting with `-` (so it cannot be read as a flag), else `--k v`.
fn push_extra_args(args: &mut Vec<String>, extra_args: &HashMap<String, Option<String>>) {
    let mut extra: Vec<(&String, &Option<String>)> = extra_args.iter().collect();
    extra.sort_by(|a, b| a.0.cmp(b.0));
    for (flag, value) in extra {
        match value {
            None => args.push(format!("--{flag}")),
            Some(v) if v.starts_with('-') => args.push(format!("--{flag}={v}")),
            Some(v) => {
                args.push(format!("--{flag}"));
                args.push(v.clone());
            }
        }
    }
}

/// The `--settings` value the TypeScript SDK 0.3.329 builds from `settings` and `sandbox`, as
/// observed: `settings` (a JSON object, or a string holding one) gets `sandbox` merged into its
/// own `sandbox` object (keys already there keep their place, as a JavaScript spread keeps
/// them), and `failIfUnavailable: true` is added when `sandbox` has `enabled: true` and no
/// `failIfUnavailable` of its own. A `settings` string that is not a JSON object is a file
/// path, which cannot be merged, and is refused in the TypeScript SDK's words.
pub fn merge_sandbox_typescript(
    settings: Option<&str>,
    sandbox: &serde_json::Map<String, serde_json::Value>,
) -> Result<String> {
    use serde_json::Value;
    let mut settings_obj = match settings {
        None => serde_json::Map::new(),
        Some(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(obj)) => obj,
            _ => {
                return Err(ClaudeError::InvalidConfig(
                    "Cannot use both a settings file path and the sandbox option. Include the \
                     sandbox configuration in your settings file instead."
                        .to_string(),
                ));
            }
        },
    };
    let mut merged = match settings_obj.get("sandbox") {
        Some(Value::Object(existing)) => existing.clone(),
        _ => serde_json::Map::new(),
    };
    for (key, value) in sandbox {
        merged.insert(key.clone(), value.clone());
    }
    if sandbox.get("enabled") == Some(&Value::Bool(true))
        && !sandbox.contains_key("failIfUnavailable")
    {
        merged.insert("failIfUnavailable".to_string(), Value::Bool(true));
    }
    settings_obj.insert("sandbox".to_string(), Value::Object(merged));
    Ok(Value::Object(settings_obj).to_string())
}

/// The TS SDK's truthiness for an environment flag: `1`, `true`, `yes`, `on`, any case.
fn truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Reject skill names that cannot ride safely in a `Skill(name)` rule, ported from the Python
/// SDK's `_validate_skill_name` (subprocess_cli.py 112-174, MIT): the `--allowedTools` value is
/// split on commas and spaces outside parentheses with no escaping, so a name carrying a
/// delimiter cannot be passed reliably, and some names can never match a listed skill.
fn validate_skill_name(name: &str) -> Result<()> {
    let invalid = |why: &str| {
        Err(ClaudeError::InvalidConfig(format!(
            "Invalid skill name {name:?}: {why}"
        )))
    };
    if name.trim().is_empty() {
        return Err(ClaudeError::InvalidConfig(
            "Skill names must be non-empty strings".to_string(),
        ));
    }
    if name != name.trim() {
        return invalid(
            "leading or trailing whitespace can never match — the Skill tool trims the invoked name.",
        );
    }
    if name.chars().any(|c| {
        matches!(c, '(' | ')' | ',' | '\u{feff}')
            || (c as u32) <= 0x1f
            || (0x7f..=0x9f).contains(&(c as u32))
    }) {
        return invalid(
            "parentheses, commas, control characters, and byte-order marks are not allowed. \
             Names match the skill's directory name, or 'plugin:skill' for plugin-qualified skills.",
        );
    }
    if name == "*" {
        return invalid("use Skills::All to enable every skill.");
    }
    if name.ends_with(":*") || name.ends_with(" *") {
        return invalid(
            "wildcard-suffix names are not allowed; list each skill by its exact name.",
        );
    }
    if name.starts_with('/') {
        return invalid(
            "skill names may not start with '/'. The skills option takes the canonical name, \
             not the slash-command form.",
        );
    }
    if name.contains("\\\\") {
        return invalid(
            "consecutive backslashes are not allowed — the per-rule parser collapses them, so \
             the rule would name a different skill.",
        );
    }
    if name.ends_with('\\') {
        return invalid("names may not end with an unpaired backslash.");
    }
    Ok(())
}

#[async_trait]
impl Transport for SubprocessTransport {
    async fn connect(&self) -> Result<()> {
        // Note: cwd validation is done in new() for early error detection
        if self.abort.is_cancelled() {
            return Err(Self::aborted_error());
        }

        // A custom spawner owns where and how the CLI runs; probing a local binary would
        // bypass it.
        if self.options.spawn_claude_code_process.is_none() {
            self.check_claude_version().await?;
        }

        let spawn_options = self.spawn_options()?;
        let spawned = match &self.options.spawn_claude_code_process {
            Some(spawner) => spawner.spawn(spawn_options),
            None => default_spawn(spawn_options),
        }
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                ClaudeError::CliNotFound(CliNotFoundError::new(
                    format!("Claude Code not found at: {}", self.cli_path.display()),
                    Some(self.cli_path.clone()),
                ))
            } else {
                ClaudeError::Process(ProcessError::new(
                    format!("Failed to spawn Claude CLI process: {}", e),
                    None,
                    None,
                ))
            }
        })?;

        // Drain stderr whether or not anyone listens, so the CLI never blocks on a full pipe.
        if let Some(stderr) = spawned.stderr {
            let callback = self.options.stderr_callback.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr);
                let mut line = String::new();
                while let Ok(n) = reader.read_line(&mut line).await {
                    if n == 0 {
                        break;
                    }
                    if let Some(ref callback) = callback {
                        callback(line.clone());
                    }
                    line.clear();
                }
            });
        }

        let (kill_tx, kill_rx) = mpsc::unbounded_channel();
        let (exit_tx, exit_rx) = watch::channel(None);
        tokio::spawn(supervise(spawned.handle, kill_rx, exit_tx));
        let control = ProcessControl { kill_tx, exit_rx };

        *self.stdin.lock().await = Some(spawned.stdin);
        *self.stdout.lock().await = Some(BufReader::new(spawned.stdout));
        if let Ok(mut guard) = self.process.lock() {
            *guard = Some(control.clone());
        }
        self.ready.store(true, Ordering::SeqCst);

        // Cancellation: end the process the way close() does, from wherever the token is
        // cancelled. Stops watching once the process has exited.
        {
            let abort = self.abort.clone();
            let stdin = Arc::clone(&self.stdin);
            let ready = Arc::clone(&self.ready);
            let control = control.clone();
            tokio::spawn(async move {
                let mut exit_rx = control.exit_rx.clone();
                tokio::select! {
                    _ = abort.cancelled() => {
                        ready.store(false, Ordering::SeqCst);
                        shut_down(&stdin, &control).await;
                    }
                    _ = async { exit_rx.wait_for(|exit| exit.is_some()).await.is_ok() } => {}
                }
            });
        }

        // Send initial prompt based on type
        match &self.prompt {
            QueryPrompt::Text(text) => {
                let text_owned = text.clone();
                self.write(&text_owned).await?;
                self.end_input().await?;
            }
            QueryPrompt::Content(blocks) => {
                // Format as JSON user message for stream-json input format
                let user_message = serde_json::json!({
                    "type": "user",
                    "message": {
                        "role": "user",
                        "content": blocks
                    }
                });
                let content_json = serde_json::to_string(&user_message).map_err(|e| {
                    ClaudeError::Transport(format!("Failed to serialize content blocks: {}", e))
                })?;
                self.write(&content_json).await?;
                self.end_input().await?;
            }
            QueryPrompt::Streaming => {
                // Don't send initial prompt or close stdin - leave it open for streaming
            }
        }

        Ok(())
    }

    async fn write(&self, data: &str) -> Result<()> {
        if self.abort.is_cancelled() {
            return Err(Self::aborted_error());
        }
        let mut stdin_guard = self.stdin.lock().await;
        if let Some(ref mut stdin) = *stdin_guard {
            stdin
                .write_all(data.as_bytes())
                .await
                .map_err(|e| ClaudeError::Transport(format!("Failed to write to stdin: {}", e)))?;
            stdin
                .write_all(b"\n")
                .await
                .map_err(|e| ClaudeError::Transport(format!("Failed to write newline: {}", e)))?;
            stdin
                .flush()
                .await
                .map_err(|e| ClaudeError::Transport(format!("Failed to flush stdin: {}", e)))?;
            Ok(())
        } else {
            Err(ClaudeError::Transport("stdin not available".to_string()))
        }
    }

    fn read_messages(&self) -> Pin<Box<dyn Stream<Item = Result<serde_json::Value>> + Send + '_>> {
        let stdout = Arc::clone(&self.stdout);
        let max_buffer_size = self.max_buffer_size;
        let abort = self.abort.clone();

        Box::pin(async_stream::stream! {
            let mut stdout_guard = stdout.lock().await;
            if let Some(ref mut reader) = *stdout_guard {
                let mut line = String::new();

                loop {
                    line.clear();
                    let read = tokio::select! {
                        biased;
                        _ = abort.cancelled() => {
                            yield Err(Self::aborted_error());
                            break;
                        }
                        read = reader.read_line(&mut line) => read,
                    };
                    match read {
                        Ok(0) => {
                            // EOF
                            break;
                        }
                        Ok(n) => {
                            // Bound each message, not the whole session (py 1065-1073).
                            if n > max_buffer_size {
                                yield Err(ClaudeError::JsonDecode(JsonDecodeError::new(
                                    format!(
                                        "JSON message exceeded maximum buffer size of {} bytes",
                                        max_buffer_size
                                    ),
                                    String::new(),
                                )));
                                break;
                            }

                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            // Non-JSON output some CLI builds write to stdout (e.g.
                            // `[SandboxDebug] ...`) carries no message (py 213-235).
                            if !trimmed.starts_with('{') {
                                debug!("Skipping non-JSON line from CLI stdout: {}", trimmed.chars().take(200).collect::<String>());
                                continue;
                            }

                            match serde_json::from_str::<serde_json::Value>(trimmed) {
                                Ok(json) => {
                                    yield Ok(json);
                                }
                                Err(e) => {
                                    yield Err(ClaudeError::JsonDecode(JsonDecodeError::new(
                                        format!("Failed to parse JSON: {}", e),
                                        trimmed.to_string(),
                                    )));
                                }
                            }
                        }
                        Err(e) => {
                            yield Err(ClaudeError::Transport(format!("Failed to read line: {}", e)));
                            break;
                        }
                    }
                }
            }
        })
    }

    async fn close(&self) -> Result<()> {
        self.ready.store(false, Ordering::SeqCst);
        let Some(control) = self.control() else {
            // Never spawned
            if let Some(mut stdin) = self.stdin.lock().await.take() {
                let _ = stdin.shutdown().await;
            }
            return Ok(());
        };

        match shut_down(&self.stdin, &control).await {
            // Note: Claude CLI may exit with non-zero status (e.g., exit code 1) even after
            // successfully completing a query. This is normal behavior - the Result message
            // is the authoritative indicator of success/failure, not the exit code.
            Some(exit) if !exit.success() => warn!(
                "Claude CLI exited with non-zero status (exit code {:?}, signal {:?}). This is often normal.",
                exit.code, exit.signal
            ),
            Some(_) => {}
            None => {
                return Err(ClaudeError::Process(ProcessError::new(
                    "Claude Code process did not exit after SIGKILL".to_string(),
                    None,
                    None,
                )));
            }
        }
        Ok(())
    }

    fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst) && !self.abort.is_cancelled()
    }

    async fn end_input(&self) -> Result<()> {
        if let Some(mut stdin) = self.stdin.lock().await.take() {
            stdin
                .shutdown()
                .await
                .map_err(|e| ClaudeError::Transport(format!("Failed to close stdin: {}", e)))?;
        }
        Ok(())
    }
}

impl Drop for SubprocessTransport {
    fn drop(&mut self) {
        // Dropped without close(): stop the process now rather than leave it running.
        if let Some(control) = self.control()
            && control.exited().is_none()
        {
            let _ = control.kill_tx.send(KillSignal::Kill);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use std::time::Instant;

    fn options() -> ClaudeAgentOptions {
        ClaudeAgentOptions::builder()
            .cli_path("/opt/claude")
            .skip_version_check(true)
            .build()
    }

    fn args(prompt: QueryPrompt, options: ClaudeAgentOptions) -> Vec<String> {
        SubprocessTransport::new(prompt, options)
            .unwrap()
            .build_command()
            .unwrap()
    }

    #[test]
    fn streaming_defaults_are_exact() {
        assert_eq!(
            args(QueryPrompt::Streaming, options()),
            [
                "--output-format",
                "stream-json",
                "--verbose",
                "--system-prompt",
                "",
                "--input-format",
                "stream-json"
            ]
        );
    }

    #[test]
    fn text_prompt_has_no_stream_json_input() {
        let a = args(QueryPrompt::Text("hi".into()), options());
        assert!(!a.contains(&"--input-format".to_string()));
        // The prompt goes over stdin, never on the command line.
        assert!(!a.contains(&"hi".to_string()));
    }

    #[test]
    fn content_prompt_uses_stream_json_input() {
        let a = args(QueryPrompt::Content(vec![]), options());
        assert_eq!(a[a.len() - 2..], ["--input-format", "stream-json"]);
    }

    #[test]
    fn add_dirs_are_passed_once() {
        let mut o = options();
        o.add_dirs = vec!["/a".into()];
        let a = args(QueryPrompt::Streaming, o);
        assert_eq!(a.iter().filter(|x| *x == "--add-dir").count(), 1);
    }

    #[test]
    fn skill_names_are_validated() {
        for bad in [
            "", " a", "a,b", "a(b)", "*", "p:*", "/x", "a\\\\b", "a\\", "a\u{7}",
        ] {
            assert!(validate_skill_name(bad).is_err(), "{bad:?} accepted");
        }
        for good in ["pdf", "plugin:skill", "with space", "a\\b"] {
            assert!(validate_skill_name(good).is_ok(), "{good:?} refused");
        }
    }

    #[test]
    fn truthy_matches_ts_sdk() {
        for v in ["1", "true", "TRUE", " yes ", "on"] {
            assert!(truthy(v));
        }
        for v in ["", "0", "false", "no", "off", "2"] {
            assert!(!truthy(v));
        }
    }

    // ---- process lifecycle, with stand-in scripts (never the real CLI) ----

    #[cfg(unix)]
    fn script(body: &str) -> (tempdir::Dir, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir::Dir::new();
        let path = dir.0.join("fake-claude");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, path)
    }

    /// A throwaway directory, removed on drop.
    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                let p = std::env::temp_dir().join(format!("eo-options-{}", uuid::Uuid::new_v4()));
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[cfg(unix)]
    fn transport(cli: &std::path::Path, token: Option<CancellationToken>) -> SubprocessTransport {
        let mut o = ClaudeAgentOptions::builder()
            .cli_path(cli)
            .skip_version_check(true)
            .build();
        o.abort_controller = token;
        SubprocessTransport::new(QueryPrompt::Streaming, o).unwrap()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn close_waits_for_a_cli_that_exits_on_stdin_eof() {
        let (_dir, cli) = script("exec cat >/dev/null");
        let t = transport(&cli, None);
        t.connect().await.unwrap();
        let started = Instant::now();
        t.close().await.unwrap();
        assert!(started.elapsed() < GRACEFUL_EXIT_TIMEOUT);
        assert_eq!(t.control().unwrap().exited().unwrap().code, Some(0));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn abort_ends_reading_and_terminates_the_process() {
        // Ignores stdin, so only the signal after the grace period ends it.
        let (_dir, cli) = script("exec sleep 30");
        let token = CancellationToken::new();
        let t = transport(&cli, Some(token.clone()));
        t.connect().await.unwrap();
        let control = t.control().unwrap();

        let started = Instant::now();
        let reader = async {
            let mut stream = t.read_messages();
            let first = stream.next().await;
            let rest = stream.next().await;
            (first, rest)
        };
        let (read, ()) = tokio::join!(reader, async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            token.cancel();
        });
        match read {
            (Some(Err(ClaudeError::Transport(msg))), None) => assert!(msg.contains("aborted")),
            other => panic!("expected one abort error then the end, got {other:?}"),
        }
        assert!(!t.is_ready());
        assert!(t.write("{}").await.is_err());

        let exit = control
            .wait_exit(GRACEFUL_EXIT_TIMEOUT + Duration::from_secs(3))
            .await
            .expect("process still running");
        assert_eq!(exit.signal, Some(15), "ended by SIGTERM: {exit:?}");
        assert!(started.elapsed() >= GRACEFUL_EXIT_TIMEOUT);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn abort_before_connect_spawns_nothing() {
        let (dir, cli) = script(&format!("touch {}/spawned", "$(dirname \"$0\")"));
        let token = CancellationToken::new();
        token.cancel();
        let t = transport(&cli, Some(token));
        assert!(t.connect().await.is_err());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!dir.0.join("spawned").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn close_escalates_to_kill_when_terminate_is_ignored() {
        // `trap '' TERM` survives exec, so sleep ignores SIGTERM.
        let (_dir, cli) = script("trap '' TERM\nexec sleep 60");
        let t = transport(&cli, None);
        t.connect().await.unwrap();
        let started = Instant::now();
        t.close().await.unwrap();
        let exit = t.control().unwrap().exited().unwrap();
        assert_eq!(exit.signal, Some(9), "ended by SIGKILL: {exit:?}");
        assert!(started.elapsed() >= GRACEFUL_EXIT_TIMEOUT + TERMINATE_TIMEOUT);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn drop_kills_the_process() {
        let (_dir, cli) = script("exec sleep 30");
        let t = transport(&cli, None);
        t.connect().await.unwrap();
        let control = t.control().unwrap();
        drop(t);
        let exit = control
            .wait_exit(Duration::from_secs(5))
            .await
            .expect("still running");
        assert_eq!(exit.signal, Some(9));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn default_spawn_gives_exactly_the_built_environment() {
        let dir = tempdir::Dir::new();
        let out = dir.0.join("env.txt");
        let (_sdir, cli) = script(&format!("/usr/bin/env > {}", out.display()));
        let env: HashMap<String, String> = [("ONLY_THIS".to_string(), "1".to_string())].into();
        let o = ClaudeAgentOptions::builder()
            .cli_path(&cli)
            .skip_version_check(true)
            .env(env)
            .build();
        let t = SubprocessTransport::new(QueryPrompt::Streaming, o).unwrap();
        t.connect().await.unwrap();
        t.close().await.unwrap();
        let mut seen: Vec<String> = std::fs::read_to_string(&out)
            .unwrap()
            .lines()
            .map(|l| l.split('=').next().unwrap().to_string())
            .collect();
        seen.sort();
        // /bin/sh may export PWD/SHLVL/_ itself; nothing of this process's environment leaks.
        seen.retain(|k| !matches!(k.as_str(), "PWD" | "SHLVL" | "_" | "OLDPWD"));
        assert_eq!(
            seen,
            [
                "CLAUDE_AGENT_SDK_VERSION",
                "CLAUDE_CODE_ENTRYPOINT",
                "ONLY_THIS"
            ]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stderr_is_drained_to_the_callback() {
        let (_dir, cli) = script("echo oops >&2\nexec cat >/dev/null");
        let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&lines);
        let o = ClaudeAgentOptions::builder()
            .cli_path(&cli)
            .skip_version_check(true)
            .stderr_callback(Arc::new(move |l: String| sink.lock().unwrap().push(l)))
            .build();
        let t = SubprocessTransport::new(QueryPrompt::Streaming, o).unwrap();
        t.connect().await.unwrap();
        t.close().await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(*lines.lock().unwrap(), ["oops\n"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reading_skips_non_json_lines_and_bounds_each_message_not_the_session() {
        // Three messages of ~40 bytes with a 64-byte limit: a session-wide bound would stop.
        let (_dir, cli) = script(
            "echo '[SandboxDebug] noise'\nfor i in 1 2 3; do echo '{\"type\":\"x\",\"pad\":\"0123456789abcdef\"}'; done",
        );
        let mut o = ClaudeAgentOptions::builder()
            .cli_path(&cli)
            .skip_version_check(true)
            .build();
        o.max_buffer_size = Some(64);
        let t = SubprocessTransport::new(QueryPrompt::Streaming, o).unwrap();
        t.connect().await.unwrap();
        let got: Vec<_> = t.read_messages().collect().await;
        assert_eq!(got.len(), 3);
        assert!(got.iter().all(|m| m.is_ok()));
    }
}
