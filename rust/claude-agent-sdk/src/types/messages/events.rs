//! The top-level message kinds other than assistant, user, system, result and stream events:
//! `rate_limit_event`, `tool_progress`, `tool_use_summary`, `prompt_suggestion`,
//! `auth_status`, `conversation_reset` and `keep_alive`.

use serde::{Deserialize, Serialize};

use super::ExtraFields;
use super::serde_util::{is_empty_str, lenient_opt_i64, lenient_u64, string_enum};

string_enum! {
    /// Whether requests are being let through (`status` on `SDKRateLimitInfo`).
    pub enum RateLimitStatus {
        /// Within the limit.
        Allowed => "allowed",
        /// Within the limit, but past a warning threshold.
        AllowedWarning => "allowed_warning",
        /// Over the limit: requests are refused.
        Rejected => "rejected",
    }
}

string_enum! {
    /// Which plan window a reading is for (`rateLimitType`).
    pub enum RateLimitType {
        /// The five-hour session window.
        FiveHour => "five_hour",
        /// The seven-day window.
        SevenDay => "seven_day",
        /// The seven-day Opus window.
        SevenDayOpus => "seven_day_opus",
        /// The seven-day Sonnet window.
        SevenDaySonnet => "seven_day_sonnet",
        /// The seven-day overage-included window.
        SevenDayOverageIncluded => "seven_day_overage_included",
        /// Overage (extra usage).
        Overage => "overage",
    }
}

string_enum! {
    /// Why overage is not available (`overageDisabledReason`).
    pub enum OverageDisabledReason {
        /// Overage is not provisioned.
        OverageNotProvisioned => "overage_not_provisioned",
        /// The organisation disabled it.
        OrgLevelDisabled => "org_level_disabled",
        /// The organisation disabled it until a date.
        OrgLevelDisabledUntil => "org_level_disabled_until",
        /// Out of credits.
        OutOfCredits => "out_of_credits",
        /// The seat tier disabled it.
        SeatTierLevelDisabled => "seat_tier_level_disabled",
        /// The member's settings disabled it.
        MemberLevelDisabled => "member_level_disabled",
        /// The seat tier's credit limit is zero.
        SeatTierZeroCreditLimit => "seat_tier_zero_credit_limit",
        /// The group's credit limit is zero.
        GroupZeroCreditLimit => "group_zero_credit_limit",
        /// The member's credit limit is zero.
        MemberZeroCreditLimit => "member_zero_credit_limit",
        /// The organisation's service level disabled it.
        OrgServiceLevelDisabled => "org_service_level_disabled",
        /// No limits are configured.
        NoLimitsConfigured => "no_limits_configured",
        /// The status could not be fetched.
        FetchError => "fetch_error",
        /// Unknown.
        Unknown => "unknown",
    }
}

string_enum! {
    /// What discarded the conversation (`trigger` on `SDKConversationResetMessage`).
    pub enum ConversationResetTrigger {
        /// `/clear` (or `/reset`, `/new`).
        Clear => "clear",
        /// Leaving plan mode with the clear-context option.
        PlanModeExit => "plan_mode_exit",
        /// A fresh session to implement an approved plan.
        FreshSession => "fresh_session",
        /// An onboarding flow re-run inside a session.
        Onboarding => "onboarding",
    }
}

/// A change in plan rate-limit status (`SDKRateLimitEvent`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RateLimitEvent {
    /// The reading
    pub rate_limit_info: RateLimitInfo,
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

/// A plan rate-limit reading (`SDKRateLimitInfo`), every field the CLI sends.
///
/// Fields the TypeScript SDK marks `@internal` are typed here too, since they carry readings;
/// any the CLI adds later are in `extra`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RateLimitInfo {
    /// Whether requests are being let through. `None` only from a CLI that sent no status.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<RateLimitStatus>,
    /// When the window resets, as the CLI sends it (an integer; the CLI documents no unit,
    /// and the headers it reads give epoch seconds).
    #[serde(
        rename = "resetsAt",
        deserialize_with = "lenient_opt_i64",
        skip_serializing_if = "Option::is_none"
    )]
    pub resets_at: Option<i64>,
    /// Which window this reading is for
    #[serde(rename = "rateLimitType", skip_serializing_if = "Option::is_none")]
    pub rate_limit_type: Option<RateLimitType>,
    /// Fraction of the window used, usually 0-1
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utilization: Option<f64>,
    /// Per-window readings for the session (`@internal` in the TypeScript SDK)
    #[serde(rename = "unifiedWindows", skip_serializing_if = "Option::is_none")]
    pub unified_windows: Option<UnifiedRateLimitWindows>,
    /// Overage status
    #[serde(rename = "overageStatus", skip_serializing_if = "Option::is_none")]
    pub overage_status: Option<RateLimitStatus>,
    /// When overage resets
    #[serde(
        rename = "overageResetsAt",
        deserialize_with = "lenient_opt_i64",
        skip_serializing_if = "Option::is_none"
    )]
    pub overage_resets_at: Option<i64>,
    /// Why overage is not available
    #[serde(
        rename = "overageDisabledReason",
        skip_serializing_if = "Option::is_none"
    )]
    pub overage_disabled_reason: Option<OverageDisabledReason>,
    /// Whether overage is being used
    #[serde(rename = "isUsingOverage", skip_serializing_if = "Option::is_none")]
    pub is_using_overage: Option<bool>,
    /// Whether overage is in use
    #[serde(rename = "overageInUse", skip_serializing_if = "Option::is_none")]
    pub overage_in_use: Option<bool>,
    /// Whether overage is enabled
    #[serde(rename = "overageEnabled", skip_serializing_if = "Option::is_none")]
    pub overage_enabled: Option<bool>,
    /// The warning threshold passed
    #[serde(rename = "surpassedThreshold", skip_serializing_if = "Option::is_none")]
    pub surpassed_threshold: Option<f64>,
    /// Whether a daily cap has paused usage
    #[serde(rename = "dailyCapPaused", skip_serializing_if = "Option::is_none")]
    pub daily_cap_paused: Option<bool>,
    /// Usage-limit grace signal (`@internal` in the TypeScript SDK)
    #[serde(
        rename = "rateLimitGraceActive",
        skip_serializing_if = "Option::is_none"
    )]
    pub rate_limit_grace_active: Option<bool>,
    /// Monthly overage period reading
    #[serde(
        rename = "overagePeriodMonthly",
        skip_serializing_if = "Option::is_none"
    )]
    pub overage_period_monthly: Option<OveragePeriod>,
    /// Channel overage period reading
    #[serde(
        rename = "overagePeriodChannel",
        skip_serializing_if = "Option::is_none"
    )]
    pub overage_period_channel: Option<OveragePeriod>,
    /// Which limit applies (`service`, `channel`, `group_pool`)
    #[serde(rename = "limitScope", skip_serializing_if = "Option::is_none")]
    pub limit_scope: Option<String>,
    /// The member's spend limit
    #[serde(rename = "memberSpendLimit", skip_serializing_if = "Option::is_none")]
    pub member_spend_limit: Option<MemberSpendLimit>,
    /// Error code (`credits_required`)
    #[serde(rename = "errorCode", skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// Whether the user can buy credits
    #[serde(
        rename = "canUserPurchaseCredits",
        skip_serializing_if = "Option::is_none"
    )]
    pub can_user_purchase_credits: Option<bool>,
    /// Whether a chargeable payment method is saved
    #[serde(
        rename = "hasChargeableSavedPaymentMethod",
        skip_serializing_if = "Option::is_none"
    )]
    pub has_chargeable_saved_payment_method: Option<bool>,
    /// A usage-credit offer, for a limit banner
    #[serde(rename = "usageCreditOffer", skip_serializing_if = "Option::is_none")]
    pub usage_credit_offer: Option<serde_json::Value>,
    /// An offer to ask an admin for more, for a limit banner
    #[serde(rename = "adminRequestOffer", skip_serializing_if = "Option::is_none")]
    pub admin_request_offer: Option<serde_json::Value>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// Per-window readings (`unifiedWindows`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnifiedRateLimitWindows {
    /// The five-hour window
    #[serde(skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<RateLimitWindow>,
    /// The seven-day window
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seven_day: Option<RateLimitWindow>,
    /// The seven-day overage-included window
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seven_day_overage_included: Option<RateLimitWindow>,
    /// Windows this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// One window's reading.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RateLimitWindow {
    /// Fraction of the window used
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utilization: Option<f64>,
    /// When the window resets
    #[serde(
        rename = "resetsAt",
        deserialize_with = "lenient_opt_i64",
        skip_serializing_if = "Option::is_none"
    )]
    pub resets_at: Option<i64>,
    /// The window's status
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<RateLimitStatus>,
    /// The warning threshold passed
    #[serde(rename = "surpassedThreshold", skip_serializing_if = "Option::is_none")]
    pub surpassed_threshold: Option<f64>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// An overage period reading.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OveragePeriod {
    /// Fraction of the period's allowance used
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utilization: Option<f64>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A member's spend limit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemberSpendLimit {
    /// The limit's period (`daily`, `weekly`, `monthly`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A tool still running (`SDKToolProgressMessage`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolProgressMessage {
    /// Tool use ID
    pub tool_use_id: String,
    /// Tool name
    pub tool_name: String,
    /// The `tool_use` that started the subagent this came from; `None` on the main thread.
    pub parent_tool_use_id: Option<String>,
    /// Seconds the tool has run
    #[serde(deserialize_with = "lenient_u64")]
    pub elapsed_time_seconds: u64,
    /// The background task running the tool
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// A heartbeat rather than real progress
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heartbeat: Option<bool>,
    /// The subagent's type
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_type: Option<String>,
    /// A subagent's API retry
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_retry: Option<SubagentRetry>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A subagent's API retry, on a [`ToolProgressMessage`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubagentRetry {
    /// The subagent
    pub agent_id: String,
    /// Attempt number
    #[serde(deserialize_with = "lenient_u64")]
    pub attempt: u64,
    /// Retry budget
    #[serde(deserialize_with = "lenient_u64")]
    pub max_retries: u64,
    /// Delay before the retry, ms
    #[serde(deserialize_with = "lenient_u64")]
    pub retry_delay_ms: u64,
    /// HTTP status; `None` for a connection error
    #[serde(deserialize_with = "lenient_opt_i64")]
    pub error_status: Option<i64>,
    /// Error category
    pub error_category: String,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A summary of a run of tool calls (`SDKToolUseSummaryMessage`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolUseSummaryMessage {
    /// The summary
    pub summary: String,
    /// The tool calls summarised
    pub preceding_tool_use_ids: Vec<String>,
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

/// The predicted next prompt (`SDKPromptSuggestionMessage`), sent after a turn's result.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptSuggestionMessage {
    /// The suggested prompt
    pub suggestion: String,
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

/// Sign-in progress (`SDKAuthStatusMessage`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthStatusMessage {
    /// Whether sign-in is in progress
    #[serde(rename = "isAuthenticating")]
    pub is_authenticating: bool,
    /// Output lines of the sign-in flow
    pub output: Vec<String>,
    /// Error, if sign-in failed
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

/// The conversation was discarded (`SDKConversationResetMessage`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversationResetMessage {
    /// The id the fresh conversation goes on under
    pub new_conversation_id: String,
    /// Message UUID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub uuid: String,
    /// Session ID
    #[serde(skip_serializing_if = "is_empty_str")]
    pub session_id: String,
    /// What discarded it; informational, since every reset resets
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<ConversationResetTrigger>,
    /// With `clear`: the uuid of the `/clear` message
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_message_uuid: Option<String>,
    /// ISO timestamp, for display only
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// A liveness heartbeat (`keep_alive`). Receivers ignore it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeepAliveMessage {
    /// A start-up checkpoint passed, when the host asked for start-up marks
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup_mark: Option<String>,
    /// Fields this crate does not model.
    #[serde(flatten)]
    pub extra: ExtraFields,
}
