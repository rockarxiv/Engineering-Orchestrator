//! Claude's plan usage (`providers/claudeUsage.ts`): a session opened only to ask the CLI's
//! `get_usage` control request, and its answer read as readings.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use claude_agent_sdk_rs::ClaudeClient;
use serde_json::{Map, Value, json};

use crate::link::Link;
use crate::node::NodeContext;

const READ_TIMEOUT: Duration = Duration::from_millis(30_000);

/// `readClaudePlanUsage`: never rejects; `{ ok: false }` for anything that went wrong.
pub async fn plan_usage(
    executable: Option<&str>,
    api_key: Option<&str>,
    node: &NodeContext,
    link: &Arc<Link>,
) -> Value {
    let mut options = Map::new();
    options.insert("maxTurns".into(), json!(1));
    options.insert("settingSources".into(), json!([]));
    if let Some(executable) = executable.filter(|e| !e.is_empty()) {
        options.insert("pathToClaudeCodeExecutable".into(), json!(executable));
    }
    let mut env: HashMap<String, String> = node
        .env
        .iter()
        .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
        .collect();
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        env.insert("ANTHROPIC_API_KEY".into(), key.to_string());
    }
    let Ok(sdk_options) = eo_claude_bridge::options::translate(&options, env) else {
        return json!({ "ok": false });
    };
    let mut client = ClaudeClient::new(sdk_options);
    let answer = tokio::time::timeout(READ_TIMEOUT, async {
        client.connect().await.ok()?;
        client
            .sender()
            .ok()?
            .control_request(json!({ "subtype": "get_usage", "skip_behaviors": true }))
            .await
            .ok()
    })
    .await
    .ok()
    .flatten();
    let _ = client.disconnect().await;
    match answer {
        Some(answer) => usage_answer(&answer, link).await,
        None => json!({ "ok": false }),
    }
}

/// `claudeUsageAnswer`, its resets read by Node's `Date.parse`.
pub async fn usage_answer(answer: &Value, link: &Arc<Link>) -> Value {
    if !answer.is_object() {
        return json!({ "ok": false });
    }
    match answer.get("rate_limits_available") {
        Some(Value::Bool(false)) => {
            return json!({ "ok": true, "limitsApply": false, "readings": [] });
        }
        Some(Value::Bool(true)) => {}
        _ => return json!({ "ok": false }),
    }
    let mut readings = Vec::new();
    if let Some(Value::Object(limits)) = answer.get("rate_limits") {
        for window in crate::attachments::js_keys(limits) {
            let value = &limits[window.as_str()];
            if !value.is_object() {
                continue;
            }
            let share = value
                .get("utilization")
                .and_then(Value::as_f64)
                .filter(|f| f.is_finite());
            let resets = match value.get("resets_at").and_then(Value::as_str) {
                Some(stamp) => link
                    .ask("dateParse", json!({ "text": stamp }))
                    .await
                    .ok()
                    .and_then(|v| v.as_f64()),
                None => None,
            };
            let mut reading = Map::new();
            reading.insert("type".into(), json!("quota"));
            reading.insert("provider".into(), json!("claude"));
            reading.insert("window".into(), json!(window));
            if share.is_some() {
                reading.insert("utilization".into(), value["utilization"].clone());
            }
            reading.insert(
                "status".into(),
                json!(if share.is_some_and(|s| s >= 100.0) {
                    "rejected"
                } else {
                    "allowed"
                }),
            );
            if let Some(at) = resets.filter(|a| a.is_finite()) {
                reading.insert("resetsAt".into(), crate::codex::events::number(at));
            }
            readings.push(Value::Object(reading));
        }
    }
    json!({ "ok": true, "limitsApply": true, "readings": readings })
}
