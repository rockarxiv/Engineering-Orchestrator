//! What a Codex turn says, as EO's `AgentEvent`s (`mapThreadEvent` and its helpers in
//! `providers/codex.ts`): items, usage priced at the model the turn ran on, quota readings and
//! refusals, sign-in failures, and the hook's interceptions woven in after the call they fired on.

use serde_json::{Map, Value, json};

use super::pricing::{model_price, turn_cost_cents, turn_cost_microcents};
use crate::text::{tool_result_event_with, tool_result_text};

pub const PROVIDER: &str = "codex";

/// `EO_MCP_SERVER`: the catalogue's reserved name, the one EO's own tools come through.
pub const EO_MCP_SERVER: &str = "eo";

/// `SKILL_READ_TOOL_NAME`.
pub const SKILL_READ_TOOL: &str = "skill_read";

/// `MISSING_CODEX_SESSION`, case-insensitive.
pub fn is_missing_session(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    if lower.contains("no rollout found for thread id") || lower.contains("session not found") {
        return true;
    }
    // `rollout at .+ is empty`
    lower.find("rollout at ").is_some_and(|start| {
        let after = &lower[start + "rollout at ".len()..];
        after.match_indices(" is empty").any(|(at, _)| at >= 1)
    })
}

/// What a usage-limit message says of when it resets: the text after "try again at", which only
/// Node's `Date.parse` reads as the TypeScript read it.
pub fn reset_stamp(message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    let at = lower.find("try again at ")? + "try again at ".len();
    let rest = &message[at..];
    let end = rest.find('.').unwrap_or(rest.len());
    // `([^.]+)`: at least one character.
    (end > 0).then(|| crate::text::js_trim(&rest[..end]).to_string())
}

fn is_usage_limit(message: &str) -> bool {
    // `/you(?:'|’)ve (?:hit|reached) your usage limit|usage limit reached/i`
    let lower = message.to_ascii_lowercase();
    if lower.contains("usage limit reached") {
        return true;
    }
    ["you've ", "you\u{2019}ve "].iter().any(|you| {
        ["hit", "reached"]
            .iter()
            .any(|verb| lower.contains(&format!("{you}{verb} your usage limit")))
    })
}

/// `codexUsageLimitRefusal`, with the reset already read (`reset_stamp`, `Date.parse`).
pub fn usage_limit_refusal(message: &str, resets_at: Option<f64>) -> Option<Value> {
    if !is_usage_limit(message) {
        return None;
    }
    // `/usage limit for ([^.,]+)/i`
    let lower = message.to_ascii_lowercase();
    let named = lower
        .find("usage limit for ")
        .map(|at| {
            let rest = &message[at + "usage limit for ".len()..];
            let end = rest.find(['.', ',']).unwrap_or(rest.len());
            crate::text::js_trim(&rest[..end]).to_string()
        })
        .unwrap_or_default();
    let mut refusal = Map::new();
    refusal.insert("type".into(), json!("quota"));
    refusal.insert("provider".into(), json!(PROVIDER));
    refusal.insert(
        "window".into(),
        json!(if !named.is_empty() && crate::text::js_len(&named) <= 40 {
            named
        } else {
            "unknown".into()
        }),
    );
    refusal.insert("status".into(), json!("rejected"));
    if let Some(at) = resets_at.filter(|a| a.is_finite()) {
        refusal.insert("resetsAt".into(), number(at));
    }
    Some(Value::Object(refusal))
}

/// `codexErrorRefusal`.
pub fn error_refusal(info: Option<&Value>) -> Option<Value> {
    (info.and_then(Value::as_str) == Some("usageLimitExceeded")).then(|| {
        json!({ "type": "quota", "provider": PROVIDER, "window": "unknown", "status": "rejected" })
    })
}

/// `codexSignInFailure`.
pub fn sign_in_failure(info: Option<&Value>) -> bool {
    match info {
        Some(Value::String(s)) => s == "unauthorized",
        Some(Value::Object(o)) => o
            .values()
            .any(|detail| detail.get("httpStatusCode").and_then(Value::as_f64) == Some(401.0)),
        Some(Value::Array(a)) => a
            .iter()
            .any(|detail| detail.get("httpStatusCode").and_then(Value::as_f64) == Some(401.0)),
        _ => false,
    }
}

pub fn number(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9.0e15 {
        #[allow(clippy::cast_possible_truncation)]
        return json!(f as i64);
    }
    serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)
}

fn limit_prefixed(snapshot: &Value, name: &str) -> String {
    let id = snapshot.get("limitId").and_then(Value::as_str);
    let limit = match id {
        Some(id) if id != "codex" => Some(
            snapshot
                .get("limitName")
                .and_then(Value::as_str)
                .unwrap_or(id),
        ),
        _ => None,
    };
    match limit {
        Some(limit) if !limit.is_empty() => format!("{limit}_{name}"),
        _ => name.to_string(),
    }
}

fn window_name(snapshot: &Value, window: &Value, slot: &str) -> String {
    let minutes = window.get("windowDurationMins").and_then(Value::as_f64);
    let length = match minutes {
        None => slot.to_string(),
        Some(m) if m <= 0.0 => slot.to_string(),
        Some(m) if m % 1440.0 == 0.0 => format!("{}_day", js_number(m / 1440.0)),
        Some(m) if m % 60.0 == 0.0 => format!("{}_hour", js_number(m / 60.0)),
        Some(m) => format!("{}_minute", js_number(m)),
    };
    limit_prefixed(snapshot, &length)
}

fn js_number(f: f64) -> String {
    match number(f) {
        Value::Number(n) => crate::text::js_number(&n),
        _ => f.to_string(),
    }
}

/// `codexRateLimitReadings`.
pub fn rate_limit_readings(snapshot: &Value) -> Vec<Value> {
    let mut readings = Vec::new();
    for slot in ["primary", "secondary"] {
        let Some(window) = snapshot.get(slot).filter(|w| w.is_object()) else {
            continue;
        };
        let used = window
            .get("usedPercent")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let mut reading = Map::new();
        reading.insert("type".into(), json!("quota"));
        reading.insert("provider".into(), json!(PROVIDER));
        reading.insert("window".into(), json!(window_name(snapshot, window, slot)));
        reading.insert(
            "utilization".into(),
            window.get("usedPercent").cloned().unwrap_or(Value::Null),
        );
        reading.insert(
            "status".into(),
            json!(if used >= 100.0 { "rejected" } else { "allowed" }),
        );
        if let Some(at) = window.get("resetsAt").filter(|a| !a.is_null()) {
            reading.insert("resetsAt".into(), at.clone());
        }
        readings.push(Value::Object(reading));
    }
    if let Some(monthly) = snapshot.get("individualLimit").filter(|m| m.is_object()) {
        let remaining = monthly
            .get("remainingPercent")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let utilization = 100.0 - remaining;
        let mut reading = Map::new();
        reading.insert("type".into(), json!("quota"));
        reading.insert("provider".into(), json!(PROVIDER));
        reading.insert(
            "window".into(),
            json!(limit_prefixed(snapshot, "monthly_credits")),
        );
        reading.insert("utilization".into(), number(utilization));
        let spent = snapshot.get("spendControlReached").and_then(Value::as_bool) == Some(true);
        reading.insert(
            "status".into(),
            json!(if utilization >= 100.0 || spent {
                "rejected"
            } else {
                "allowed"
            }),
        );
        if let Some(at) = monthly.get("resetsAt").filter(|a| !a.is_null()) {
            reading.insert("resetsAt".into(), at.clone());
        }
        readings.push(Value::Object(reading));
    }
    readings
}

/// `codexServerStatus`.
fn server_status(servers: &Value) -> Value {
    let servers: Vec<Value> = servers
        .as_array()
        .map(|servers| {
            servers
                .iter()
                .map(|server| {
                    let status = server.get("status").and_then(Value::as_str).unwrap_or("");
                    json!({ "name": server.get("name").cloned().unwrap_or(Value::Null), "status": if status == "ready" { "connected" } else { status } })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({ "type": "server_status", "servers": servers })
}

fn sign_in_error(message: &str) -> Value {
    json!({ "type": "error", "message": format!("Codex needs signing in again: {message}"), "retryable": false, "signIn": true })
}

/// `usageEvent`: one turn's usage, priced at its model where EO knows the price.
pub fn usage_event(usage: &Value, model: Option<&str>) -> Value {
    let field = |k: &str| usage.get(k).cloned().unwrap_or(json!(0));
    let mut event = Map::new();
    event.insert("type".into(), json!("usage"));
    event.insert("scope".into(), json!("turn"));
    event.insert("tokensIn".into(), field("input_tokens"));
    event.insert("tokensOut".into(), field("output_tokens"));
    event.insert("cacheReadTokens".into(), field("cached_input_tokens"));
    event.insert("cacheWriteTokens".into(), field("cache_write_input_tokens"));
    event.insert("turns".into(), json!(1));
    if let Some(model) = model {
        event.insert("model".into(), json!(model));
    }
    match model.and_then(model_price) {
        Some(price) => {
            event.insert("costCents".into(), number(turn_cost_cents(usage, price)));
            event.insert(
                "costMicrocents".into(),
                number(turn_cost_microcents(usage, price)),
            );
        }
        None => {
            event.insert("unpriced".into(), json!({ "model": model }));
        }
    }
    Value::Object(event)
}

/// `codexSkillLoaded`.
fn skill_loaded(server: &str, tool: &str, input: Option<&Value>, completed: bool) -> Vec<Value> {
    if !completed || server != EO_MCP_SERVER || tool != SKILL_READ_TOOL {
        return Vec::new();
    }
    let Some(slug) = input
        .filter(|i| i.is_object() || i.is_array())
        .and_then(|i| i.get("slug"))
        .and_then(Value::as_str)
    else {
        return Vec::new();
    };
    let slug = crate::text::js_trim(slug);
    if slug.is_empty() {
        return Vec::new();
    }
    vec![json!({ "type": "skill_loaded", "slug": slug })]
}

/// `mapCompletedItem`.
fn map_completed_item(item: &Value) -> (Vec<Value>, bool) {
    let text = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or("");
    let id = item.get("id").cloned().unwrap_or(Value::Null);
    match item.get("type").and_then(Value::as_str) {
        Some("agent_message") => (vec![json!({ "type": "output", "text": text("text") })], true),
        Some("reasoning") => (
            if crate::text::js_trim(text("text")).is_empty() {
                Vec::new()
            } else {
                vec![json!({ "type": "reasoning", "text": text("text") })]
            },
            true,
        ),
        Some("command_execution") => {
            let status = text("status");
            let exit = item.get("exit_code");
            let ok = status == "completed" && exit.and_then(Value::as_f64) == Some(0.0);
            (
                vec![
                    json!({ "type": "tool_call", "name": "command_execution", "callId": id, "args": { "command": text("command") } }),
                    tool_result_event_with(
                        Some("command_execution"),
                        Some(&id),
                        ok,
                        text("aggregated_output"),
                        Some(status),
                        exit,
                    ),
                ],
                true,
            )
        }
        Some("file_change") => (
            item.get("changes")
                .and_then(Value::as_array)
                .map(|changes| {
                    changes
                        .iter()
                        .map(|c| json!({ "type": "file_edit", "path": c.get("path").cloned().unwrap_or(Value::Null) }))
                        .collect()
                })
                .unwrap_or_default(),
            true,
        ),
        Some("mcp_tool_call") => {
            let server = text("server");
            let tool = text("tool");
            // EO-198: EO's own server's tools by their bare names, every other `server/tool`.
            let name = if server == EO_MCP_SERVER {
                tool.to_string()
            } else {
                format!("{server}/{tool}")
            };
            let failure = item
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str);
            let result = item.get("result");
            let content = tool_result_text(
                result
                    .and_then(|r| r.get("content"))
                    .unwrap_or(&Value::Null),
            );
            let structured = result
                .and_then(|r| r.get("structured_content"))
                .filter(|s| !s.is_null());
            let output = match failure {
                Some(failure) => failure.to_string(),
                None => match structured {
                    Some(structured) if content.is_empty() => crate::text::json_stringify(structured),
                    _ => content,
                },
            };
            let ok = text("status") == "completed" && failure.is_none();
            let refused = structured.is_some_and(|s| match s {
                Value::Object(o) => o.contains_key("error"),
                _ => false,
            });
            let mut call = Map::new();
            call.insert("type".into(), json!("tool_call"));
            call.insert("name".into(), json!(name));
            call.insert("callId".into(), id.clone());
            if let Some(arguments) = item.get("arguments") {
                call.insert("args".into(), arguments.clone());
            }
            let mut mapped = vec![Value::Object(call)];
            mapped.extend(skill_loaded(
                server,
                tool,
                item.get("arguments"),
                ok && !refused,
            ));
            mapped.push(tool_result_event_with(
                Some(&name),
                Some(&id),
                ok,
                &output,
                Some(text("status")),
                None,
            ));
            (mapped, true)
        }
        Some("web_search") => (
            vec![json!({ "type": "tool_call", "name": "web_search", "args": { "query": text("query") } })],
            true,
        ),
        Some("todo_list") => {
            let lines: Vec<String> = item
                .get("items")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .map(|todo| {
                            let done = todo.get("completed").and_then(Value::as_bool) == Some(true);
                            format!(
                                "- [{}] {}",
                                if done { "x" } else { " " },
                                crate::text::js_string(todo.get("text").unwrap_or(&Value::Null))
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            (
                vec![json!({ "type": "output", "text": lines.join("\n") })],
                true,
            )
        }
        Some("error") => (
            vec![json!({ "type": "error", "message": text("message"), "retryable": true, "fatal": false })],
            true,
        ),
        _ => (Vec::new(), false),
    }
}

/// The resets the TypeScript read with `Date.parse` from this event's messages, which Node
/// is asked for before the event is mapped.
pub fn stamps_in(event: &Value) -> Vec<String> {
    let message = match event.get("type").and_then(Value::as_str) {
        Some("turn.failed") => event.get("error").and_then(|e| e.get("message")),
        Some("error") => event.get("message"),
        _ => None,
    };
    message
        .and_then(Value::as_str)
        .filter(|m| is_usage_limit(m))
        .and_then(reset_stamp)
        .into_iter()
        .collect()
}

/// `mapThreadEvent`. `parsed` answers `Date.parse` for the stamps `stamps_in` found.
pub fn map_thread_event(event: &Value, parsed: &dyn Fn(&str) -> Option<f64>) -> (Vec<Value>, bool) {
    let get = |k: &str| event.get(k);
    let refusal_of = |message: &str, info: Option<&Value>| {
        let resets = reset_stamp(message).and_then(|s| parsed(&s));
        usage_limit_refusal(message, resets).or_else(|| error_refusal(info))
    };
    match get("type").and_then(Value::as_str) {
        Some("thread.started") => {
            let mut started = Map::new();
            started.insert("type".into(), json!("thread_started"));
            started.insert(
                "threadId".into(),
                get("thread_id").cloned().unwrap_or(Value::Null),
            );
            if let Some(model) = get("model")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty())
            {
                started.insert("model".into(), json!(model));
            }
            if let Some(fork) = get("fork").filter(|f| !f.is_null()) {
                started.insert("fork".into(), fork.clone());
            }
            (vec![Value::Object(started)], true)
        }
        Some("turn.started" | "item.updated" | "turn.usage") => (Vec::new(), true),
        Some("turn.completed") => (
            vec![usage_event(
                get("usage").unwrap_or(&Value::Null),
                get("model").and_then(Value::as_str),
            )],
            true,
        ),
        Some("turn.failed") => {
            let error = get("error").cloned().unwrap_or(Value::Null);
            let message = error.get("message").and_then(Value::as_str).unwrap_or("");
            let info = error.get("codex_error_info");
            let mut mapped = Vec::new();
            if let Some(usage) = get("usage").filter(|u| !u.is_null()) {
                mapped.push(usage_event(usage, get("model").and_then(Value::as_str)));
            }
            mapped.extend(refusal_of(message, info));
            mapped.push(if sign_in_failure(info) {
                sign_in_error(message)
            } else {
                json!({ "type": "error", "message": message, "retryable": true })
            });
            (mapped, true)
        }
        Some("error") => {
            let message = get("message").and_then(Value::as_str).unwrap_or("");
            let info = get("codex_error_info");
            let mut mapped: Vec<Value> = refusal_of(message, info).into_iter().collect();
            mapped.push(if sign_in_failure(info) {
                sign_in_error(message)
            } else {
                json!({ "type": "error", "message": message, "retryable": false })
            });
            (mapped, true)
        }
        Some("rate_limits.updated") => (
            rate_limit_readings(get("rate_limits").unwrap_or(&Value::Null)),
            true,
        ),
        Some("mcp_servers.started") => (
            vec![server_status(get("servers").unwrap_or(&Value::Null))],
            true,
        ),
        Some("item.started") => {
            let item = get("item").cloned().unwrap_or(Value::Null);
            let tool = matches!(
                item.get("type").and_then(Value::as_str),
                Some("command_execution" | "mcp_tool_call")
            );
            (
                if tool {
                    vec![
                        json!({ "type": "heartbeat", "callStarted": item.get("id").cloned().unwrap_or(Value::Null) }),
                    ]
                } else {
                    Vec::new()
                },
                true,
            )
        }
        Some("item.completed") => map_completed_item(get("item").unwrap_or(&Value::Null)),
        Some("item.delta") => {
            let text = get("text").and_then(Value::as_str).unwrap_or("");
            (
                if text.is_empty() {
                    Vec::new()
                } else {
                    vec![
                        json!({ "type": "output_delta", "stream": get("stream").cloned().unwrap_or(Value::Null), "text": text }),
                    ]
                },
                true,
            )
        }
        Some("heartbeat") => (vec![json!({ "type": "heartbeat" })], true),
        Some("retrying") => (
            vec![
                json!({ "type": "retrying", "reason": get("message").cloned().unwrap_or(Value::Null) }),
            ],
            true,
        ),
        Some("compacted") => (vec![json!({ "type": "compacted" })], true),
        _ => (Vec::new(), false),
    }
}

/// `withInterceptions`: a refused call said at once, and a search interception said after the
/// tool call it fired on.
pub fn with_interceptions(
    mapped: Vec<Value>,
    pending: &mut Vec<Value>,
    arrived: Vec<Value>,
) -> Vec<Value> {
    let mut refused = Vec::new();
    for event in arrived {
        if event.get("type").and_then(Value::as_str) == Some("call_refused") {
            refused.push(event);
        } else {
            pending.push(event);
        }
    }
    if pending.is_empty() {
        refused.extend(mapped);
        return refused;
    }
    let mut woven = refused;
    for event in mapped {
        let call = (event.get("type").and_then(Value::as_str) == Some("tool_call"))
            .then(|| event.get("callId").cloned())
            .flatten();
        woven.push(event);
        let Some(call) = call else {
            continue;
        };
        let mut index = 0;
        while index < pending.len() {
            if pending[index].get("callId") == Some(&call) {
                woven.push(pending.remove(index));
            } else {
                index += 1;
            }
        }
    }
    woven
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_usage_limits_and_their_windows() {
        let message = "You've hit your usage limit for GPT-5. Switch to another model now, or try again at Sep 22, 2026 3:00 PM.";
        assert_eq!(
            stamps_in(&json!({ "type": "error", "message": message })),
            vec!["Sep 22, 2026 3:00 PM".to_string()]
        );
        assert_eq!(
            usage_limit_refusal(message, Some(5.0)),
            Some(
                json!({ "type": "quota", "provider": "codex", "window": "GPT-5", "status": "rejected", "resetsAt": 5 })
            )
        );
        assert!(usage_limit_refusal("nothing", None).is_none());
        assert!(is_missing_session("Rollout at /x/y is empty"));
        assert!(!is_missing_session("rollout at  is empty"));
    }

    #[test]
    fn names_windows_as_the_typescript_does() {
        let snapshot = json!({ "limitId": "codex", "limitName": null, "primary": { "usedPercent": 40, "windowDurationMins": 300, "resetsAt": 7 }, "secondary": { "usedPercent": 100, "windowDurationMins": 10080, "resetsAt": null } });
        let readings = rate_limit_readings(&snapshot);
        assert_eq!(readings[0]["window"], json!("5_hour"));
        assert_eq!(readings[1]["window"], json!("7_day"));
        assert_eq!(readings[1]["status"], json!("rejected"));
        assert!(readings[1].get("resetsAt").is_none());
    }

    #[test]
    fn weaves_interceptions_after_their_call() {
        let mut pending = Vec::new();
        let woven = with_interceptions(
            vec![
                json!({ "type": "tool_call", "callId": "c1" }),
                json!({ "type": "tool_result" }),
            ],
            &mut pending,
            vec![
                json!({ "type": "search_interception", "callId": "c1" }),
                json!({ "type": "call_refused", "callId": null }),
            ],
        );
        assert_eq!(
            woven
                .iter()
                .map(|e| e["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec![
                "call_refused",
                "tool_call",
                "search_interception",
                "tool_result"
            ]
        );
        assert!(pending.is_empty());
    }
}
