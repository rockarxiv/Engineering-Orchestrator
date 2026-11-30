//! Configuration types for Claude Agent SDK

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use typed_builder::TypedBuilder;

use super::efficiency::EfficiencyConfig;
use super::hooks::{HookEvent, HookMatcher, RawHooks};
use super::mcp::McpServers;
use super::permissions::CanUseToolCallback;
use super::plugin::SdkPluginConfig;
use crate::internal::transport::spawn::{ProcessSpawner, SpawnOptions};
use tokio_util::sync::CancellationToken;

/// Main configuration options for Claude Agent (`Options` in the TS SDK).
///
/// How each option reaches the CLI (flag, environment variable or stdin) is listed in
/// `eo-changes/options.md`; [`ClaudeAgentOptions::to_spawn_options`] shows the result.
#[derive(Clone, TypedBuilder)]
#[builder(doc)]
pub struct ClaudeAgentOptions {
    /// Base set of built-in tools (`tools`): `--tools a,b`; an empty list is `--tools ""`
    /// (no built-in tools); the `claude_code` preset is `--tools default`.
    #[builder(default, setter(into, strip_option))]
    pub tools: Option<Tools>,
    /// List of allowed tool names
    #[builder(default, setter(into))]
    pub allowed_tools: Vec<String>,
    /// System prompt configuration
    #[builder(default, setter(into, strip_option))]
    pub system_prompt: Option<SystemPrompt>,
    /// MCP server configuration
    #[builder(default)]
    pub mcp_servers: McpServers,
    /// Permission mode (`permissionMode`): `--permission-mode <mode>`.
    #[builder(default, setter(strip_option))]
    pub permission_mode: Option<PermissionMode>,
    /// `allowDangerouslySkipPermissions`: `--allow-dangerously-skip-permissions`. The TS SDK
    /// asks for it beside `PermissionMode::BypassPermissions`; like the TS SDK, nothing here
    /// ties the two together.
    #[builder(default = false)]
    pub allow_dangerously_skip_permissions: bool,
    /// Whether to continue the conversation
    #[builder(default = false)]
    pub continue_conversation: bool,
    /// Session ID to resume (`resume`): `--resume=<id>` (equals form, so a value starting with
    /// `-` cannot be read as another flag).
    #[builder(default, setter(into, strip_option))]
    pub resume: Option<String>,
    /// Maximum number of turns
    #[builder(default, setter(strip_option))]
    pub max_turns: Option<u32>,
    /// List of disallowed tool names
    #[builder(default, setter(into))]
    pub disallowed_tools: Vec<String>,
    /// Model to use
    #[builder(default, setter(into, strip_option))]
    pub model: Option<String>,
    /// Fallback model to use if primary model fails
    #[builder(default, setter(into, strip_option))]
    pub fallback_model: Option<String>,
    /// Beta features to enable
    /// See https://docs.anthropic.com/en/api/beta-headers
    #[builder(default, setter(into))]
    pub betas: Vec<SdkBeta>,
    /// Maximum budget in USD for the conversation
    #[builder(default, setter(strip_option))]
    pub max_budget_usd: Option<f64>,
    /// Maximum tokens for thinking blocks: `--max-thinking-tokens <n>`. Deprecated in favour
    /// of [`thinking`](Self::thinking), which wins when both are set.
    #[builder(default, setter(strip_option))]
    pub max_thinking_tokens: Option<u32>,
    /// Thinking behaviour (`thinking`), see [`ThinkingConfig`].
    #[builder(default, setter(strip_option))]
    pub thinking: Option<ThinkingConfig>,
    /// Effort level (`effort`): `--effort <level>`.
    #[builder(default, setter(strip_option))]
    pub effort: Option<Effort>,
    /// Tool name for permission prompts
    #[builder(default, setter(into, strip_option))]
    pub permission_prompt_tool_name: Option<String>,
    /// Working directory
    #[builder(default, setter(into, strip_option))]
    pub cwd: Option<PathBuf>,
    /// Path to the Claude Code executable (`pathToClaudeCodeExecutable`). When unset the CLI
    /// is looked for on the machine, unless a spawner is set, in which case the command handed
    /// to it is `claude` and resolving it is the spawner's business.
    #[builder(default, setter(into, strip_option))]
    pub cli_path: Option<PathBuf>,
    /// Settings (`settings`): a settings file path or a JSON object as a string, passed as
    /// `--settings <value>`. To pass a settings object, serialise it
    /// (`serde_json::to_string(&value)`). Merged with [`sandbox`](Self::sandbox) when both are
    /// set.
    #[builder(default, setter(into, strip_option))]
    pub settings: Option<String>,
    /// Additional directories to include
    #[builder(default, setter(into))]
    pub add_dirs: Vec<PathBuf>,
    /// Environment of the Claude Code process (`env`), with the TS SDK's semantics:
    ///
    /// - `None`: the process inherits this process's environment.
    /// - `Some(map)`: the map **replaces** the environment entirely; it is not merged with the
    ///   inherited one. Include `PATH`, `HOME`, credentials and so on yourself if the CLI needs
    ///   them (e.g. start from `std::env::vars().collect()`).
    ///
    /// Either way, as the TS SDK does, the SDK then sets `CLAUDE_CODE_ENTRYPOINT` (`sdk-rs`) and
    /// `CLAUDE_AGENT_SDK_VERSION` only if they are absent, sets
    /// `CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING=true` when
    /// [`enable_file_checkpointing`](Self::enable_file_checkpointing) is on, removes
    /// `NODE_OPTIONS`, and sets `DEBUG=1` if `DEBUG_CLAUDE_AGENT_SDK` is truthy (`1`, `true`,
    /// `yes`, `on`) or removes `DEBUG` otherwise. The result is the whole environment handed to
    /// the spawner.
    #[builder(default, setter(strip_option))]
    pub env: Option<HashMap<String, String>>,
    /// Extra CLI arguments (`extraArgs`): keys without `--`; `None` is a boolean flag. A value
    /// starting with `-` is passed as `--key=value` so it cannot be read as a flag of its own;
    /// others as `--key value`. Emitted in key order.
    #[builder(default)]
    pub extra_args: HashMap<String, Option<String>>,
    /// Maximum buffer size for subprocess output
    #[builder(default, setter(strip_option))]
    pub max_buffer_size: Option<usize>,
    /// Callback for stderr output
    #[builder(default, setter(strip_option))]
    pub stderr_callback: Option<Arc<dyn Fn(String) + Send + Sync>>,
    /// Callback for tool usage permission
    #[builder(default, setter(strip_option))]
    pub can_use_tool: Option<CanUseToolCallback>,
    /// Hook callbacks
    #[builder(default, setter(strip_option))]
    pub hooks: Option<HashMap<HookEvent, Vec<HookMatcher>>>,
    /// Hooks that work on the wire values (see [`RawHookCallback`](super::hooks::RawHookCallback)),
    /// registered after [`hooks`](Self::hooks) in the order given, so their callback ids follow
    /// the order of the list. `Some(vec![])` registers none but still sends `"hooks": {}`
    /// under [`CliDialect::TypeScript`].
    #[builder(default, setter(strip_option))]
    pub raw_hooks: Option<RawHooks>,
    /// Which official SDK's way of talking to the CLI to follow; see [`CliDialect`].
    #[builder(default)]
    pub cli_dialect: CliDialect,
    /// User identifier
    #[builder(default, setter(into, strip_option))]
    pub user: Option<String>,
    /// Whether to include partial messages in stream (`includePartialMessages`):
    /// `--include-partial-messages`.
    #[builder(default = false)]
    pub include_partial_messages: bool,
    /// Whether to fork the session (`forkSession`): `--fork-session`.
    #[builder(default = false)]
    pub fork_session: bool,
    /// `persistSession` (default `true`). `false` is `--no-session-persistence`: nothing is
    /// written under `~/.claude/projects` and the session cannot be resumed.
    #[builder(default = true)]
    pub persist_session: bool,
    /// `promptSuggestions`: `--prompt-suggestions=true|false`. When on, the CLI sends a
    /// `prompt_suggestion` message after each turn's `result`. `None` leaves the CLI's default.
    #[builder(default, setter(strip_option))]
    pub prompt_suggestions: Option<bool>,
    /// Custom agent definitions
    #[builder(default, setter(strip_option))]
    pub agents: Option<HashMap<String, AgentDefinition>>,
    /// Setting sources to load (`settingSources`): `--setting-sources=<a,b>`.
    ///
    /// When `None`, no flag is passed and the CLI loads all sources (its default), as with the
    /// TS SDK. `Some(vec![])` is `--setting-sources=`, which loads no filesystem settings.
    ///
    /// Programmatic options (like `agents`, `allowed_tools`) always override filesystem settings.
    #[builder(default, setter(strip_option))]
    pub setting_sources: Option<Vec<SettingSource>>,
    /// Skills to enable (`skills`), see [`Skills`]. On the command line, `All` adds `Skill` to
    /// `--allowedTools` and a list adds `Skill(<name>)` per name (names are validated). `None`
    /// is no SDK configuration at all, which is **not** "skills off": the CLI's defaults apply.
    ///
    /// The TS and Python SDKs also send a list in the `initialize` control request (`skills`),
    /// which is what hides unlisted skills from the model's listing; that belongs to the
    /// control protocol, which reads it from here.
    #[builder(default, setter(into, strip_option))]
    pub skills: Option<Skills>,
    /// `strictMcpConfig`: `--strict-mcp-config`, so only the servers given here (and in an
    /// `--mcp-config` passed through `extra_args`) are used.
    #[builder(default = false)]
    pub strict_mcp_config: bool,
    /// `mcpServersDelivery`: how stdio/SSE/HTTP servers in [`mcp_servers`](Self::mcp_servers)
    /// reach the CLI. `None` and `Some(Argv)` both mean one `--mcp-config` flag.
    #[builder(default, setter(strip_option))]
    pub mcp_servers_delivery: Option<McpServersDelivery>,
    /// Sandbox configuration for bash command isolation
    /// Filesystem and network restrictions are derived from permission rules (Read/Edit/WebFetch),
    /// not from these sandbox settings.
    #[builder(default, setter(strip_option))]
    pub sandbox: Option<SandboxSettings>,
    /// Plugins (`plugins`): `--plugin-dir <path>` each, or `--plugin-dir-no-mcp=<path>` for one
    /// with `skip_mcp_discovery`.
    #[builder(default, setter(into))]
    pub plugins: Vec<SdkPluginConfig>,
    /// Output format for structured outputs (`outputFormat`): `--json-schema <schema>`.
    /// Example: `json!({"type": "json_schema", "schema": {"type": "object", "properties": {...}}})`
    #[builder(default, setter(strip_option))]
    pub output_format: Option<serde_json::Value>,
    /// Enable file checkpointing to track file changes during the session.
    /// When enabled, files can be rewound to their state at any user message
    /// using `ClaudeClient.rewind_files()`.
    #[builder(default = false)]
    pub enable_file_checkpointing: bool,

    /// Skip CLI version check on connect (default: false).
    /// When true, saves ~100-500ms by skipping the version compatibility check.
    /// Use when you know the CLI version is compatible.
    #[builder(default = false)]
    pub skip_version_check: bool,

    /// Enable verbose CLI output (default: true).
    ///
    /// **Note:** This option is currently ignored because the SDK uses `--output-format=stream-json`
    /// which requires `--verbose` to be enabled. The CLI enforces this constraint.
    #[builder(default = true)]
    pub verbose: bool,

    /// Efficiency configuration for built-in efficiency hooks.
    ///
    /// When configured, the SDK automatically injects hooks to:
    /// - Remind about working directory at prompt submission
    /// - Track execution metrics (edits per file, build attempts, etc.)
    /// - Provide efficiency feedback and warnings when execution stops
    ///
    /// # Example
    ///
    /// ```no_run
    /// use claude_agent_sdk_rs::{ClaudeAgentOptions, EfficiencyConfig};
    ///
    /// let options = ClaudeAgentOptions::builder()
    ///     .efficiency(EfficiencyConfig::enabled())
    ///     .build();
    /// ```
    #[builder(default, setter(strip_option))]
    pub efficiency: Option<EfficiencyConfig>,

    /// `spawnClaudeCodeProcess`: starts the CLI instead of the default local spawn, so the
    /// caller owns the process (and its tree) and can run it anywhere. Given the program,
    /// arguments, working directory and complete environment; returns the child's stdio and a
    /// handle the transport waits on and stops it with. See [`ProcessSpawner`].
    ///
    /// When set, the SDK does not run `<cli> --version` itself, does not search the machine
    /// for the CLI, and does not check that `cwd` exists locally.
    #[builder(default, setter(strip_option))]
    pub spawn_claude_code_process: Option<std::sync::Arc<dyn ProcessSpawner>>,

    /// `abortController`: cancelling the token ends the session. Reading stops (the stream
    /// yields one error and ends), writes fail, stdin is closed, and the process is given
    /// the TS SDK's grace period (2 s) to exit before [`KillSignal::Terminate`] and, 5 s later,
    /// [`KillSignal::Kill`]. A token already cancelled makes `connect()` fail without spawning.
    ///
    /// [`KillSignal::Terminate`]: crate::KillSignal::Terminate
    /// [`KillSignal::Kill`]: crate::KillSignal::Kill
    #[builder(default, setter(strip_option))]
    pub abort_controller: Option<CancellationToken>,
}

impl ClaudeAgentOptions {
    /// The [`SpawnOptions`] the spawner is handed for a streaming session (what
    /// [`ClaudeClient::connect`](crate::ClaudeClient::connect) starts): program, arguments,
    /// working directory and the complete environment. Starts nothing; but without
    /// [`cli_path`](Self::cli_path) or a spawner it looks for the CLI on the machine, which
    /// runs `claude --version`.
    pub fn to_spawn_options(&self) -> crate::errors::Result<SpawnOptions> {
        crate::internal::transport::subprocess::streaming_spawn_options(self)
    }
}

impl Default for ClaudeAgentOptions {
    fn default() -> Self {
        Self::builder().build()
    }
}

/// System prompt configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SystemPrompt {
    /// Direct text prompt
    Text(String),
    /// Preset-based prompt
    Preset(SystemPromptPreset),
}

impl From<String> for SystemPrompt {
    fn from(text: String) -> Self {
        SystemPrompt::Text(text)
    }
}

impl From<&str> for SystemPrompt {
    fn from(text: &str) -> Self {
        SystemPrompt::Text(text.to_string())
    }
}

/// System prompt preset
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemPromptPreset {
    /// Type field (always "preset")
    #[serde(rename = "type")]
    pub type_: String,
    /// Preset name (e.g., "claude_code")
    pub preset: String,
    /// Text to append to the preset
    #[serde(skip_serializing_if = "Option::is_none")]
    pub append: Option<String>,
}

impl SystemPromptPreset {
    /// Create a new preset with the given name
    pub fn new(preset: impl Into<String>) -> Self {
        Self {
            type_: "preset".to_string(),
            preset: preset.into(),
            append: None,
        }
    }

    /// Create a preset with appended text
    pub fn with_append(preset: impl Into<String>, append: impl Into<String>) -> Self {
        Self {
            type_: "preset".to_string(),
            preset: preset.into(),
            append: Some(append.into()),
        }
    }
}

/// Permission mode for tool execution (`PermissionMode` in the TS SDK)
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PermissionMode {
    /// Default permission mode
    #[serde(rename = "default")]
    Default,
    /// Accept edits automatically
    AcceptEdits,
    /// Plan mode
    #[serde(rename = "plan")]
    Plan,
    /// Bypass all permissions
    BypassPermissions,
    /// Don't prompt; deny anything not pre-approved
    DontAsk,
    /// A model classifier approves or denies each call
    Auto,
}

impl PermissionMode {
    /// The CLI's spelling (`--permission-mode` value and `set_permission_mode` mode).
    pub fn as_str(&self) -> &'static str {
        match self {
            PermissionMode::Default => "default",
            PermissionMode::AcceptEdits => "acceptEdits",
            PermissionMode::Plan => "plan",
            PermissionMode::BypassPermissions => "bypassPermissions",
            PermissionMode::DontAsk => "dontAsk",
            PermissionMode::Auto => "auto",
        }
    }
}

/// Effort level (`EffortLevel` in the TS SDK): `--effort <level>`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    /// `low`
    Low,
    /// `medium`
    Medium,
    /// `high`
    High,
    /// `xhigh`
    Xhigh,
    /// `max`
    Max,
}

impl Effort {
    /// The CLI's spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// Whether thinking text comes back (`display` in the TS SDK's thinking config):
/// `--thinking-display <value>`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingDisplay {
    /// Summarised thinking text is returned.
    Summarized,
    /// Thinking text is withheld.
    Omitted,
}

impl ThinkingDisplay {
    /// The CLI's spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            ThinkingDisplay::Summarized => "summarized",
            ThinkingDisplay::Omitted => "omitted",
        }
    }
}

/// Thinking behaviour (`ThinkingConfig` in the TS SDK). Takes precedence over the deprecated
/// `max_thinking_tokens`.
///
/// - `Adaptive`: `--thinking adaptive`
/// - `Enabled` with a budget: `--max-thinking-tokens <n>`; without one: `--thinking adaptive`
///   (as the TS SDK does, its `budgetTokens` being optional)
/// - `Disabled`: `--thinking disabled`
///
/// and, unless disabled, `--thinking-display <display>` when `display` is set.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ThinkingConfig {
    /// Claude decides when and how much to think.
    Adaptive {
        /// Whether thinking text is returned.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<ThinkingDisplay>,
    },
    /// A fixed thinking budget (older models).
    Enabled {
        /// Thinking token budget.
        #[serde(
            default,
            rename = "budgetTokens",
            skip_serializing_if = "Option::is_none"
        )]
        budget_tokens: Option<u32>,
        /// Whether thinking text is returned.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<ThinkingDisplay>,
    },
    /// No extended thinking.
    Disabled,
}

impl ThinkingConfig {
    /// `{ type: "adaptive" }`
    pub fn adaptive() -> Self {
        ThinkingConfig::Adaptive { display: None }
    }

    /// `{ type: "adaptive", display: "summarized" }`
    pub fn adaptive_summarized() -> Self {
        ThinkingConfig::Adaptive {
            display: Some(ThinkingDisplay::Summarized),
        }
    }
}

/// Which skills to enable (`skills` in the TS SDK: `string[] | 'all'`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skills {
    /// Every discovered skill (`'all'`).
    All,
    /// Only these, by SKILL.md name / directory name, or `plugin:skill`. Empty enables none.
    List(Vec<String>),
}

impl Skills {
    /// The listed names, or `None` for [`Skills::All`] (what the `initialize` request carries).
    pub fn names(&self) -> Option<&[String]> {
        match self {
            Skills::All => None,
            Skills::List(names) => Some(names),
        }
    }
}

impl From<Vec<String>> for Skills {
    fn from(names: Vec<String>) -> Self {
        Skills::List(names)
    }
}

impl From<Vec<&str>> for Skills {
    fn from(names: Vec<&str>) -> Self {
        Skills::List(names.into_iter().map(String::from).collect())
    }
}

impl<const N: usize> From<[&str; N]> for Skills {
    fn from(names: [&str; N]) -> Self {
        Skills::List(names.into_iter().map(String::from).collect())
    }
}

/// Which official SDK this one talks to the CLI like (EO-CHANGES.md, "The TypeScript dialect").
///
/// Both dialects give the CLI the same options; they differ in where and how each is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CliDialect {
    /// As this crate always has, following the Python SDK: the system prompt and prompt
    /// suggestions as flags (`--system-prompt`, `--append-system-prompt`,
    /// `--prompt-suggestions=`), agents as `--agents`, the flags in the Python SDK's order and
    /// mostly as `--flag value`, and `"hooks": null` in `initialize` when there are none.
    #[default]
    Python,
    /// As the TypeScript SDK 0.3.329 does, for a caller that must be indistinguishable from it
    /// to the CLI:
    ///
    /// - the flags in the TypeScript SDK's order, as `--flag=value` (except `--mcp-config` and
    ///   `--settings`, which it writes as two arguments, and `extra_args`);
    /// - `initialize` carries `jsonSchema` (also passed as `--json-schema=`), `systemPrompt`
    ///   (`[text]`, `[""]` when unset) or `appendSystemPrompt` for a preset, `agents`, the
    ///   `skills` list and `promptSuggestions`, in that order, and none of them is a flag;
    /// - `hooks` is left out of `initialize` when neither `hooks` nor `raw_hooks` is set;
    /// - `CLAUDE_CODE_SDK_READS_SESSION_STATE=1` is set unless the environment has it (the
    ///   `session_state_changed` frames it asks for are consumed by the reader);
    /// - `sandbox` is merged into the settings object's own `sandbox`, with
    ///   `failIfUnavailable: true` added when it is enabled and says nothing about it, and a
    ///   settings file path beside a sandbox is an error.
    ///
    /// `CLAUDE_CODE_ENTRYPOINT` and `CLAUDE_AGENT_SDK_VERSION` are not changed by the dialect:
    /// set them in [`ClaudeAgentOptions::env`] to say something other than `sdk-rs` and this
    /// crate's version.
    TypeScript,
}

/// How MCP servers that the CLI runs or connects to reach it (`mcpServersDelivery`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum McpServersDelivery {
    /// One `--mcp-config <json>` flag (the TS SDK's default). Server `env` and `headers` are
    /// then on the command line.
    #[default]
    Argv,
    /// In the `initialize` control request, with the CLI started with `--await-initialize`.
    /// **Not supported by this crate yet**: the control request field is not documented in
    /// the TS SDK's declarations, so choosing it fails at spawn rather than silently dropping
    /// the servers.
    Initialize,
}

/// Controls which filesystem-based configuration sources the SDK loads settings from.
///
/// When multiple sources are loaded, settings are merged with this precedence (highest to lowest):
/// 1. `Local`
/// 2. `Project`
/// 3. `User`
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SettingSource {
    /// User settings from `~/.claude/settings.json`
    User,
    /// Project settings from `.claude/settings.json` (team-shared settings)
    Project,
    /// Local settings from `.claude/settings.local.json` (highest priority, git-ignored)
    Local,
}

/// Custom agent definition
#[derive(Debug, Clone, Serialize, Deserialize, TypedBuilder)]
#[builder(doc)]
pub struct AgentDefinition {
    /// Agent description
    #[builder(setter(into))]
    pub description: String,
    /// Agent prompt
    #[builder(setter(into))]
    pub prompt: String,
    /// Tools available to the agent
    #[serde(skip_serializing_if = "Option::is_none")]
    #[builder(default, setter(into, strip_option))]
    pub tools: Option<Vec<String>>,
    /// Model to use for the agent
    #[serde(skip_serializing_if = "Option::is_none")]
    #[builder(default, setter(strip_option))]
    pub model: Option<AgentModel>,
}

/// Model selection for agents
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AgentModel {
    /// Claude Sonnet
    Sonnet,
    /// Claude Opus
    Opus,
    /// Claude Haiku
    Haiku,
    /// Inherit from parent
    Inherit,
}

/// SDK Beta features
/// See https://docs.anthropic.com/en/api/beta-headers
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum SdkBeta {
    /// Extended context window (1M tokens)
    #[serde(rename = "context-1m-2025-08-07")]
    Context1M,
}

/// Tools configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Tools {
    /// List of tool names
    List(Vec<String>),
    /// Preset configuration
    Preset(ToolsPreset),
}

/// Tools preset configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolsPreset {
    /// Type field (always "preset")
    #[serde(rename = "type")]
    pub type_: String,
    /// Preset name (e.g., "claude_code")
    pub preset: String,
}

// Conversion implementations for Tools to allow ergonomic API usage
// e.g., .tools(["Write"]) instead of .tools(Tools::from(vec!["Write"]))

impl From<Vec<String>> for Tools {
    fn from(list: Vec<String>) -> Self {
        Tools::List(list)
    }
}

impl From<Vec<&str>> for Tools {
    fn from(list: Vec<&str>) -> Self {
        Tools::List(list.into_iter().map(String::from).collect())
    }
}

impl<const N: usize> From<[&str; N]> for Tools {
    fn from(arr: [&str; N]) -> Self {
        Tools::List(arr.into_iter().map(String::from).collect())
    }
}

impl<const N: usize> From<[String; N]> for Tools {
    fn from(arr: [String; N]) -> Self {
        Tools::List(arr.into_iter().collect())
    }
}

impl From<&[&str]> for Tools {
    fn from(slice: &[&str]) -> Self {
        Tools::List(slice.iter().map(|s| s.to_string()).collect())
    }
}

impl From<ToolsPreset> for Tools {
    fn from(preset: ToolsPreset) -> Self {
        Tools::Preset(preset)
    }
}

impl ToolsPreset {
    /// Create a new tools preset
    pub fn new(preset: impl Into<String>) -> Self {
        Self {
            type_: "preset".to_string(),
            preset: preset.into(),
        }
    }

    /// Create the default claude_code preset
    pub fn claude_code() -> Self {
        Self::new("claude_code")
    }
}

/// Network configuration for sandbox
#[derive(Debug, Clone, Default, Serialize, Deserialize, TypedBuilder)]
#[builder(doc)]
pub struct SandboxNetworkConfig {
    /// Unix socket paths accessible in sandbox (e.g., SSH agents)
    #[serde(skip_serializing_if = "Option::is_none", rename = "allowUnixSockets")]
    #[builder(default, setter(into, strip_option))]
    pub allow_unix_sockets: Option<Vec<String>>,

    /// Allow all Unix sockets (less secure)
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "allowAllUnixSockets"
    )]
    #[builder(default, setter(strip_option))]
    pub allow_all_unix_sockets: Option<bool>,

    /// Allow binding to localhost ports (macOS only)
    #[serde(skip_serializing_if = "Option::is_none", rename = "allowLocalBinding")]
    #[builder(default, setter(strip_option))]
    pub allow_local_binding: Option<bool>,

    /// HTTP proxy port if bringing your own proxy
    #[serde(skip_serializing_if = "Option::is_none", rename = "httpProxyPort")]
    #[builder(default, setter(strip_option))]
    pub http_proxy_port: Option<u16>,

    /// SOCKS5 proxy port if bringing your own proxy
    #[serde(skip_serializing_if = "Option::is_none", rename = "socksProxyPort")]
    #[builder(default, setter(strip_option))]
    pub socks_proxy_port: Option<u16>,
}

/// Violations to ignore in sandbox
#[derive(Debug, Clone, Default, Serialize, Deserialize, TypedBuilder)]
#[builder(doc)]
pub struct SandboxIgnoreViolations {
    /// File paths for which violations should be ignored
    #[serde(skip_serializing_if = "Option::is_none")]
    #[builder(default, setter(into, strip_option))]
    pub file: Option<Vec<String>>,

    /// Network hosts for which violations should be ignored
    #[serde(skip_serializing_if = "Option::is_none")]
    #[builder(default, setter(into, strip_option))]
    pub network: Option<Vec<String>>,
}

/// Sandbox settings configuration
///
/// Controls how Claude Code sandboxes bash commands for filesystem
/// and network isolation.
///
/// **Important:** Filesystem and network restrictions are configured via permission
/// rules, not via these sandbox settings:
/// - Filesystem read restrictions: Use Read deny rules
/// - Filesystem write restrictions: Use Edit allow/deny rules
/// - Network restrictions: Use WebFetch allow/deny rules
#[derive(Debug, Clone, Default, Serialize, Deserialize, TypedBuilder)]
#[builder(doc)]
pub struct SandboxSettings {
    /// Enable bash sandboxing (macOS/Linux only). Default: False
    #[serde(skip_serializing_if = "Option::is_none")]
    #[builder(default, setter(strip_option))]
    pub enabled: Option<bool>,

    /// Auto-approve bash commands when sandboxed. Default: True
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "autoAllowBashIfSandboxed"
    )]
    #[builder(default, setter(strip_option))]
    pub auto_allow_bash_if_sandboxed: Option<bool>,

    /// Commands that should run outside the sandbox (e.g., ["git", "docker"])
    #[serde(skip_serializing_if = "Option::is_none", rename = "excludedCommands")]
    #[builder(default, setter(into, strip_option))]
    pub excluded_commands: Option<Vec<String>>,

    /// Allow commands to bypass sandbox via dangerouslyDisableSandbox.
    /// When False, all commands must run sandboxed (or be in excludedCommands). Default: True
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "allowUnsandboxedCommands"
    )]
    #[builder(default, setter(strip_option))]
    pub allow_unsandboxed_commands: Option<bool>,

    /// Network configuration for sandbox
    #[serde(skip_serializing_if = "Option::is_none")]
    #[builder(default, setter(strip_option))]
    pub network: Option<SandboxNetworkConfig>,

    /// Violations to ignore
    #[serde(skip_serializing_if = "Option::is_none", rename = "ignoreViolations")]
    #[builder(default, setter(strip_option))]
    pub ignore_violations: Option<SandboxIgnoreViolations>,

    /// Enable weaker sandbox for unprivileged Docker environments
    /// (Linux only). Reduces security. Default: False
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "enableWeakerNestedSandbox"
    )]
    #[builder(default, setter(strip_option))]
    pub enable_weaker_nested_sandbox: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tools_from_str_array() {
        let tools: Tools = ["Write", "Read", "Bash"].into();
        match tools {
            Tools::List(list) => {
                assert_eq!(list, vec!["Write", "Read", "Bash"]);
            }
            _ => panic!("Expected Tools::List"),
        }
    }

    #[test]
    fn test_tools_from_single_str_array() {
        let tools: Tools = ["Write"].into();
        match tools {
            Tools::List(list) => {
                assert_eq!(list, vec!["Write"]);
            }
            _ => panic!("Expected Tools::List"),
        }
    }

    #[test]
    fn test_tools_from_empty_str_array() {
        let empty: [&str; 0] = [];
        let tools: Tools = empty.into();
        match tools {
            Tools::List(list) => {
                assert!(list.is_empty());
            }
            _ => panic!("Expected Tools::List"),
        }
    }

    #[test]
    fn test_tools_from_str_slice() {
        let arr: &[&str] = &["Edit", "Read"];
        let tools: Tools = arr.into();
        match tools {
            Tools::List(list) => {
                assert_eq!(list, vec!["Edit", "Read"]);
            }
            _ => panic!("Expected Tools::List"),
        }
    }

    #[test]
    fn test_tools_from_vec_str() {
        let tools: Tools = vec!["Write", "Read"].into();
        match tools {
            Tools::List(list) => {
                assert_eq!(list, vec!["Write", "Read"]);
            }
            _ => panic!("Expected Tools::List"),
        }
    }

    #[test]
    fn test_tools_from_vec_string() {
        let tools: Tools = vec!["Write".to_string(), "Read".to_string()].into();
        match tools {
            Tools::List(list) => {
                assert_eq!(list, vec!["Write", "Read"]);
            }
            _ => panic!("Expected Tools::List"),
        }
    }

    #[test]
    fn test_tools_from_string_array() {
        let tools: Tools = ["Write".to_string(), "Read".to_string()].into();
        match tools {
            Tools::List(list) => {
                assert_eq!(list, vec!["Write", "Read"]);
            }
            _ => panic!("Expected Tools::List"),
        }
    }

    #[test]
    fn test_tools_in_options_builder() {
        let options = ClaudeAgentOptions::builder()
            .tools(["Write", "Read", "Bash"])
            .build();
        match options.tools {
            Some(Tools::List(list)) => {
                assert_eq!(list, vec!["Write", "Read", "Bash"]);
            }
            _ => panic!("Expected Some(Tools::List)"),
        }
    }

    #[test]
    fn test_tools_in_options_struct() {
        let options = ClaudeAgentOptions {
            tools: Some(["Edit", "Read"].into()),
            ..Default::default()
        };
        match options.tools {
            Some(Tools::List(list)) => {
                assert_eq!(list, vec!["Edit", "Read"]);
            }
            _ => panic!("Expected Some(Tools::List)"),
        }
    }

    #[test]
    fn test_tools_preset() {
        let preset = ToolsPreset::claude_code();
        let tools: Tools = preset.into();
        match tools {
            Tools::Preset(p) => {
                assert_eq!(p.preset, "claude_code");
                assert_eq!(p.type_, "preset");
            }
            _ => panic!("Expected Tools::Preset"),
        }
    }
}
