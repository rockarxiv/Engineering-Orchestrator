//! Message types for Claude Agent SDK
//!
//! Every line the Claude Code CLI writes to its stream-json output is parsed into a
//! [`Message`]. The kinds and their fields follow the CLI's protocol as the TypeScript Agent
//! SDK declares it (`SDKMessage` and the types it names), which is the specification EO works
//! to; Anthropic's Python Agent SDK (MIT) was the second reference.
//!
//! # Forward compatibility
//!
//! The CLI adds message kinds, subtypes and fields faster than any SDK does, so nothing here
//! fails on something it does not know:
//!
//! * a line whose `type` this crate does not know arrives as [`Message::Unknown`] with the
//!   whole JSON object, as does a known kind whose payload does not fit its type;
//! * a `system` line whose `subtype` this crate does not know arrives as
//!   [`SystemMessage::Other`];
//! * a content block, stream event or delta this crate does not know arrives as the `Other`
//!   variant of its enum, with its JSON intact;
//! * every struct keeps the fields it does not model in an `extra` map, which is written back
//!   out when the message is serialized;
//! * every enum over the CLI's string values has an `Other(String)` variant.
//!
//! A message serialized back to JSON is the message that was read, up to `null` versus an
//! absent field and the spelling of numbers.

use serde::{Deserialize, Serialize};

mod events;
mod result;
mod serde_util;
mod stream;
mod system;

pub use events::*;
pub use result::*;
pub use stream::*;
pub use system::*;

use serde_util::{string_enum, string_tagged};

/// Supported image MIME types for Claude API
const SUPPORTED_IMAGE_MIME_TYPES: &[&str] = &["image/jpeg", "image/png", "image/gif", "image/webp"];

/// Maximum base64 data size (15MB results in ~20MB decoded, within Claude's limits)
const MAX_BASE64_SIZE: usize = 15_728_640;

/// Fields of a message or block that this crate does not model, kept as they arrived.
pub type ExtraFields = serde_json::Map<String, serde_json::Value>;

string_enum! {
    /// Why the API refused or failed an assistant turn (`SDKAssistantMessageError`).
    ///
    /// Carried on [`AssistantMessage::error`] and [`ApiRetryMessage::error`].
    pub enum AssistantMessageError {
        /// Authentication failed
        AuthenticationFailed => "authentication_failed",
        /// The OAuth organisation is not allowed
        OauthOrgNotAllowed => "oauth_org_not_allowed",
        /// The account is on hold
        AccountOnHold => "account_on_hold",
        /// The account needs verifying
        VerificationRequired => "verification_required",
        /// Billing error
        BillingError => "billing_error",
        /// Rate limit exceeded
        RateLimit => "rate_limit",
        /// The API is overloaded
        Overloaded => "overloaded",
        /// Invalid request
        InvalidRequest => "invalid_request",
        /// The model was not found
        ModelNotFound => "model_not_found",
        /// Server error
        ServerError => "server_error",
        /// Unknown error
        Unknown => "unknown",
        /// The response hit the output-token limit
        MaxOutputTokens => "max_output_tokens",
        /// A cloud provider credential failed
        CloudCredentialError => "cloud_credential_error",
    }
}

string_enum! {
    /// When a queued user message is delivered (`priority` on `SDKUserMessage`).
    pub enum MessagePriority {
        /// Interrupt the running turn
        Now => "now",
        /// Fold into the running turn at its next step
        Next => "next",
        /// After the running turn ends
        Later => "later",
    }
}

/// Every message the CLI writes to its output stream (`SDKMessage`).
///
/// Discriminated by `type`; `system` messages are further discriminated by `subtype` in
/// [`SystemMessage`]. Kinds this crate does not know arrive as [`Message::Unknown`].
// Variants are kept unboxed so they can be built and matched as plain structs; a message is
// moved a few times on its way to the caller, so the size does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", tag = "type")]
pub enum Message {
    /// An assistant message (`SDKAssistantMessage`).
    #[serde(rename = "assistant")]
    Assistant(AssistantMessage),
    /// A system message, by subtype (`SDKSystemMessage` and its siblings).
    #[serde(rename = "system")]
    System(SystemMessage),
    /// The end of a turn (`SDKResultMessage`).
    #[serde(rename = "result")]
    Result(ResultMessage),
    /// A raw API stream event, with `includePartialMessages` (`SDKPartialAssistantMessage`).
    #[serde(rename = "stream_event")]
    StreamEvent(StreamEvent),
    /// A user message: tool results, replays, synthetic prompts (`SDKUserMessage`).
    #[serde(rename = "user")]
    User(UserMessage),
    /// A change in plan rate-limit status (`SDKRateLimitEvent`).
    #[serde(rename = "rate_limit_event")]
    RateLimitEvent(RateLimitEvent),
    /// A tool still running (`SDKToolProgressMessage`).
    #[serde(rename = "tool_progress")]
    ToolProgress(ToolProgressMessage),
    /// A summary of a run of tool calls (`SDKToolUseSummaryMessage`).
    #[serde(rename = "tool_use_summary")]
    ToolUseSummary(ToolUseSummaryMessage),
    /// The predicted next prompt, with `promptSuggestions` (`SDKPromptSuggestionMessage`).
    #[serde(rename = "prompt_suggestion")]
    PromptSuggestion(PromptSuggestionMessage),
    /// Sign-in progress (`SDKAuthStatusMessage`).
    #[serde(rename = "auth_status")]
    AuthStatus(AuthStatusMessage),
    /// The conversation was discarded, e.g. by `/clear` (`SDKConversationResetMessage`).
    #[serde(rename = "conversation_reset")]
    ConversationReset(ConversationResetMessage),
    /// A liveness heartbeat, which receivers ignore.
    #[serde(rename = "keep_alive")]
    KeepAlive(KeepAliveMessage),
    /// Control cancel request (ignore this - it's internal control protocol)
    #[serde(rename = "control_cancel_request")]
    ControlCancelRequest(serde_json::Value),
    /// A message whose `type` this crate does not know, or whose payload does not fit the type
    /// this crate has for it: the whole JSON object, `type` included, as it arrived.
    #[serde(untagged)]
    Unknown(serde_json::Value),
}

string_tagged!(Message, "type", |value| Ok(Message::Unknown(value)));

impl Message {
    /// The `type` values this crate parses into a typed variant.
    pub const KNOWN_TYPES: &'static [&'static str] = &[
        "assistant",
        "system",
        "result",
        "stream_event",
        "user",
        "rate_limit_event",
        "tool_progress",
        "tool_use_summary",
        "prompt_suggestion",
        "auth_status",
        "conversation_reset",
        "keep_alive",
        "control_cancel_request",
    ];

    /// Parse a JSON value into a message. Never fails: anything that does not fit a typed
    /// variant becomes [`Message::Unknown`].
    pub fn from_value(value: serde_json::Value) -> Self {
        if !value.get("type").is_some_and(serde_json::Value::is_string) {
            return Message::Unknown(value);
        }
        // The derived impl (`remote = "Self"`); `Unknown` takes whatever fits no typed variant.
        match Message::deserialize(&value) {
            Ok(message) => message,
            Err(_) => Message::Unknown(value),
        }
    }

    /// The message's `type` as the CLI spells it.
    pub fn message_type(&self) -> &str {
        match self {
            Message::Assistant(_) => "assistant",
            Message::System(_) => "system",
            Message::Result(_) => "result",
            Message::StreamEvent(_) => "stream_event",
            Message::User(_) => "user",
            Message::RateLimitEvent(_) => "rate_limit_event",
            Message::ToolProgress(_) => "tool_progress",
            Message::ToolUseSummary(_) => "tool_use_summary",
            Message::PromptSuggestion(_) => "prompt_suggestion",
            Message::AuthStatus(_) => "auth_status",
            Message::ConversationReset(_) => "conversation_reset",
            Message::KeepAlive(_) => "keep_alive",
            Message::ControlCancelRequest(_) => "control_cancel_request",
            Message::Unknown(value) => value.get("type").and_then(|t| t.as_str()).unwrap_or(""),
        }
    }

    /// Whether this message fell back to [`Message::Unknown`].
    pub fn is_unknown(&self) -> bool {
        matches!(self, Message::Unknown(_))
    }

    /// The session the message belongs to, where it names one.
    pub fn session_id(&self) -> Option<&str> {
        let id = match self {
            Message::Assistant(m) => m.session_id.as_deref(),
            Message::System(m) => m.session_id(),
            Message::Result(m) => Some(m.session_id.as_str()),
            Message::StreamEvent(m) => Some(m.session_id.as_str()),
            Message::User(m) => m.session_id.as_deref(),
            Message::RateLimitEvent(m) => Some(m.session_id.as_str()),
            Message::ToolProgress(m) => Some(m.session_id.as_str()),
            Message::ToolUseSummary(m) => Some(m.session_id.as_str()),
            Message::PromptSuggestion(m) => Some(m.session_id.as_str()),
            Message::AuthStatus(m) => Some(m.session_id.as_str()),
            Message::ConversationReset(m) => Some(m.session_id.as_str()),
            Message::KeepAlive(_) => None,
            Message::ControlCancelRequest(v) | Message::Unknown(v) => {
                v.get("session_id").and_then(|s| s.as_str())
            }
        };
        id.filter(|s| !s.is_empty())
    }
}

/// An assistant message (`SDKAssistantMessage`).
///
/// While a response streams the CLI emits one assistant message per completed content block,
/// so several may share `message.id`; the turn's stop reason and total usage arrive on the
/// [`ResultMessage`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AssistantMessage {
    /// The API message: content blocks, model, id, stop reason, usage.
    pub message: AssistantMessageInner,
    /// The `tool_use` that started the subagent this came from; `None` on the main thread.
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    /// Why the API refused or failed the turn, on the CLI's synthetic error message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<AssistantMessageError>,
    /// Session ID
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// UUID
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    /// The API request id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Client uuid of the user message this turn answers, on the first frame that answers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_message_uuid: Option<String>,
    /// Client uuids of every user message the turn has consumed so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_message_uuids: Option<Vec<String>>,
    /// Why this turn continues one a worker restart interrupted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_reason: Option<String>,
    /// The turn continued a truncated thinking block (max-output-tokens recovery).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_from_incomplete_thinking: Option<bool>,
    /// Uuids of earlier messages this one replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<Vec<String>>,
    /// The message was cut short by an interrupt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aborted: Option<bool>,
    /// The subagent that produced this message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// The subagent's type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_type: Option<String>,
    /// The subagent task's description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_description: Option<String>,
    /// ISO timestamp of when the block finished, for display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    /// Structured `/context` report (`SDKContextUsage`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<serde_json::Value>,
    /// Structured `/usage` report (`SDKUsageReport`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_report: Option<serde_json::Value>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// The API message inside an [`AssistantMessage`] (the Messages API `Message` object).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantMessageInner {
    /// Message content blocks
    pub content: Vec<ContentBlock>,
    /// Model used
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Message ID
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Always `assistant`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Stop reason (`end_turn`, `tool_use`, `max_tokens`, ...); `None` mid-stream.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
    /// The stop sequence that ended the response.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_sequence: Option<String>,
    /// Details of a refusal stop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_details: Option<serde_json::Value>,
    /// Usage statistics; not final on streamed messages.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// Code-execution container.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<serde_json::Value>,
    /// Context-management edits applied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_management: Option<serde_json::Value>,
    /// API diagnostics.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<serde_json::Value>,
    /// Fields this crate does not model (`type: "message"` among them).
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A user message on the output stream (`SDKUserMessage` / `SDKUserMessageReplay`).
///
/// Carries tool results back to the model, replayed prompts (`--replay-user-messages`) and the
/// CLI's synthetic notices. The same shape is what a prompt stream sends.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UserMessage {
    /// The API message param: role and content.
    pub message: UserMessageParam,
    /// The `tool_use` that started the subagent this came from; `None` on the main thread.
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    /// UUID for file checkpointing (used with enable_file_checkpointing and rewind_files)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    /// Session ID
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The CLI made this message, not a person.
    #[serde(
        default,
        rename = "isSynthetic",
        skip_serializing_if = "Option::is_none"
    )]
    pub is_synthetic: Option<bool>,
    /// The structured result of the tool whose `tool_result` this carries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_use_result: Option<serde_json::Value>,
    /// When a queued message is delivered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<MessagePriority>,
    /// Provenance (`SDKMessageOrigin`), passed through as it arrived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<serde_json::Value>,
    /// Whether the message starts a model request (`false` folds it in without one).
    #[serde(
        default,
        rename = "shouldQuery",
        skip_serializing_if = "Option::is_none"
    )]
    pub should_query: Option<bool>,
    /// ISO timestamp, for display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    /// The client composed this message itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_composed: Option<bool>,
    /// A replay of a message the client sent (`SDKUserMessageReplay`).
    #[serde(default, rename = "isReplay", skip_serializing_if = "Option::is_none")]
    pub is_replay: Option<bool>,
    /// Attachments on a replayed message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_attachments: Option<Vec<serde_json::Value>>,
    /// Pasted content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pasted_content: Option<Vec<serde_json::Value>>,
    /// Inline pastes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_pastes: Option<Vec<String>>,
    /// The subagent this message belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// The subagent's type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_type: Option<String>,
    /// The subagent task's description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_description: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

impl UserMessage {
    /// The content blocks, when the content is a list of blocks.
    pub fn content_blocks(&self) -> Option<&[ContentBlock]> {
        match &self.message.content {
            UserContent::Blocks(blocks) => Some(blocks),
            UserContent::Text(_) => None,
        }
    }

    /// The content, when it is a plain string.
    pub fn text(&self) -> Option<&str> {
        match &self.message.content {
            UserContent::Text(text) => Some(text),
            UserContent::Blocks(_) => None,
        }
    }
}

/// The API message param inside a [`UserMessage`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserMessageParam {
    /// Always `user`.
    pub role: String,
    /// A string or a list of content blocks.
    pub content: UserContent,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

impl Default for UserMessageParam {
    fn default() -> Self {
        Self {
            role: "user".to_string(),
            content: UserContent::default(),
            extra: ExtraFields::new(),
        }
    }
}

/// The content of a user message: a plain string, or content blocks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UserContent {
    /// Plain text.
    Text(String),
    /// Content blocks (`tool_result`, `text`, `image`, ...).
    Blocks(Vec<ContentBlock>),
}

impl Default for UserContent {
    fn default() -> Self {
        UserContent::Blocks(Vec::new())
    }
}

/// Content block types
///
/// Blocks this crate does not model (server-tool results, documents, ...) arrive as
/// [`ContentBlock::Other`] with their JSON intact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    /// Text block
    Text(TextBlock),
    /// Thinking block (extended thinking)
    Thinking(ThinkingBlock),
    /// Redacted thinking block
    RedactedThinking(RedactedThinkingBlock),
    /// Tool use block
    ToolUse(ToolUseBlock),
    /// Server-side tool use block (web search, advisor, code execution, ...)
    ServerToolUse(ServerToolUseBlock),
    /// Tool result block
    ToolResult(ToolResultBlock),
    /// Image block
    Image(ImageBlock),
    /// A block this crate does not model, `type` included, as it arrived.
    #[serde(untagged)]
    Other(serde_json::Value),
}

string_tagged!(ContentBlock, "type", |value| Ok(ContentBlock::Other(value)));

impl ContentBlock {
    /// The block's `type` as the API spells it.
    pub fn block_type(&self) -> &str {
        match self {
            ContentBlock::Text(_) => "text",
            ContentBlock::Thinking(_) => "thinking",
            ContentBlock::RedactedThinking(_) => "redacted_thinking",
            ContentBlock::ToolUse(_) => "tool_use",
            ContentBlock::ServerToolUse(_) => "server_tool_use",
            ContentBlock::ToolResult(_) => "tool_result",
            ContentBlock::Image(_) => "image",
            ContentBlock::Other(value) => value.get("type").and_then(|t| t.as_str()).unwrap_or(""),
        }
    }
}

/// Text content block
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextBlock {
    /// Text content
    pub text: String,
    /// Citations supporting the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub citations: Option<Vec<serde_json::Value>>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Thinking block (extended thinking)
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThinkingBlock {
    /// Thinking content; empty unless the turn asked for summarized thinking.
    pub thinking: String,
    /// Signature
    pub signature: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Redacted thinking block
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RedactedThinkingBlock {
    /// Encrypted thinking.
    pub data: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Tool use block
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolUseBlock {
    /// Tool use ID
    pub id: String,
    /// Tool name
    pub name: String,
    /// Tool input parameters
    pub input: serde_json::Value,
    /// Fields this crate does not model (`caller`, ...).
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Server-side tool use block
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerToolUseBlock {
    /// Tool use ID
    pub id: String,
    /// Server tool name (`web_search`, `advisor`, ...)
    pub name: String,
    /// Tool input parameters
    pub input: serde_json::Value,
    /// Fields this crate does not model (`caller`, ...).
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Tool result block
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolResultBlock {
    /// Tool use ID this result corresponds to
    pub tool_use_id: String,
    /// Result content
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<ToolResultContent>,
    /// Whether this is an error
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Tool result content
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ToolResultContent {
    /// Text result
    Text(String),
    /// Structured blocks
    Blocks(Vec<serde_json::Value>),
}

/// Message content can be text or blocks
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MessageContent {
    /// Simple text content
    Text { text: String },
    /// Structured content blocks
    Blocks { content: Vec<ContentBlock> },
}

impl From<String> for MessageContent {
    fn from(text: String) -> Self {
        MessageContent::Text { text }
    }
}

impl From<&str> for MessageContent {
    fn from(text: &str) -> Self {
        MessageContent::Text {
            text: text.to_string(),
        }
    }
}

impl From<Vec<ContentBlock>> for MessageContent {
    fn from(blocks: Vec<ContentBlock>) -> Self {
        MessageContent::Blocks { content: blocks }
    }
}

/// Image source for user prompts
///
/// Represents the source of image data that can be included in user messages.
/// Claude supports both base64-encoded images and URL references.
///
/// # Supported Formats
///
/// - JPEG (`image/jpeg`)
/// - PNG (`image/png`)
/// - GIF (`image/gif`)
/// - WebP (`image/webp`)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImageSource {
    /// Base64-encoded image data
    Base64 {
        /// MIME type (e.g., "image/png", "image/jpeg", "image/gif", "image/webp")
        media_type: String,
        /// Base64-encoded image data (without data URI prefix)
        data: String,
    },
    /// URL reference to an image
    Url {
        /// Publicly accessible image URL
        url: String,
    },
}

/// Image block for user prompts
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ImageBlock {
    /// Image source (base64 or URL)
    pub source: ImageSource,
}

/// Content block for user prompts (input)
///
/// Represents content that can be included in user messages.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UserContentBlock {
    /// Text content
    Text {
        /// Text content string
        text: String,
    },
    /// Image content
    Image {
        /// Image source (base64 or URL)
        source: ImageSource,
    },
}

impl UserContentBlock {
    /// Create a text content block
    pub fn text(text: impl Into<String>) -> Self {
        UserContentBlock::Text { text: text.into() }
    }

    /// Create an image content block from base64 data
    ///
    /// # Arguments
    ///
    /// * `media_type` - MIME type of the image (e.g., "image/png", "image/jpeg")
    /// * `data` - Base64-encoded image data (without data URI prefix)
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The MIME type is not supported (valid types: image/jpeg, image/png, image/gif, image/webp)
    /// - The base64 data exceeds the maximum size limit (15MB)
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use claude_agent_sdk_rs::UserContentBlock;
    /// let block = UserContentBlock::image_base64("image/png", "iVBORw0KGgo=")?;
    /// # Ok::<(), claude_agent_sdk_rs::ClaudeError>(())
    /// ```
    pub fn image_base64(
        media_type: impl Into<String>,
        data: impl Into<String>,
    ) -> crate::errors::Result<Self> {
        let media_type_str = media_type.into();
        let data_str = data.into();

        // Validate MIME type
        if !SUPPORTED_IMAGE_MIME_TYPES.contains(&media_type_str.as_str()) {
            return Err(crate::errors::ImageValidationError::new(format!(
                "Unsupported media type '{}'. Supported types: {:?}",
                media_type_str, SUPPORTED_IMAGE_MIME_TYPES
            ))
            .into());
        }

        // Validate base64 size
        if data_str.len() > MAX_BASE64_SIZE {
            return Err(crate::errors::ImageValidationError::new(format!(
                "Base64 data exceeds maximum size of {} bytes (got {} bytes)",
                MAX_BASE64_SIZE,
                data_str.len()
            ))
            .into());
        }

        Ok(UserContentBlock::Image {
            source: ImageSource::Base64 {
                media_type: media_type_str,
                data: data_str,
            },
        })
    }

    /// Create an image content block from URL
    pub fn image_url(url: impl Into<String>) -> Self {
        UserContentBlock::Image {
            source: ImageSource::Url { url: url.into() },
        }
    }

    /// Validate a collection of content blocks
    ///
    /// Ensures the content is non-empty. This is used internally by query functions
    /// to provide consistent validation.
    ///
    /// # Errors
    ///
    /// Returns an error if the content blocks slice is empty.
    pub fn validate_content(blocks: &[UserContentBlock]) -> crate::Result<()> {
        if blocks.is_empty() {
            return Err(crate::errors::ClaudeError::InvalidConfig(
                "Content must include at least one block (text or image)".to_string(),
            ));
        }
        Ok(())
    }
}

impl From<String> for UserContentBlock {
    fn from(text: String) -> Self {
        UserContentBlock::Text { text }
    }
}

impl From<&str> for UserContentBlock {
    fn from(text: &str) -> Self {
        UserContentBlock::Text {
            text: text.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_content_block_text_serialization() {
        let block = ContentBlock::Text(TextBlock {
            text: "Hello".to_string(),
            ..Default::default()
        });

        let json = serde_json::to_value(&block).unwrap();
        assert_eq!(json["type"], "text");
        assert_eq!(json["text"], "Hello");
    }

    #[test]
    fn test_content_block_tool_use_serialization() {
        let block = ContentBlock::ToolUse(ToolUseBlock {
            id: "tool_123".to_string(),
            name: "Bash".to_string(),
            input: json!({"command": "echo hello"}),
            ..Default::default()
        });

        let json = serde_json::to_value(&block).unwrap();
        assert_eq!(json["type"], "tool_use");
        assert_eq!(json["id"], "tool_123");
        assert_eq!(json["name"], "Bash");
        assert_eq!(json["input"]["command"], "echo hello");
    }

    #[test]
    fn test_message_assistant_deserialization() {
        let json_str = r#"{
            "type": "assistant",
            "message": {
                "content": [{"type": "text", "text": "Hello"}],
                "model": "claude-sonnet-4"
            },
            "session_id": "test-session"
        }"#;

        let msg: Message = serde_json::from_str(json_str).unwrap();
        match msg {
            Message::Assistant(assistant) => {
                assert_eq!(assistant.session_id, Some("test-session".to_string()));
                assert_eq!(assistant.message.model, Some("claude-sonnet-4".to_string()));
            }
            _ => panic!("Expected Assistant variant"),
        }
    }

    #[test]
    fn test_message_result_deserialization() {
        let json_str = r#"{
            "type": "result",
            "subtype": "query_complete",
            "duration_ms": 1500,
            "duration_api_ms": 1200,
            "is_error": false,
            "num_turns": 3,
            "session_id": "test-session",
            "total_cost_usd": 0.0042
        }"#;

        let msg: Message = serde_json::from_str(json_str).unwrap();
        match msg {
            Message::Result(result) => {
                assert_eq!(result.subtype, "query_complete");
                assert_eq!(result.duration_ms, 1500);
                assert_eq!(result.num_turns, 3);
                assert_eq!(result.total_cost_usd, Some(0.0042));
            }
            _ => panic!("Expected Result variant"),
        }
    }

    #[test]
    fn test_message_system_deserialization() {
        let json_str = r#"{
            "type": "system",
            "subtype": "session_start",
            "cwd": "/home/user",
            "session_id": "test-session",
            "tools": ["Bash", "Read", "Write"]
        }"#;

        let msg: Message = serde_json::from_str(json_str).unwrap();
        match msg {
            Message::System(system) => {
                // An unknown subtype keeps every field.
                assert!(system.is_other());
                assert_eq!(system.subtype(), "session_start");
                assert_eq!(system.session_id(), Some("test-session"));
                assert_eq!(system.extra()["cwd"], "/home/user");
                assert_eq!(system.extra()["tools"].as_array().unwrap().len(), 3);
            }
            _ => panic!("Expected System variant"),
        }
    }

    #[test]
    fn test_tool_result_content_text() {
        let content = ToolResultContent::Text("Command output".to_string());
        let json = serde_json::to_value(&content).unwrap();
        assert_eq!(json, "Command output");
    }

    #[test]
    fn test_tool_result_content_blocks() {
        let content = ToolResultContent::Blocks(vec![json!({"type": "text", "text": "Result"})]);
        let json = serde_json::to_value(&content).unwrap();
        assert!(json.is_array());
        assert_eq!(json[0]["type"], "text");
    }

    #[test]
    fn test_image_source_base64_serialization() {
        let source = ImageSource::Base64 {
            media_type: "image/png".to_string(),
            data: "iVBORw0KGgo=".to_string(),
        };

        let json = serde_json::to_value(&source).unwrap();
        assert_eq!(json["type"], "base64");
        assert_eq!(json["media_type"], "image/png");
        assert_eq!(json["data"], "iVBORw0KGgo=");
    }

    #[test]
    fn test_image_source_url_serialization() {
        let source = ImageSource::Url {
            url: "https://example.com/image.png".to_string(),
        };

        let json = serde_json::to_value(&source).unwrap();
        assert_eq!(json["type"], "url");
        assert_eq!(json["url"], "https://example.com/image.png");
    }

    #[test]
    fn test_image_source_base64_deserialization() {
        let json_str = r#"{
            "type": "base64",
            "media_type": "image/jpeg",
            "data": "base64data=="
        }"#;

        let source: ImageSource = serde_json::from_str(json_str).unwrap();
        match source {
            ImageSource::Base64 { media_type, data } => {
                assert_eq!(media_type, "image/jpeg");
                assert_eq!(data, "base64data==");
            }
            _ => panic!("Expected Base64 variant"),
        }
    }

    #[test]
    fn test_image_source_url_deserialization() {
        let json_str = r#"{
            "type": "url",
            "url": "https://example.com/test.gif"
        }"#;

        let source: ImageSource = serde_json::from_str(json_str).unwrap();
        match source {
            ImageSource::Url { url } => {
                assert_eq!(url, "https://example.com/test.gif");
            }
            _ => panic!("Expected Url variant"),
        }
    }

    #[test]
    fn test_user_content_block_text_serialization() {
        let block = UserContentBlock::text("Hello world");

        let json = serde_json::to_value(&block).unwrap();
        assert_eq!(json["type"], "text");
        assert_eq!(json["text"], "Hello world");
    }

    #[test]
    fn test_user_content_block_image_base64_serialization() {
        let block = UserContentBlock::image_base64("image/png", "iVBORw0KGgo=").unwrap();

        let json = serde_json::to_value(&block).unwrap();
        assert_eq!(json["type"], "image");
        assert_eq!(json["source"]["type"], "base64");
        assert_eq!(json["source"]["media_type"], "image/png");
        assert_eq!(json["source"]["data"], "iVBORw0KGgo=");
    }

    #[test]
    fn test_user_content_block_image_url_serialization() {
        let block = UserContentBlock::image_url("https://example.com/image.webp");

        let json = serde_json::to_value(&block).unwrap();
        assert_eq!(json["type"], "image");
        assert_eq!(json["source"]["type"], "url");
        assert_eq!(json["source"]["url"], "https://example.com/image.webp");
    }

    #[test]
    fn test_user_content_block_from_string() {
        let block: UserContentBlock = "Test message".into();

        match block {
            UserContentBlock::Text { text } => {
                assert_eq!(text, "Test message");
            }
            _ => panic!("Expected Text variant"),
        }
    }

    #[test]
    fn test_user_content_block_from_owned_string() {
        let block: UserContentBlock = String::from("Owned message").into();

        match block {
            UserContentBlock::Text { text } => {
                assert_eq!(text, "Owned message");
            }
            _ => panic!("Expected Text variant"),
        }
    }

    #[test]
    fn test_image_block_serialization() {
        let block = ImageBlock {
            source: ImageSource::Base64 {
                media_type: "image/gif".to_string(),
                data: "R0lGODlh".to_string(),
            },
        };

        let json = serde_json::to_value(&block).unwrap();
        assert_eq!(json["source"]["type"], "base64");
        assert_eq!(json["source"]["media_type"], "image/gif");
        assert_eq!(json["source"]["data"], "R0lGODlh");
    }

    #[test]
    fn test_content_block_image_serialization() {
        let block = ContentBlock::Image(ImageBlock {
            source: ImageSource::Url {
                url: "https://example.com/photo.jpg".to_string(),
            },
        });

        let json = serde_json::to_value(&block).unwrap();
        assert_eq!(json["type"], "image");
        assert_eq!(json["source"]["type"], "url");
        assert_eq!(json["source"]["url"], "https://example.com/photo.jpg");
    }

    #[test]
    fn test_content_block_image_deserialization() {
        let json_str = r#"{
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": "image/webp",
                "data": "UklGR"
            }
        }"#;

        let block: ContentBlock = serde_json::from_str(json_str).unwrap();
        match block {
            ContentBlock::Image(image) => match image.source {
                ImageSource::Base64 { media_type, data } => {
                    assert_eq!(media_type, "image/webp");
                    assert_eq!(data, "UklGR");
                }
                _ => panic!("Expected Base64 source"),
            },
            _ => panic!("Expected Image variant"),
        }
    }

    #[test]
    fn test_user_content_block_deserialization() {
        let json_str = r#"{
            "type": "text",
            "text": "Describe this image"
        }"#;

        let block: UserContentBlock = serde_json::from_str(json_str).unwrap();
        match block {
            UserContentBlock::Text { text } => {
                assert_eq!(text, "Describe this image");
            }
            _ => panic!("Expected Text variant"),
        }
    }

    #[test]
    fn test_user_content_block_image_deserialization() {
        let json_str = r#"{
            "type": "image",
            "source": {
                "type": "url",
                "url": "https://example.com/diagram.png"
            }
        }"#;

        let block: UserContentBlock = serde_json::from_str(json_str).unwrap();
        match block {
            UserContentBlock::Image { source } => match source {
                ImageSource::Url { url } => {
                    assert_eq!(url, "https://example.com/diagram.png");
                }
                _ => panic!("Expected Url source"),
            },
            _ => panic!("Expected Image variant"),
        }
    }

    #[test]
    fn test_image_base64_valid() {
        let block = UserContentBlock::image_base64("image/png", "iVBORw0KGgo=");
        assert!(block.is_ok());
    }

    #[test]
    fn test_image_base64_invalid_mime_type() {
        let block = UserContentBlock::image_base64("image/bmp", "data");
        assert!(block.is_err());
        let err = block.unwrap_err().to_string();
        assert!(err.contains("Unsupported media type"));
        assert!(err.contains("image/bmp"));
    }

    #[test]
    fn test_image_base64_exceeds_size_limit() {
        let large_data = "a".repeat(MAX_BASE64_SIZE + 1);
        let block = UserContentBlock::image_base64("image/png", large_data);
        assert!(block.is_err());
        let err = block.unwrap_err().to_string();
        assert!(err.contains("exceeds maximum size"));
    }
}
