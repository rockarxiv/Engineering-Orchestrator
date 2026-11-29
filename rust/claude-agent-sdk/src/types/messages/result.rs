//! The `result` message that ends a turn, and the usage and cost it carries.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::ExtraFields;
use super::serde_util::{
    lenient_f64, lenient_opt_i64, lenient_opt_u64, lenient_u32, lenient_u64, string_enum,
};

string_enum! {
    /// How a turn ended (`subtype` on `SDKResultMessage`).
    pub enum ResultSubtype {
        /// The turn completed. `is_error` may still be set, for an API error the CLI gave up on.
        Success => "success",
        /// The turn failed while running.
        ErrorDuringExecution => "error_during_execution",
        /// The turn hit `maxTurns`.
        ErrorMaxTurns => "error_max_turns",
        /// The turn hit `maxBudgetUsd`.
        ErrorMaxBudgetUsd => "error_max_budget_usd",
        /// The model could not produce valid structured output within the retries allowed.
        ErrorMaxStructuredOutputRetries => "error_max_structured_output_retries",
    }
}

// `string_enum!` writes the derives, so `#[default]` cannot be put on a variant.
#[allow(clippy::derivable_impls)]
impl Default for ResultSubtype {
    fn default() -> Self {
        ResultSubtype::Success
    }
}

/// Result message indicating query completion (`SDKResultSuccess` / `SDKResultError`).
///
/// One struct for both: `result` and `structured_output` are set on success, `errors` on the
/// error subtypes. `total_cost_usd` and `model_usage` are running totals for the session.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResultMessage {
    /// Result subtype
    pub subtype: ResultSubtype,
    /// Duration in milliseconds
    #[serde(default, deserialize_with = "lenient_u64")]
    pub duration_ms: u64,
    /// API duration in milliseconds
    #[serde(default, deserialize_with = "lenient_u64")]
    pub duration_api_ms: u64,
    /// Whether this is an error result
    #[serde(default)]
    pub is_error: bool,
    /// Number of turns in conversation
    #[serde(default, deserialize_with = "lenient_u32")]
    pub num_turns: u32,
    /// Session ID
    #[serde(default)]
    pub session_id: String,
    /// Message UUID
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    /// Total cost in USD for the session so far
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cost_usd: Option<f64>,
    /// Usage statistics for the session's main model
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// Usage and cost per model, keyed by the model string (`modelUsage`)
    #[serde(
        default,
        rename = "modelUsage",
        skip_serializing_if = "Option::is_none"
    )]
    pub model_usage: Option<BTreeMap<String, ModelUsage>>,
    /// Result text (success only)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// Structured output (when output_format is specified)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_output: Option<serde_json::Value>,
    /// Error messages (error subtypes only)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errors: Option<Vec<String>>,
    /// The last response's stop reason
    #[serde(default)]
    pub stop_reason: Option<String>,
    /// HTTP status of the API error a `success`/`is_error` result reports
    #[serde(
        default,
        deserialize_with = "lenient_opt_i64",
        skip_serializing_if = "Option::is_none"
    )]
    pub api_error_status: Option<i64>,
    /// Tool calls the permission system denied
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_denials: Option<Vec<PermissionDenial>>,
    /// A tool call deferred to the host
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred_tool_use: Option<DeferredToolUse>,
    /// Why the loop stopped (`completed`, `max_turns`, `budget_exhausted`, ...)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_reason: Option<String>,
    /// User messages still queued behind this turn
    #[serde(
        default,
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub queued_turn_count: Option<u64>,
    /// Index of this result among the session's results
    #[serde(
        default,
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub result_index: Option<u64>,
    /// When the credential in use expires (ISO timestamp)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_expires_at: Option<String>,
    /// Fast mode state (`off`, `cooldown`, `on`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_mode_state: Option<String>,
    /// Why fast mode is disabled
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_mode_disabled_reason: Option<String>,
    /// Why the session failed to start (error subtypes only)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_failure_reason: Option<String>,
    /// A config file that failed to parse (error subtypes only)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalid_config_file: Option<InvalidConfigFile>,
    /// Provenance of the prompt that started the turn (`SDKMessageOrigin`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<serde_json::Value>,
    /// Client uuid of the user message this turn answers
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_message_uuid: Option<String>,
    /// Client uuids of every user message the turn consumed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_message_uuids: Option<Vec<String>>,
    /// Why this turn continues one a worker restart interrupted
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_reason: Option<String>,
    /// The local slash command the turn ran
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_command: Option<String>,
    /// Time to first token, ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<f64>,
    /// Time to first streamed token, ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_stream_ms: Option<f64>,
    /// Time until the request was sent, ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_to_request_ms: Option<f64>,
    /// Wall-clock time the request was sent, ms since the epoch
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_sent_wall_ms: Option<f64>,
    /// Time to the first content frame, ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_content_frame_ms: Option<f64>,
    /// Time to the first stream post, ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_stream_post_ms: Option<f64>,
    /// Time to the first stream post's acknowledgement, ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_stream_post_ack_ms: Option<f64>,
    /// Queue wait of the first stream post, ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_stream_post_queue_wait_ms: Option<f64>,
    /// What the first stream post queued behind
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_stream_post_queued_behind: Option<String>,
    /// Wall-clock time of the first stream post, ms since the epoch
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_stream_post_wall_ms: Option<f64>,
    /// Time to the first text post, ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_text_post_ms: Option<f64>,
    /// Queue wait of the first text post, ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_text_post_queue_wait_ms: Option<f64>,
    /// What the first text post queued behind
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_text_post_queued_behind: Option<String>,
    /// Wall-clock time of the first text post, ms since the epoch
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_text_post_wall_ms: Option<f64>,
    /// Time from process spawn to the request, ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_to_request_from_spawn_ms: Option<f64>,
    /// Whether a warm spare process served the turn
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm_spare_claimed: Option<bool>,
    /// The origin the timing fields are measured from, ms since the epoch
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_origin_ms: Option<f64>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

impl ResultMessage {
    /// Whether the turn completed without error (`success` and not `is_error`).
    pub fn is_success(&self) -> bool {
        self.subtype == ResultSubtype::Success && !self.is_error
    }
}

/// API token usage (the Messages API `Usage` object).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// Uncached input tokens
    #[serde(deserialize_with = "lenient_u64")]
    pub input_tokens: u64,
    /// Output tokens
    #[serde(deserialize_with = "lenient_u64")]
    pub output_tokens: u64,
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
    /// Cache writes by lifetime
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_creation: Option<CacheCreation>,
    /// Server tool requests
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_tool_use: Option<ServerToolUsage>,
    /// Service tier (`standard`, `priority`, `batch`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    /// Speed (`standard`, `fast`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<String>,
    /// Where inference ran
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inference_geo: Option<String>,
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

/// Cache writes by lifetime.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CacheCreation {
    /// Tokens written with a one-hour lifetime
    #[serde(deserialize_with = "lenient_u64")]
    pub ephemeral_1h_input_tokens: u64,
    /// Tokens written with a five-minute lifetime
    #[serde(deserialize_with = "lenient_u64")]
    pub ephemeral_5m_input_tokens: u64,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Server tool requests made.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerToolUsage {
    /// Web search requests
    #[serde(deserialize_with = "lenient_u64")]
    pub web_search_requests: u64,
    /// Web fetch requests
    #[serde(
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub web_fetch_requests: Option<u64>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Usage and cost for one model over the session (`ModelUsage`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelUsage {
    /// Uncached input tokens
    #[serde(rename = "inputTokens", deserialize_with = "lenient_u64")]
    pub input_tokens: u64,
    /// Output tokens
    #[serde(rename = "outputTokens", deserialize_with = "lenient_u64")]
    pub output_tokens: u64,
    /// Thinking tokens
    #[serde(
        rename = "thinkingTokens",
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub thinking_tokens: Option<u64>,
    /// Input tokens read from the cache
    #[serde(rename = "cacheReadInputTokens", deserialize_with = "lenient_u64")]
    pub cache_read_input_tokens: u64,
    /// Input tokens written to the cache
    #[serde(rename = "cacheCreationInputTokens", deserialize_with = "lenient_u64")]
    pub cache_creation_input_tokens: u64,
    /// Cache writes with a five-minute lifetime, inside `cache_creation_input_tokens`
    #[serde(
        rename = "cacheCreationEphemeral5mInputTokens",
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub cache_creation_ephemeral_5m_input_tokens: Option<u64>,
    /// Cache writes with a one-hour lifetime, inside `cache_creation_input_tokens`
    #[serde(
        rename = "cacheCreationEphemeral1hInputTokens",
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub cache_creation_ephemeral_1h_input_tokens: Option<u64>,
    /// Web search requests
    #[serde(rename = "webSearchRequests", deserialize_with = "lenient_u64")]
    pub web_search_requests: u64,
    /// Cost in USD
    #[serde(rename = "costUSD", deserialize_with = "lenient_f64")]
    pub cost_usd: f64,
    /// The model's context window, in tokens
    #[serde(
        rename = "contextWindow",
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub context_window: Option<u64>,
    /// The model's output-token limit
    #[serde(
        rename = "maxOutputTokens",
        deserialize_with = "lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_output_tokens: Option<u64>,
    /// Canonical model id used for pricing
    #[serde(rename = "canonicalModel", skip_serializing_if = "Option::is_none")]
    pub canonical_model: Option<String>,
    /// API provider that served the model
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Price table the cost was computed from (`list`, `managed`, `unknown`)
    #[serde(rename = "costBasis", skip_serializing_if = "Option::is_none")]
    pub cost_basis: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A tool call the permission system denied (`SDKPermissionDenial`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionDenial {
    /// Tool name
    pub tool_name: String,
    /// Tool use ID
    pub tool_use_id: String,
    /// The input the tool was called with
    pub tool_input: serde_json::Value,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A tool call deferred to the host (`SDKDeferredToolUse`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeferredToolUse {
    /// Tool use ID
    pub id: String,
    /// Tool name
    pub name: String,
    /// Tool input
    pub input: serde_json::Value,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A config file that failed to parse.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InvalidConfigFile {
    /// The file
    pub path: String,
    /// Whether it is the global config
    pub is_global: bool,
    /// Whether a backup was looked for
    pub backup_searched: bool,
    /// The backup found
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}
