//! Typed answers to the control requests a client sends the CLI.
//!
//! The shapes follow the CLI's stream-json control protocol as the TypeScript SDK's
//! declarations describe it (`McpServerStatus`, `ModelInfo`, `SDKControlInterruptResponse`).
//! Every struct is lenient: fields the CLI adds later are kept in `extra` instead of being
//! dropped or failing the parse, because the CLI grows faster than any SDK does.

use serde::{Deserialize, Serialize};

/// One configured MCP server and its connection state, as `mcp_status` reports it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpServerStatus {
    /// The server's name, as it was registered.
    pub name: String,
    /// `connected`, `failed`, `needs-auth`, `pending` or `disabled` (kept as a string so a
    /// state the CLI adds later still comes through).
    pub status: String,
    /// The server's own name and version, once connected.
    #[serde(
        rename = "serverInfo",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub server_info: Option<McpServerInfo>,
    /// Why the server failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Every other field the CLI sent (config, scope, tools, ...).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// An MCP server's self-reported identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpServerInfo {
    /// Server name.
    #[serde(default)]
    pub name: String,
    /// Server version.
    #[serde(default)]
    pub version: String,
}

/// One selectable model, as the `initialize` answer lists it under `models`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelInfo {
    /// The identifier to pass to `set_model` or the `model` option.
    pub value: String,
    /// What a person is shown.
    #[serde(rename = "displayName", default)]
    pub display_name: String,
    /// One line about the model.
    #[serde(default)]
    pub description: String,
    /// The model id the alias resolves to, when the CLI says.
    #[serde(
        rename = "resolvedModel",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub resolved_model: Option<String>,
    /// Whether the model takes an effort level.
    #[serde(
        rename = "supportsEffort",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub supports_effort: Option<bool>,
    /// Effort levels the model takes (`low`, `medium`, `high`, `xhigh`, `max`).
    #[serde(
        rename = "supportedEffortLevels",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub supported_effort_levels: Option<Vec<String>>,
    /// Whether the model supports adaptive thinking.
    #[serde(
        rename = "supportsAdaptiveThinking",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub supports_adaptive_thinking: Option<bool>,
    /// Whether the model supports fast mode.
    #[serde(
        rename = "supportsFastMode",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub supports_fast_mode: Option<bool>,
    /// Whether the model supports auto mode.
    #[serde(
        rename = "supportsAutoMode",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub supports_auto_mode: Option<bool>,
    /// Every other field the CLI sent.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// The receipt an `interrupt` returns on CLIs that advertise `interrupt_receipt_v1`.
///
/// Older CLIs answer an interrupt with an empty success, which reads as `None`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct InterruptReceipt {
    /// UUIDs of queued user messages that will still run unless cancelled.
    #[serde(default)]
    pub still_queued: Vec<String>,
    /// UUIDs the interrupt cancelled (only when it was sent with `cancel_queued`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mcp_server_status_keeps_unknown_fields() {
        let status: McpServerStatus = serde_json::from_value(json!({
            "name": "eo",
            "status": "connected",
            "serverInfo": {"name": "eo-mcp", "version": "1.0.0"},
            "scope": "dynamic",
            "tools": [{"name": "ticket_get"}]
        }))
        .unwrap();
        assert_eq!(status.name, "eo");
        assert_eq!(status.status, "connected");
        assert_eq!(status.server_info.unwrap().version, "1.0.0");
        assert_eq!(status.extra["scope"], "dynamic");
        assert!(status.extra.contains_key("tools"));
    }

    #[test]
    fn model_info_parses_camel_case() {
        let model: ModelInfo = serde_json::from_value(json!({
            "value": "opus",
            "displayName": "Opus",
            "description": "Most capable",
            "supportsEffort": true,
            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
            "somethingNew": 1
        }))
        .unwrap();
        assert_eq!(model.value, "opus");
        assert_eq!(model.display_name, "Opus");
        assert_eq!(model.supports_effort, Some(true));
        assert_eq!(model.supported_effort_levels.unwrap().len(), 5);
        assert_eq!(model.extra["somethingNew"], 1);
    }
}
