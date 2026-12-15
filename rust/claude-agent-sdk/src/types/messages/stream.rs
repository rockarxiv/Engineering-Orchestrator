//! `stream_event`: the raw Messages API stream, passed through with `includePartialMessages`.

use serde::{Deserialize, Serialize};

use super::serde_util::{lenient_opt_u64, lenient_u64, string_tagged};
use super::{AssistantMessageInner, ContentBlock, ExtraFields};

/// Stream event message (`SDKPartialAssistantMessage`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamEvent {
    /// Event UUID
    pub uuid: String,
    /// Session ID
    pub session_id: String,
    /// The API stream event
    pub event: RawStreamEvent,
    /// The `tool_use` that started the subagent this came from; `None` on the main thread.
    pub parent_tool_use_id: Option<String>,
    /// Time to first token, ms, on the first event of a response
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<f64>,
    /// Client uuid of the user message this turn answers
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_message_uuid: Option<String>,
    /// Client uuids of every user message the turn consumed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_message_uuids: Option<Vec<String>>,
    /// Why this turn continues one a worker restart interrupted
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_reason: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A Messages API stream event (`BetaRawMessageStreamEvent`).
// Variants are kept unboxed so they can be built and matched as plain structs; a message is
// moved a few times on its way to the caller, so the size does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", tag = "type", rename_all = "snake_case")]
pub enum RawStreamEvent {
    /// A response began; carries the message with empty content.
    MessageStart(MessageStartEvent),
    /// The response's stop reason and usage changed.
    MessageDelta(MessageDeltaEvent),
    /// The response ended.
    MessageStop(MessageStopEvent),
    /// A content block began.
    ContentBlockStart(ContentBlockStartEvent),
    /// A content block grew.
    ContentBlockDelta(ContentBlockDeltaEvent),
    /// A content block ended.
    ContentBlockStop(ContentBlockStopEvent),
    /// A keep-alive ping.
    Ping(PingEvent),
    /// A stream error.
    Error(StreamErrorEvent),
    /// An event this crate does not model, `type` included, as it arrived.
    #[serde(untagged)]
    Other(serde_json::Value),
}

string_tagged!(RawStreamEvent, "type", |value| Ok(RawStreamEvent::Other(
    value
)));

impl Default for RawStreamEvent {
    fn default() -> Self {
        RawStreamEvent::Other(serde_json::Value::Object(ExtraFields::new()))
    }
}

impl RawStreamEvent {
    /// The event's `type` as the API spells it.
    pub fn event_type(&self) -> &str {
        match self {
            RawStreamEvent::MessageStart(_) => "message_start",
            RawStreamEvent::MessageDelta(_) => "message_delta",
            RawStreamEvent::MessageStop(_) => "message_stop",
            RawStreamEvent::ContentBlockStart(_) => "content_block_start",
            RawStreamEvent::ContentBlockDelta(_) => "content_block_delta",
            RawStreamEvent::ContentBlockStop(_) => "content_block_stop",
            RawStreamEvent::Ping(_) => "ping",
            RawStreamEvent::Error(_) => "error",
            RawStreamEvent::Other(value) => {
                value.get("type").and_then(|t| t.as_str()).unwrap_or("")
            }
        }
    }

    /// The content block index, for the `content_block_*` events.
    pub fn index(&self) -> Option<u64> {
        match self {
            RawStreamEvent::ContentBlockStart(e) => Some(e.index),
            RawStreamEvent::ContentBlockDelta(e) => Some(e.index),
            RawStreamEvent::ContentBlockStop(e) => Some(e.index),
            _ => None,
        }
    }
}

/// `message_start`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MessageStartEvent {
    /// The message, with the content so far (normally none)
    pub message: AssistantMessageInner,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `message_delta`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MessageDeltaEvent {
    /// The fields of the message that changed
    pub delta: MessageDelta,
    /// Cumulative usage
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<MessageDeltaUsage>,
    /// Context-management edits applied
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_management: Option<serde_json::Value>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// The changed fields in a `message_delta`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MessageDelta {
    /// Stop reason
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
    /// Stop sequence
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_sequence: Option<String>,
    /// Details of a refusal stop
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_details: Option<serde_json::Value>,
    /// Code-execution container
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<serde_json::Value>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Usage on a `message_delta` (`BetaMessageDeltaUsage`): cumulative, input tokens optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MessageDeltaUsage {
    /// Output tokens so far
    #[serde(deserialize_with = "lenient_u64")]
    pub output_tokens: u64,
    /// Input tokens
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub input_tokens: Option<u64>,
    /// Input tokens written to the cache
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub cache_creation_input_tokens: Option<u64>,
    /// Input tokens read from the cache
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub cache_read_input_tokens: Option<u64>,
    /// Server tool requests
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_tool_use: Option<super::ServerToolUsage>,
    /// Breakdown of output tokens
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens_details: Option<serde_json::Value>,
    /// Per-iteration usage
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iterations: Option<serde_json::Value>,
    /// Fallback credit usage
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_credit: Option<serde_json::Value>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `message_stop`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MessageStopEvent {
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `content_block_start`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContentBlockStartEvent {
    /// Block index
    #[serde(default, deserialize_with = "lenient_u64")]
    pub index: u64,
    /// The block as it starts (empty text, empty input, ...)
    pub content_block: ContentBlock,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `content_block_delta`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContentBlockDeltaEvent {
    /// Block index
    #[serde(default, deserialize_with = "lenient_u64")]
    pub index: u64,
    /// What was added to the block
    pub delta: ContentBlockDelta,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `content_block_stop`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContentBlockStopEvent {
    /// Block index
    #[serde(deserialize_with = "lenient_u64")]
    pub index: u64,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `ping`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PingEvent {
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `error`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamErrorEvent {
    /// The API error object
    pub error: serde_json::Value,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// What a `content_block_delta` adds (`BetaRawContentBlockDelta`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", tag = "type", rename_all = "snake_case")]
pub enum ContentBlockDelta {
    /// Text appended to a text block.
    TextDelta(TextDelta),
    /// Thinking appended to a thinking block.
    ThinkingDelta(ThinkingDelta),
    /// Partial JSON appended to a tool-use block's input.
    InputJsonDelta(InputJsonDelta),
    /// A thinking block's signature.
    SignatureDelta(SignatureDelta),
    /// A citation added to a text block.
    CitationsDelta(CitationsDelta),
    /// Compaction content.
    CompactionDelta(CompactionDelta),
    /// A delta this crate does not model, `type` included, as it arrived.
    #[serde(untagged)]
    Other(serde_json::Value),
}

string_tagged!(ContentBlockDelta, "type", |value| Ok(
    ContentBlockDelta::Other(value)
));

impl ContentBlockDelta {
    /// The delta's `type` as the API spells it.
    pub fn delta_type(&self) -> &str {
        match self {
            ContentBlockDelta::TextDelta(_) => "text_delta",
            ContentBlockDelta::ThinkingDelta(_) => "thinking_delta",
            ContentBlockDelta::InputJsonDelta(_) => "input_json_delta",
            ContentBlockDelta::SignatureDelta(_) => "signature_delta",
            ContentBlockDelta::CitationsDelta(_) => "citations_delta",
            ContentBlockDelta::CompactionDelta(_) => "compaction_delta",
            ContentBlockDelta::Other(value) => {
                value.get("type").and_then(|t| t.as_str()).unwrap_or("")
            }
        }
    }

    /// The text a text, thinking or input-JSON delta adds.
    pub fn text(&self) -> Option<&str> {
        match self {
            ContentBlockDelta::TextDelta(d) => Some(&d.text),
            ContentBlockDelta::ThinkingDelta(d) => Some(&d.thinking),
            ContentBlockDelta::InputJsonDelta(d) => Some(&d.partial_json),
            _ => None,
        }
    }
}

/// `text_delta`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextDelta {
    /// The text added
    pub text: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `thinking_delta`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThinkingDelta {
    /// The thinking added
    pub thinking: String,
    /// Estimated thinking tokens, when the text is omitted
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub estimated_tokens: Option<u64>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `input_json_delta`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputJsonDelta {
    /// The JSON fragment added
    pub partial_json: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `signature_delta`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignatureDelta {
    /// The signature
    pub signature: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `citations_delta`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CitationsDelta {
    /// The citation (its shape depends on its `type`)
    pub citation: serde_json::Value,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `compaction_delta`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompactionDelta {
    /// Compaction summary text
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Encrypted compaction content
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encrypted_content: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}
