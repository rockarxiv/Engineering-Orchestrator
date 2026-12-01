//! `mapSdkMessage` and the readings beside it (claude.ts): one message the CLI wrote, as the
//! `AgentEvent`s it carries, worded and shaped as the TypeScript adapter shapes them.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::attachments::claude_skill_loaded;
use crate::text::{js_trim, tool_result_event, tool_result_text};

pub const PROVIDER: &str = "claude";
const MICROCENTS_PER_CENT: f64 = 1_000_000.0;

/// Which of EO's two delta streams an open content block feeds, or none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DeltaStream {
    Text,
    Reasoning,
    Silent,
}

/// What one query has said so far that a later message needs (`pendingCalls`, the open blocks,
/// `ClaudeTurnErrors`).
#[derive(Default)]
pub struct QueryState {
    pub pending_calls: HashMap<String, String>,
    pub blocks: HashMap<i64, DeltaStream>,
    pub sign_in: bool,
}

/// `normaliseToolName`: EO's own tools under their bare names.
pub fn normalise_tool_name(name: &str) -> &str {
    name.strip_prefix("mcp__eo__").unwrap_or(name)
}

/// `Math.round`.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

fn int(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9.0e15 {
        #[allow(clippy::cast_possible_truncation)]
        return json!(value as i64);
    }
    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}

fn num(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64)
}

/// `usageOf`: what a result says the query has cost so far.
pub fn usage_of(message: &Value) -> Value {
    let models: Vec<&Value> = message
        .get("modelUsage")
        .and_then(Value::as_object)
        .map(|m| m.values().collect())
        .unwrap_or_default();
    let field = |m: &Value, k: &str| num(m.get(k)).unwrap_or(f64::NAN);
    let reported = models.iter().any(|m| {
        field(m, "inputTokens")
            + field(m, "outputTokens")
            + field(m, "cacheReadInputTokens")
            + field(m, "cacheCreationInputTokens")
            > 0.0
    });
    let mut usage = Map::new();
    usage.insert("type".into(), json!("usage"));
    usage.insert("scope".into(), json!("session"));
    if reported {
        let sum = |f: &dyn Fn(&Value) -> f64| models.iter().fold(0.0, |total, m| total + f(m));
        usage.insert(
            "tokensIn".into(),
            int(sum(&|m| {
                field(m, "inputTokens")
                    + field(m, "cacheReadInputTokens")
                    + field(m, "cacheCreationInputTokens")
            })),
        );
        usage.insert("tokensOut".into(), int(sum(&|m| field(m, "outputTokens"))));
        usage.insert(
            "cacheReadTokens".into(),
            int(sum(&|m| field(m, "cacheReadInputTokens"))),
        );
        usage.insert(
            "cacheWriteTokens".into(),
            int(sum(&|m| field(m, "cacheCreationInputTokens"))),
        );
    } else {
        let u = message.get("usage").cloned().unwrap_or(Value::Null);
        let read = u.get("cache_read_input_tokens").filter(|v| !v.is_null());
        let write = u
            .get("cache_creation_input_tokens")
            .filter(|v| !v.is_null());
        let input = num(u.get("input_tokens")).unwrap_or(0.0)
            + num(write).unwrap_or(0.0)
            + num(read).unwrap_or(0.0);
        usage.insert("tokensIn".into(), int(input));
        usage.insert(
            "tokensOut".into(),
            int(num(u.get("output_tokens").filter(|v| !v.is_null())).unwrap_or(0.0)),
        );
        if let Some(read) = read {
            usage.insert("cacheReadTokens".into(), read.clone());
        }
        if let Some(write) = write {
            usage.insert("cacheWriteTokens".into(), write.clone());
        }
    }
    if let Some(turns) = message.get("num_turns") {
        usage.insert("turns".into(), turns.clone());
    }
    let usd = num(message.get("total_cost_usd")).unwrap_or(f64::NAN);
    usage.insert("costCents".into(), int(js_round(usd * 100.0)));
    usage.insert(
        "costMicrocents".into(),
        int(js_round(usd * 100.0 * MICROCENTS_PER_CENT)),
    );
    Value::Object(usage)
}

/// `answersTurn`: whether a result is the answer to the turn EO opened (EO-495).
pub fn answers_turn(message: &Value, said: &[String]) -> bool {
    let mut echoed: Vec<&str> = message
        .get("user_message_uuids")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if let Some(uuid) = message.get("user_message_uuid").and_then(Value::as_str) {
        echoed.push(uuid);
    }
    if !echoed.is_empty() {
        return echoed.iter().any(|uuid| said.iter().any(|s| s == uuid));
    }
    !(message.get("subtype").and_then(Value::as_str) == Some("success")
        && message.get("is_error") != Some(&json!(true))
        && message.get("num_turns") == Some(&json!(0)))
}

/// `deltaOf`: one streaming event of the Messages API, as the delta a person sees.
fn delta_of(event: &Value, blocks: &mut HashMap<i64, DeltaStream>) -> Vec<Value> {
    if !event.is_object() {
        return Vec::new();
    }
    let kind = event.get("type").and_then(Value::as_str);
    let Some(index) = event.get("index").and_then(Value::as_f64) else {
        if kind == Some("message_start") {
            blocks.clear();
        }
        return Vec::new();
    };
    #[allow(clippy::cast_possible_truncation)]
    let index = index as i64;
    match kind {
        Some("content_block_start") => {
            let block = event.get("content_block");
            let block_type = block.and_then(|b| b.get("type")).and_then(Value::as_str);
            let stream = match block_type {
                Some("text") => DeltaStream::Text,
                Some("thinking") => DeltaStream::Reasoning,
                Some("tool_use")
                    if block.and_then(|b| b.get("name")).and_then(Value::as_str)
                        == Some("StructuredOutput") =>
                {
                    DeltaStream::Text
                }
                _ => DeltaStream::Silent,
            };
            blocks.insert(index, stream);
            Vec::new()
        }
        Some("content_block_stop") => {
            blocks.remove(&index);
            Vec::new()
        }
        Some("content_block_delta") => {
            let stream = match blocks.get(&index) {
                Some(DeltaStream::Text) => "text",
                Some(DeltaStream::Reasoning) => "reasoning",
                _ => return Vec::new(),
            };
            let delta = event.get("delta");
            let text = match delta.and_then(|d| d.get("type")).and_then(Value::as_str) {
                Some("text_delta") => delta.and_then(|d| d.get("text")),
                Some("thinking_delta") => delta.and_then(|d| d.get("thinking")),
                Some("input_json_delta") => delta.and_then(|d| d.get("partial_json")),
                _ => None,
            };
            match text.and_then(Value::as_str) {
                Some(text) if !text.is_empty() => {
                    vec![json!({ "type": "output_delta", "stream": stream, "text": text })]
                }
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

/// What the CLI's retry says, in words a person can read (`retryingOf`).
fn retrying_of(retry: &Value) -> Value {
    let error = retry.get("error").and_then(Value::as_str);
    let status = retry.get("error_status");
    let reason = if retry.get("no_response").is_some() {
        "the API sent no response in time".to_string()
    } else {
        let known = error.and_then(|e| match e {
            "rate_limit" => Some("rate limited"),
            "overloaded" => Some("the API is overloaded"),
            "server_error" => Some("the API returned a server error"),
            _ => None,
        });
        match known {
            Some(words) => words.to_string(),
            None => match status {
                Some(Value::Null) => "the connection failed".to_string(),
                Some(n @ Value::Number(_)) if n.as_f64().is_some_and(|f| f != 0.0) => {
                    format!("the API answered {}", crate::text::js_string(n))
                }
                _ => error
                    .map(str::to_string)
                    .unwrap_or_else(|| "the request failed".to_string()),
            },
        }
    };
    let mut event = Map::new();
    event.insert("type".into(), json!("retrying"));
    event.insert("reason".into(), json!(reason));
    for (from, to) in [
        ("attempt", "attempt"),
        ("max_retries", "maxAttempts"),
        ("retry_delay_ms", "delayMs"),
    ] {
        if let Some(n) = retry.get(from).filter(|v| v.is_number()) {
            event.insert(to.into(), n.clone());
        }
    }
    Value::Object(event)
}

/// `mapSdkMessage`: the events, and whether the message was one this version knows.
pub fn map_message(message: &Value, state: &mut QueryState) -> (Vec<Value>, bool) {
    let kind = message.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "system" => {
            let subtype = message.get("subtype").and_then(Value::as_str);
            if subtype == Some("api_retry") {
                let error = message.get("error").and_then(Value::as_str);
                if message.get("error_status").and_then(Value::as_f64) == Some(401.0)
                    || error == Some("authentication_failed")
                {
                    state.sign_in = true;
                }
                return (vec![retrying_of(message)], true);
            }
            if subtype == Some("compact_boundary") {
                let metadata = message.get("compact_metadata");
                let mut event = Map::new();
                event.insert("type".into(), json!("compacted"));
                if let Some(trigger) = metadata
                    .and_then(|m| m.get("trigger"))
                    .and_then(Value::as_str)
                    .filter(|t| *t == "auto" || *t == "manual")
                {
                    event.insert("trigger".into(), json!(trigger));
                }
                if let Some(before) = metadata
                    .and_then(|m| m.get("pre_tokens"))
                    .filter(|v| v.is_number())
                {
                    event.insert("tokensBefore".into(), before.clone());
                }
                return (vec![Value::Object(event)], true);
            }
            if subtype != Some("init") {
                return (Vec::new(), true);
            }
            let mut started = Map::new();
            started.insert("type".into(), json!("thread_started"));
            if let Some(session) = message.get("session_id") {
                started.insert("threadId".into(), session.clone());
            }
            if let Some(model) = message
                .get("model")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty())
            {
                started.insert("model".into(), json!(model));
            }
            let mut mapped = vec![Value::Object(started)];
            if let Some(servers) = message.get("mcp_servers").and_then(Value::as_array) {
                let servers: Vec<Value> = servers.iter().map(|s| json!({ "name": s.get("name").cloned().unwrap_or(Value::Null), "status": s.get("status").cloned().unwrap_or(Value::Null) })).collect();
                mapped.push(json!({ "type": "server_status", "servers": servers }));
            }
            (mapped, true)
        }
        "assistant" => {
            let mut mapped = Vec::new();
            if message.get("error").and_then(Value::as_str) == Some("authentication_failed") {
                state.sign_in = true;
            }
            let content = message
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for block in content {
                match block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let text = block.get("text").and_then(Value::as_str).unwrap_or("");
                        if !js_trim(text).is_empty() {
                            mapped.push(json!({ "type": "output", "text": text }));
                        }
                    }
                    Some("thinking") => {
                        let text = block.get("thinking").and_then(Value::as_str).unwrap_or("");
                        if !js_trim(text).is_empty() {
                            mapped.push(json!({ "type": "reasoning", "text": text }));
                        }
                    }
                    Some("tool_use") => {
                        let name = normalise_tool_name(
                            block.get("name").and_then(Value::as_str).unwrap_or(""),
                        )
                        .to_string();
                        let id = block
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let input = block.get("input").cloned().unwrap_or(Value::Null);
                        state.pending_calls.insert(id.clone(), name.clone());
                        let mut call = Map::new();
                        call.insert("type".into(), json!("tool_call"));
                        call.insert("name".into(), json!(name));
                        if let Some(args) = block.get("input") {
                            call.insert("args".into(), args.clone());
                        }
                        call.insert(
                            "callId".into(),
                            block.get("id").cloned().unwrap_or(Value::Null),
                        );
                        mapped.push(Value::Object(call));
                        mapped.extend(claude_skill_loaded(&name, &input));
                        if let Some(path) = input.get("file_path").and_then(Value::as_str)
                            && matches!(name.as_str(), "Write" | "Edit" | "NotebookEdit")
                        {
                            mapped.push(json!({ "type": "file_edit", "path": path }));
                        }
                    }
                    _ => {}
                }
            }
            (mapped, true)
        }
        "result" => {
            let mut mapped = vec![usage_of(message)];
            let subtype = message.get("subtype").and_then(Value::as_str).unwrap_or("");
            let is_error = message.get("is_error").and_then(Value::as_bool) == Some(true)
                || message.get("is_error").is_some_and(|v| {
                    !v.is_null() && v != &json!(false) && v != &json!(0) && v != &json!("")
                });
            let result_text = message.get("result").and_then(Value::as_str);
            let failed = subtype != "success" || is_error;
            if failed && state.sign_in {
                let said = match result_text {
                    Some(text) if subtype == "success" && !js_trim(text).is_empty() => {
                        text.to_string()
                    }
                    _ => "Claude could not authenticate.".to_string(),
                };
                mapped.push(json!({ "type": "error", "message": format!("Claude needs signing in again: {said}"), "retryable": false, "signIn": true }));
            } else if subtype == "success" && is_error {
                mapped.push(json!({ "type": "error", "message": format!("Claude run ended with an API error: {}", crate::text::js_string(message.get("result").unwrap_or(&Value::Null))), "retryable": true }));
            } else if subtype == "success" {
                let data = match message.get("structured_output") {
                    Some(v) if !v.is_null() => Some(v.clone()),
                    _ => message.get("result").cloned(),
                };
                // `data: undefined` when neither is there, which JSON leaves out.
                mapped.push(match data {
                    Some(data) => json!({ "type": "result", "data": data }),
                    None => json!({ "type": "result" }),
                });
            } else if subtype == "error_max_budget_usd" {
                mapped.push(json!({ "type": "error", "message": "Claude run stopped at the budget it was given.", "retryable": false, "budget": true }));
            } else {
                mapped.push(json!({ "type": "error", "message": format!("Claude run ended: {subtype}"), "retryable": true }));
            }
            (mapped, true)
        }
        "rate_limit_event" => {
            let Some(info) = message.get("rate_limit_info").filter(|i| i.is_object()) else {
                return (Vec::new(), true);
            };
            let Some(status) = info.get("status") else {
                return (Vec::new(), true);
            };
            let mut quota = Map::new();
            quota.insert("type".into(), json!("quota"));
            quota.insert("provider".into(), json!(PROVIDER));
            quota.insert(
                "window".into(),
                info.get("rateLimitType")
                    .filter(|w| !w.is_null())
                    .cloned()
                    .unwrap_or_else(|| json!("unknown")),
            );
            if let Some(utilization) = info.get("utilization") {
                quota.insert("utilization".into(), utilization.clone());
            }
            quota.insert("status".into(), status.clone());
            if let Some(resets) = info.get("resetsAt") {
                quota.insert("resetsAt".into(), resets.clone());
            }
            (vec![Value::Object(quota)], true)
        }
        "user" => {
            let content = message.get("message").and_then(|m| m.get("content"));
            let Some(blocks) = content.and_then(Value::as_array) else {
                return (Vec::new(), true);
            };
            let mut mapped = Vec::new();
            for block in blocks {
                if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                    continue;
                }
                let id = block
                    .get("tool_use_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let name = id.as_ref().and_then(|id| state.pending_calls.remove(id));
                let ok = block.get("is_error") != Some(&json!(true));
                let output = tool_result_text(block.get("content").unwrap_or(&Value::Null));
                let event =
                    tool_result_event(name.as_deref(), block.get("tool_use_id"), ok, &output);
                mapped.push(event);
            }
            (mapped, true)
        }
        "stream_event" => {
            let top = message
                .get("parent_tool_use_id")
                .is_some_and(Value::is_null);
            let event = message.get("event").cloned().unwrap_or(Value::Null);
            (
                if top {
                    delta_of(&event, &mut state.blocks)
                } else {
                    Vec::new()
                },
                true,
            )
        }
        "tool_progress" => (vec![json!({ "type": "heartbeat" })], true),
        "prompt_suggestion" => {
            let text = message
                .get("suggestion")
                .and_then(Value::as_str)
                .filter(|t| !js_trim(t).is_empty());
            (text.map(|t| vec![json!({ "type": "prompt_suggestion", "text": t, "threadId": message.get("session_id").cloned().unwrap_or(Value::Null) })]).unwrap_or_default(), true)
        }
        "tool_use_summary" | "auth_status" | "conversation_reset" => (Vec::new(), true),
        _ => (Vec::new(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_usage_off_model_usage() {
        let result = json!({ "type": "result", "subtype": "success", "total_cost_usd": 0.0234, "num_turns": 2, "usage": { "input_tokens": 1200, "output_tokens": 340 }, "modelUsage": { "m": { "inputTokens": 10, "outputTokens": 5, "cacheReadInputTokens": 2, "cacheCreationInputTokens": 3 } } });
        assert_eq!(
            usage_of(&result),
            json!({ "type": "usage", "scope": "session", "tokensIn": 15, "tokensOut": 5, "cacheReadTokens": 2, "cacheWriteTokens": 3, "turns": 2, "costCents": 2, "costMicrocents": 2340000 })
        );
        let bare = json!({ "type": "result", "total_cost_usd": 0.0234, "usage": { "input_tokens": 1200, "output_tokens": 340 } });
        assert_eq!(usage_of(&bare)["tokensIn"], json!(1200));
        assert!(usage_of(&bare).get("cacheReadTokens").is_none());
    }

    #[test]
    fn maps_a_tool_call_and_its_result() {
        let mut state = QueryState::default();
        let (calls, _) = map_message(
            &json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "t1", "name": "mcp__eo__comment", "input": { "body": "x" } }] } }),
            &mut state,
        );
        assert_eq!(
            calls,
            vec![
                json!({ "type": "tool_call", "name": "comment", "args": { "body": "x" }, "callId": "t1" })
            ]
        );
        let (results, _) = map_message(
            &json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "ok" }] } }),
            &mut state,
        );
        assert_eq!(
            results,
            vec![
                json!({ "type": "tool_result", "name": "comment", "callId": "t1", "ok": true, "output": "ok", "truncated": false })
            ]
        );
    }
}
