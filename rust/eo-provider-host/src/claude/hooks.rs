//! EO's `PreToolUse` hooks (claude.ts `searchInterception`, `callRefusals`, `fenceRefusals`),
//! as closures the query registers. What each fires is queued for the turn to drain at the next
//! message boundary (EO-168).

use std::sync::{Arc, Mutex, PoisonError};

use futures::FutureExt;
use serde_json::{Value, json};

use super::options::{Hook, HookEntry};
use super::query::{HookFn, Hooks};
use crate::link::Link;

/// The firings a turn has not yet emitted.
pub type Interceptions = Arc<Mutex<Vec<Value>>>;

pub fn drain(queue: &Interceptions) -> Vec<Value> {
    std::mem::take(&mut *queue.lock().unwrap_or_else(PoisonError::into_inner))
}

fn record(queue: &Interceptions, event: Value) {
    queue
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(event);
}

fn call_id(input: &Value) -> Value {
    match input.get("tool_use_id").and_then(Value::as_str) {
        Some(id) if !id.is_empty() => json!(id),
        _ => Value::Null,
    }
}

fn pre_tool_use(input: &Value) -> bool {
    input.get("hook_event_name").and_then(Value::as_str) == Some("PreToolUse")
}

/// `refusalHookOutput`.
fn refusal_output(reason: &str) -> Value {
    json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason } })
}

/// `refusedCall` (`providers/callRefusal.ts`).
pub fn refused_call(
    tool: &str,
    eo_tools: &[String],
    repository_server: Option<&str>,
    answer_tool: Option<&str>,
) -> Option<String> {
    if answer_tool == Some(tool) {
        return None;
    }
    if let Some(bare) = tool.strip_prefix("mcp__eo__")
        && eo_tools.iter().any(|t| t == bare)
    {
        return None;
    }
    if let Some(server) = repository_server
        && tool.starts_with(&format!("mcp__{server}__"))
    {
        return None;
    }
    if eo_tools.is_empty() && repository_server.is_none() {
        return Some(format!(
            "EO refused this call: this turn may make no calls. `{tool}` was not run, and nothing it would have done happened."
        ));
    }
    Some(format!(
        "EO refused this call: this turn is a learning review, which may read and write memory and skills and read the repository index, and nothing else. `{tool}` was not run, and nothing it would have done happened."
    ))
}

/// The closures for a turn's hooks, reporting into `queue`.
pub fn hooks_for(
    entries: &[HookEntry],
    queue: &Interceptions,
    link: &Arc<Link>,
    turn: &str,
) -> Hooks {
    entries
        .iter()
        .map(|entry| {
            let queue = Arc::clone(queue);
            let link = Arc::clone(link);
            let turn = turn.to_string();
            let hook: HookFn = match entry.hook.clone() {
                Hook::SearchNudge { root } => Arc::new(move |input: Value, _id: Option<String>| {
                    let (queue, link, turn, root) = (Arc::clone(&queue), Arc::clone(&link), turn.clone(), root.clone());
                    async move {
                        if !pre_tool_use(&input) {
                            return Ok(json!({}));
                        }
                        let tool = input.get("tool_name").cloned().unwrap_or(Value::Null);
                        let asked = link
                            .ask("searchNudge", json!({ "turn": turn, "tool": tool, "input": input.get("tool_input").cloned().unwrap_or(Value::Null), "root": root }))
                            .await?;
                        if asked.is_null() {
                            return Ok(json!({}));
                        }
                        record(
                            &queue,
                            json!({
                                "type": "search_interception",
                                "tool": tool,
                                "callId": call_id(&input),
                                "kind": asked.get("kind").cloned().unwrap_or(Value::Null),
                                "needle": asked.get("needle").cloned().unwrap_or(Value::Null),
                                "suggestion": asked.get("nudge").cloned().unwrap_or(Value::Null),
                            }),
                        );
                        Ok(json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "additionalContext": asked.get("nudge").cloned().unwrap_or(Value::Null) } }))
                    }
                    .boxed()
                }),
                Hook::Refusals { eo_tools, repository_server, answers } => Arc::new(move |input: Value, _id: Option<String>| {
                    let reason = if pre_tool_use(&input) {
                        let tool = crate::text::js_string(input.get("tool_name").unwrap_or(&Value::Null));
                        refused_call(&tool, &eo_tools, repository_server.as_deref(), answers.then_some(super::options::CLAUDE_ANSWER_TOOL))
                    } else {
                        None
                    };
                    async move { Ok(reason.map_or_else(|| json!({}), |r| refusal_output(&r))) }.boxed()
                }),
                Hook::Fence { fence } => Arc::new(move |input: Value, _id: Option<String>| {
                    let (queue, link, fence) = (Arc::clone(&queue), Arc::clone(&link), fence.clone());
                    async move {
                        if !pre_tool_use(&input) {
                            return Ok(json!({}));
                        }
                        let cwd = input.get("cwd").and_then(Value::as_str).filter(|c| !c.is_empty()).map(|c| json!(c)).unwrap_or(Value::Null);
                        let tool = input.get("tool_name").cloned().unwrap_or(Value::Null);
                        let refusal = link
                            .ask("fencedCall", json!({ "tool": tool, "input": input.get("tool_input").cloned().unwrap_or(Value::Null), "fence": fence, "cwd": cwd }))
                            .await?;
                        if refusal.is_null() {
                            return Ok(json!({}));
                        }
                        let reason = refusal.get("reason").cloned().unwrap_or(Value::Null);
                        record(
                            &queue,
                            json!({
                                "type": "call_refused",
                                "tool": tool,
                                "callId": call_id(&input),
                                "rule": refusal.get("rule").cloned().unwrap_or(Value::Null),
                                "call": refusal.get("call").cloned().unwrap_or(Value::Null),
                                "reason": reason,
                            }),
                        );
                        Ok(refusal_output(reason.as_str().unwrap_or("")))
                    }
                    .boxed()
                }),
            };
            (entry.matcher.clone(), hook)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_as_the_typescript_does() {
        let tools = vec!["memory_read".to_string()];
        assert_eq!(
            refused_call("mcp__eo__memory_read", &tools, None, None),
            None
        );
        assert_eq!(
            refused_call("StructuredOutput", &tools, None, Some("StructuredOutput")),
            None
        );
        assert!(
            refused_call("Bash", &tools, Some("repo"), None)
                .is_some_and(|r| r.contains("learning review"))
        );
        assert!(
            refused_call("Bash", &[], None, None).is_some_and(|r| r.contains("may make no calls"))
        );
    }
}
