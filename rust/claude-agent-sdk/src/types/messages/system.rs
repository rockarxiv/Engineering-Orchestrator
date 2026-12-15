//! `system` messages, discriminated by `subtype`.

use serde::{Deserialize, Serialize};

use super::serde_util::{
    is_empty_str, lenient_opt_i64, lenient_opt_u64, lenient_u64, string_enum, string_tagged,
};
use super::{AssistantMessageError, ExtraFields};

string_enum! {
    /// What started a compaction (`compact_metadata.trigger`).
    pub enum CompactTrigger {
        /// `/compact`
        Manual => "manual",
        /// The context filled up
        Auto => "auto",
    }
}

/// A system message (`type: "system"`), by subtype.
///
/// A subtype this crate does not know, or one whose payload does not fit its type, arrives as
/// [`SystemMessage::Other`] with every field intact.
// Variants are kept unboxed so they can be built and matched as plain structs; a message is
// moved a few times on its way to the caller, so the size does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", tag = "subtype", rename_all = "snake_case")]
pub enum SystemMessage {
    /// The session started (`SDKSystemMessage`): session id, model, tools, MCP servers.
    Init(InitSystemMessage),
    /// The conversation was compacted (`SDKCompactBoundaryMessage`).
    CompactBoundary(CompactBoundaryMessage),
    /// An API request failed and will be retried (`SDKAPIRetryMessage`).
    ApiRetry(ApiRetryMessage),
    /// Status changed: compacting, requesting (`SDKStatusMessage`).
    Status(StatusMessage),
    /// A text banner (`SDKInformationalMessage`).
    Informational(InformationalMessage),
    /// Output of a local slash command (`SDKLocalCommandOutputMessage`).
    LocalCommandOutput(LocalCommandOutputMessage),
    /// A hook started (`SDKHookStartedMessage`).
    HookStarted(HookStartedMessage),
    /// A hook's output so far (`SDKHookProgressMessage`).
    HookProgress(HookProgressMessage),
    /// A hook finished (`SDKHookResponseMessage`).
    HookResponse(HookResponseMessage),
    /// A background task started (`SDKTaskStartedMessage`).
    TaskStarted(TaskStartedMessage),
    /// A background task's progress (`SDKTaskProgressMessage`).
    TaskProgress(TaskProgressMessage),
    /// A background task changed (`SDKTaskUpdatedMessage`).
    TaskUpdated(TaskUpdatedMessage),
    /// A background task ended (`SDKTaskNotificationMessage`).
    TaskNotification(TaskNotificationMessage),
    /// The set of live background tasks (`SDKBackgroundTasksChangedMessage`).
    BackgroundTasksChanged(BackgroundTasksChangedMessage),
    /// Estimated thinking tokens (`SDKThinkingTokensMessage`).
    ThinkingTokens(ThinkingTokensMessage),
    /// The session's state changed (`SDKSessionStateChangedMessage`).
    SessionStateChanged(SessionStateChangedMessage),
    /// The worker is shutting down (`SDKWorkerShuttingDownMessage`).
    WorkerShuttingDown(WorkerShuttingDownMessage),
    /// The slash-command list changed (`SDKCommandsChangedMessage`).
    CommandsChanged(CommandsChangedMessage),
    /// A notification for the person (`SDKNotificationMessage`).
    Notification(NotificationMessage),
    /// Files were persisted (`SDKFilesPersistedEvent`).
    FilesPersisted(FilesPersistedMessage),
    /// Memories were recalled into the turn (`SDKMemoryRecallMessage`).
    MemoryRecall(MemoryRecallMessage),
    /// An MCP URL elicitation completed (`SDKElicitationCompleteMessage`).
    ElicitationComplete(ElicitationCompleteMessage),
    /// A tool call was denied (`SDKPermissionDeniedMessage`).
    PermissionDenied(PermissionDeniedMessage),
    /// A transcript mirror failed (`SDKMirrorErrorMessage`).
    MirrorError(MirrorErrorMessage),
    /// The model refused and another model took over (`SDKModelRefusalFallbackMessage`).
    ModelRefusalFallback(ModelRefusalFallbackMessage),
    /// The model refused with no fallback (`SDKModelRefusalNoFallbackMessage`).
    ModelRefusalNoFallback(ModelRefusalNoFallbackMessage),
    /// Plugin installation progress (`SDKPluginInstallMessage`).
    PluginInstall(PluginInstallMessage),
    /// Progress of a long control request (`SDKControlRequestProgressMessage`).
    ControlRequestProgress(ControlRequestProgressMessage),
    /// Session writes were lost to a full disk (`SDKSessionWritesLostMessage`).
    SessionWritesLost(SessionWritesLostMessage),
    /// A subtype this crate does not model, or one whose payload did not fit its type.
    #[serde(untagged)]
    Other(GenericSystemMessage),
}

string_tagged!(SystemMessage, "subtype", |value| {
    GenericSystemMessage::from_object(value).map(SystemMessage::Other)
});

macro_rules! each_system {
    ($self:expr, $m:ident => $e:expr) => {
        match $self {
            SystemMessage::Init($m) => $e,
            SystemMessage::CompactBoundary($m) => $e,
            SystemMessage::ApiRetry($m) => $e,
            SystemMessage::Status($m) => $e,
            SystemMessage::Informational($m) => $e,
            SystemMessage::LocalCommandOutput($m) => $e,
            SystemMessage::HookStarted($m) => $e,
            SystemMessage::HookProgress($m) => $e,
            SystemMessage::HookResponse($m) => $e,
            SystemMessage::TaskStarted($m) => $e,
            SystemMessage::TaskProgress($m) => $e,
            SystemMessage::TaskUpdated($m) => $e,
            SystemMessage::TaskNotification($m) => $e,
            SystemMessage::BackgroundTasksChanged($m) => $e,
            SystemMessage::ThinkingTokens($m) => $e,
            SystemMessage::SessionStateChanged($m) => $e,
            SystemMessage::WorkerShuttingDown($m) => $e,
            SystemMessage::CommandsChanged($m) => $e,
            SystemMessage::Notification($m) => $e,
            SystemMessage::FilesPersisted($m) => $e,
            SystemMessage::MemoryRecall($m) => $e,
            SystemMessage::ElicitationComplete($m) => $e,
            SystemMessage::PermissionDenied($m) => $e,
            SystemMessage::MirrorError($m) => $e,
            SystemMessage::ModelRefusalFallback($m) => $e,
            SystemMessage::ModelRefusalNoFallback($m) => $e,
            SystemMessage::PluginInstall($m) => $e,
            SystemMessage::ControlRequestProgress($m) => $e,
            SystemMessage::SessionWritesLost($m) => $e,
            SystemMessage::Other($m) => $e,
        }
    };
}

impl SystemMessage {
    /// The message's `subtype` as the CLI spells it.
    pub fn subtype(&self) -> &str {
        match self {
            SystemMessage::Init(_) => "init",
            SystemMessage::CompactBoundary(_) => "compact_boundary",
            SystemMessage::ApiRetry(_) => "api_retry",
            SystemMessage::Status(_) => "status",
            SystemMessage::Informational(_) => "informational",
            SystemMessage::LocalCommandOutput(_) => "local_command_output",
            SystemMessage::HookStarted(_) => "hook_started",
            SystemMessage::HookProgress(_) => "hook_progress",
            SystemMessage::HookResponse(_) => "hook_response",
            SystemMessage::TaskStarted(_) => "task_started",
            SystemMessage::TaskProgress(_) => "task_progress",
            SystemMessage::TaskUpdated(_) => "task_updated",
            SystemMessage::TaskNotification(_) => "task_notification",
            SystemMessage::BackgroundTasksChanged(_) => "background_tasks_changed",
            SystemMessage::ThinkingTokens(_) => "thinking_tokens",
            SystemMessage::SessionStateChanged(_) => "session_state_changed",
            SystemMessage::WorkerShuttingDown(_) => "worker_shutting_down",
            SystemMessage::CommandsChanged(_) => "commands_changed",
            SystemMessage::Notification(_) => "notification",
            SystemMessage::FilesPersisted(_) => "files_persisted",
            SystemMessage::MemoryRecall(_) => "memory_recall",
            SystemMessage::ElicitationComplete(_) => "elicitation_complete",
            SystemMessage::PermissionDenied(_) => "permission_denied",
            SystemMessage::MirrorError(_) => "mirror_error",
            SystemMessage::ModelRefusalFallback(_) => "model_refusal_fallback",
            SystemMessage::ModelRefusalNoFallback(_) => "model_refusal_no_fallback",
            SystemMessage::PluginInstall(_) => "plugin_install",
            SystemMessage::ControlRequestProgress(_) => "control_request_progress",
            SystemMessage::SessionWritesLost(_) => "session_writes_lost",
            SystemMessage::Other(m) => &m.subtype,
        }
    }

    /// The session the message belongs to, when it names one.
    pub fn session_id(&self) -> Option<&str> {
        Some(each_system!(self, m => m.session_id.as_str())).filter(|s| !s.is_empty())
    }

    /// The message's UUID, when it has one.
    pub fn uuid(&self) -> Option<&str> {
        Some(each_system!(self, m => m.uuid.as_str())).filter(|s| !s.is_empty())
    }

    /// Fields this crate does not model.
    pub fn extra(&self) -> &ExtraFields {
        each_system!(self, m => &m.extra)
    }

    /// Whether the subtype fell back to [`SystemMessage::Other`].
    pub fn is_other(&self) -> bool {
        matches!(self, SystemMessage::Other(_))
    }
}

impl Default for SystemMessage {
    fn default() -> Self {
        SystemMessage::Other(GenericSystemMessage::default())
    }
}

impl GenericSystemMessage {
    /// Build from a JSON object without failing: `subtype`, `uuid` and `session_id` are taken
    /// when they are strings, and every other field (or a non-string one of those) is kept in
    /// `extra`.
    fn from_object(value: serde_json::Value) -> Result<Self, String> {
        let serde_json::Value::Object(mut extra) = value else {
            return Err(format!("expected a system message object, got {value}"));
        };
        let mut take = |key: &str| match extra.remove(key) {
            Some(serde_json::Value::String(s)) => s,
            Some(other) => {
                extra.insert(key.to_string(), other);
                String::new()
            }
            None => String::new(),
        };
        let subtype = take("subtype");
        let uuid = take("uuid");
        let session_id = take("session_id");
        Ok(Self {
            subtype,
            uuid,
            session_id,
            extra,
        })
    }
}

/// A system message whose subtype this crate does not model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GenericSystemMessage {
    /// The subtype; empty when the message had none (or a non-string one, kept in `extra`)
    #[serde(skip_serializing_if = "is_empty_str")]
    pub subtype: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Every other field, as it arrived.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `init`: the session started (`SDKSystemMessage`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InitSystemMessage {
    /// Working directory
    pub cwd: String,
    /// Session ID, which is what a later turn resumes from
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// The tools available
    pub tools: Vec<String>,
    /// The MCP servers and their status. `None` from a CLI that does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_servers: Option<Vec<InitMcpServer>>,
    /// The model the CLI is running
    pub model: String,
    /// Permission mode
    #[serde(rename = "permissionMode", skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// Slash commands available
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slash_commands: Option<Vec<String>>,
    /// Slash commands that end the session
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_slash_commands: Option<Vec<String>>,
    /// Where the API key came from (`ApiKeySource`)
    #[serde(rename = "apiKeySource", skip_serializing_if = "Option::is_none")]
    pub api_key_source: Option<String>,
    /// API betas in use
    #[serde(skip_serializing_if = "Option::is_none")]
    pub betas: Option<Vec<String>>,
    /// The CLI's version
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_code_version: Option<String>,
    /// Output style
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_style: Option<String>,
    /// Agents available
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agents: Option<Vec<String>>,
    /// Skills available
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<Vec<String>>,
    /// Plugins loaded
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugins: Option<Vec<InitPlugin>>,
    /// Plugins that failed to load
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_errors: Option<Vec<InitPluginError>>,
    /// Fast mode state (`off`, `cooldown`, `on`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast_mode_state: Option<String>,
    /// Why fast mode is disabled
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast_mode_disabled_reason: Option<String>,
    /// Effort level (`low`, `medium`, `high`, `xhigh`, `max`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// View mode (`focus`, `default`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_mode: Option<String>,
    /// Capabilities the CLI advertises
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// An MCP server named on `init`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InitMcpServer {
    /// The name it is registered under
    pub name: String,
    /// Its status (`connected`, `failed`, `pending`, `needs-auth`, ...)
    pub status: String,
    /// Where it was configured
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A plugin named on `init`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InitPlugin {
    /// Plugin name
    pub name: String,
    /// Plugin path
    pub path: String,
    /// Plugin version
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A plugin that failed to load, on `init`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InitPluginError {
    /// The plugin
    pub plugin: String,
    /// Error type
    #[serde(rename = "type")]
    pub error_type: String,
    /// Error message
    pub message: String,
    /// The plugin's path
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// A managed-settings lock on the plugin
    #[serde(skip_serializing_if = "Option::is_none")]
    pub managed_lock: Option<serde_json::Value>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `compact_boundary`: the conversation was compacted.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompactBoundaryMessage {
    /// What was compacted
    pub compact_metadata: CompactMetadata,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// What a compaction did.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompactMetadata {
    /// What started it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<CompactTrigger>,
    /// Tokens before
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub pre_tokens: Option<u64>,
    /// Tokens after
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub post_tokens: Option<u64>,
    /// How long it took, ms
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub duration_ms: Option<u64>,
    /// Relink info for the preserved segment
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preserved_segment: Option<PreservedSegment>,
    /// The preserved messages, in order
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preserved_messages: Option<PreservedMessages>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Relink info for a compaction's preserved segment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreservedSegment {
    /// First preserved message
    pub head_uuid: String,
    /// Where the segment is spliced
    pub anchor_uuid: String,
    /// Last preserved message
    pub tail_uuid: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A compaction's preserved messages.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreservedMessages {
    /// Where the messages are spliced
    pub anchor_uuid: String,
    /// The messages, in order
    pub uuids: Vec<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `api_retry`: an API request failed with a retryable error and will be retried.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiRetryMessage {
    /// Attempt number
    #[serde(deserialize_with = "lenient_u64")]
    pub attempt: u64,
    /// Retry budget
    #[serde(deserialize_with = "lenient_u64")]
    pub max_retries: u64,
    /// Delay before the retry, ms
    #[serde(deserialize_with = "lenient_u64")]
    pub retry_delay_ms: u64,
    /// HTTP status; `None` for a connection error with no response
    #[serde(deserialize_with = "lenient_opt_i64")]
    pub error_status: Option<i64>,
    /// The error
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<AssistantMessageError>,
    /// Set when the API sent no response headers in time
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_response: Option<ApiRetryNoResponse>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// The first-byte timeout behind an `api_retry`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiRetryNoResponse {
    /// How long the failed attempt waited, ms
    #[serde(deserialize_with = "lenient_u64")]
    pub waited_ms: u64,
    /// How long the retry will wait, ms
    #[serde(deserialize_with = "lenient_u64")]
    pub retry_wait_ms: u64,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `status`: compacting, requesting, or neither.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusMessage {
    /// `compacting`, `requesting`, or `None`
    pub status: Option<String>,
    /// Permission mode
    #[serde(rename = "permissionMode", skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// Result of a compaction (`success`, `failed`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compact_result: Option<String>,
    /// Why a compaction failed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compact_error: Option<String>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `informational`: a text banner.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InformationalMessage {
    /// The text
    pub content: String,
    /// Render level (`info`, `notice`, `suggestion`, `warning`)
    pub level: String,
    /// Dedupes progress messages for one tool use
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    /// Execution stops after this message
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prevent_continuation: Option<bool>,
    /// Opaque feature tag
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `local_command_output`: output of a local slash command.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalCommandOutputMessage {
    /// The output
    pub content: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `hook_started`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HookStartedMessage {
    /// Hook run id
    pub hook_id: String,
    /// Hook name
    pub hook_name: String,
    /// Hook event (`PreToolUse`, ...)
    pub hook_event: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `hook_progress`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HookProgressMessage {
    /// Hook run id
    pub hook_id: String,
    /// Hook name
    pub hook_name: String,
    /// Hook event
    pub hook_event: String,
    /// Standard output so far
    pub stdout: String,
    /// Standard error so far
    pub stderr: String,
    /// Combined output so far
    pub output: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `hook_response`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HookResponseMessage {
    /// Hook run id
    pub hook_id: String,
    /// Hook name
    pub hook_name: String,
    /// Hook event
    pub hook_event: String,
    /// Combined output
    pub output: String,
    /// Standard output
    pub stdout: String,
    /// Standard error
    pub stderr: String,
    /// Exit code
    #[serde(
        deserialize_with = "lenient_opt_i64",
        skip_serializing_if = "Option::is_none"
    )]
    pub exit_code: Option<i64>,
    /// `success`, `error` or `cancelled`
    pub outcome: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A background task's usage so far.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskUsage {
    /// Tokens used
    #[serde(deserialize_with = "lenient_u64")]
    pub total_tokens: u64,
    /// Tool calls made
    #[serde(deserialize_with = "lenient_u64")]
    pub tool_uses: u64,
    /// Time taken, ms
    #[serde(deserialize_with = "lenient_u64")]
    pub duration_ms: u64,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `task_started`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskStartedMessage {
    /// Task id
    pub task_id: String,
    /// Id of this run of the task
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// The `tool_use` that started it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    /// Description
    pub description: String,
    /// Subagent type
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_type: Option<String>,
    /// Whether it runs in the background
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_backgrounded: Option<bool>,
    /// Nesting depth
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub spawn_depth: Option<u64>,
    /// The task that launched it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_task_id: Option<String>,
    /// Task type (`local_agent`, `local_bash`, ...)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_type: Option<String>,
    /// Workflow name
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_name: Option<String>,
    /// The prompt it was given
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Kept out of the transcript
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_transcript: Option<bool>,
    /// Not activity, for indicators
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ambient: Option<bool>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `task_progress`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskProgressMessage {
    /// Task id
    pub task_id: String,
    /// Id of this run of the task
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// The `tool_use` that started it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    /// Description
    pub description: String,
    /// Subagent type
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_type: Option<String>,
    /// Usage so far
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<TaskUsage>,
    /// The last tool it called
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_tool_name: Option<String>,
    /// Progress summary
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `task_updated`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskUpdatedMessage {
    /// Task id
    pub task_id: String,
    /// Id of this run of the task
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// What changed
    pub patch: TaskPatch,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// What a `task_updated` changed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskPatch {
    /// `pending`, `running`, `completed`, `failed`, `killed`, `paused`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Description
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// End time, ms since the epoch
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_time: Option<f64>,
    /// Time spent paused, ms
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub total_paused_ms: Option<u64>,
    /// Error
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Whether it runs in the background
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_backgrounded: Option<bool>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `task_notification`: a background task ended.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskNotificationMessage {
    /// Task id
    pub task_id: String,
    /// Id of this run of the task
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// The `tool_use` that started it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    /// `completed`, `failed` or `stopped`
    pub status: String,
    /// Why it ended (`worker_restart`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Where its output is
    pub output_file: String,
    /// Summary
    pub summary: String,
    /// Usage
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<TaskUsage>,
    /// MCP resource links it produced
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_links: Option<Vec<serde_json::Value>>,
    /// Kept out of the transcript
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_transcript: Option<bool>,
    /// Not activity, for indicators
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ambient: Option<bool>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `background_tasks_changed`: the full set of live background tasks (replace, don't merge).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundTasksChangedMessage {
    /// Every live background task
    pub tasks: Vec<BackgroundTask>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A live background task.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundTask {
    /// Task id
    pub task_id: String,
    /// Id of this run of the task
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// Task type
    pub task_type: String,
    /// Subagent type
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_type: Option<String>,
    /// Description
    pub description: String,
    /// The task that launched it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_task_id: Option<String>,
    /// Not activity, for indicators
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ambient: Option<bool>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `thinking_tokens`: estimated thinking tokens while thinking text is omitted.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThinkingTokensMessage {
    /// Estimated tokens so far
    #[serde(deserialize_with = "lenient_u64")]
    pub estimated_tokens: u64,
    /// Change since the last message
    pub estimated_tokens_delta: i64,
    /// Client uuid of the user message the turn answers
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_message_uuid: Option<String>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `session_state_changed`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionStateChangedMessage {
    /// `idle`, `running` or `requires_action`
    pub state: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `worker_shutting_down`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerShuttingDownMessage {
    /// Why
    pub reason: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `commands_changed`: the full slash-command list (replace, don't merge).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandsChangedMessage {
    /// The commands (`SlashCommand` objects)
    pub commands: Vec<serde_json::Value>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `notification`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationMessage {
    /// Dedupe key
    pub key: String,
    /// Text
    pub text: String,
    /// `low`, `medium`, `high` or `immediate`
    pub priority: String,
    /// Colour
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// How long to show it, ms
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub timeout_ms: Option<u64>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `files_persisted`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilesPersistedMessage {
    /// Files persisted
    pub files: Vec<PersistedFile>,
    /// Files that failed
    pub failed: Vec<FailedFile>,
    /// When, ISO timestamp
    pub processed_at: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A persisted file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedFile {
    /// File name
    pub filename: String,
    /// File id
    pub file_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A file that failed to persist.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FailedFile {
    /// File name
    pub filename: String,
    /// Error
    pub error: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `memory_recall`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryRecallMessage {
    /// `select` or `synthesize`
    pub mode: String,
    /// The memories
    pub memories: Vec<RecalledMemory>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A recalled memory.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecalledMemory {
    /// Path, synthesis sentinel or URL
    pub path: String,
    /// `personal`, `team` or `organization`
    pub scope: String,
    /// The memory's body, where it has no file to load from
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `elicitation_complete`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ElicitationCompleteMessage {
    /// MCP server
    pub mcp_server_name: String,
    /// Elicitation id
    pub elicitation_id: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `permission_denied`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionDeniedMessage {
    /// Tool name
    pub tool_name: String,
    /// Tool use ID
    pub tool_use_id: String,
    /// The subagent that called it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// The kind of reason
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision_reason_type: Option<String>,
    /// The reason
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision_reason: Option<String>,
    /// Message
    pub message: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `mirror_error`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MirrorErrorMessage {
    /// Error
    pub error: String,
    /// What failed to mirror
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<MirrorErrorKey>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// What a `mirror_error` failed to mirror.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MirrorErrorKey {
    /// Project key
    #[serde(rename = "projectKey")]
    pub project_key: String,
    /// Session id
    #[serde(rename = "sessionId")]
    pub session_id: String,
    /// Sub-path
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `model_refusal_fallback`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelRefusalFallbackMessage {
    /// `refusal`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    /// `retry`, `revert` or `sticky`
    pub direction: String,
    /// `session` or `local`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// The model that refused
    pub original_model: String,
    /// The model that took over
    pub fallback_model: String,
    /// API request id
    pub request_id: Option<String>,
    /// Refusal category
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_refusal_category: Option<String>,
    /// Refusal explanation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_refusal_explanation: Option<String>,
    /// Messages to remove
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retracted_message_uuids: Option<Vec<String>>,
    /// The user message refused
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused_user_message_uuid: Option<String>,
    /// Text
    pub content: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `model_refusal_no_fallback`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelRefusalNoFallbackMessage {
    /// The model that refused
    pub original_model: String,
    /// API request id
    pub request_id: Option<String>,
    /// Refusal category
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_refusal_category: Option<String>,
    /// Refusal explanation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_refusal_explanation: Option<String>,
    /// The user message refused
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused_user_message_uuid: Option<String>,
    /// Text
    pub content: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `plugin_install`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginInstallMessage {
    /// `started`, `installed`, `failed` or `completed`
    pub status: String,
    /// Plugin name
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Error
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `control_request_progress`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlRequestProgressMessage {
    /// The control request this belongs to
    pub request_id: String,
    /// `started` or `api_retry`
    pub status: String,
    /// Attempt number (`api_retry`)
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub attempt: Option<u64>,
    /// Retry budget (`api_retry`)
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_retries: Option<u64>,
    /// Delay before the retry, ms (`api_retry`)
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub retry_delay_ms: Option<u64>,
    /// HTTP status (`api_retry`)
    #[serde(
        deserialize_with = "lenient_opt_i64",
        skip_serializing_if = "Option::is_none"
    )]
    pub error_status: Option<i64>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `session_writes_lost`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionWritesLostMessage {
    /// `ENOSPC` or `EDQUOT`
    pub error_code: String,
    /// What was lost (`transcript`, `global_config`)
    pub lost: Vec<String>,
    /// Sessions whose transcripts were lost
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcript_session_ids: Option<Vec<String>>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}
