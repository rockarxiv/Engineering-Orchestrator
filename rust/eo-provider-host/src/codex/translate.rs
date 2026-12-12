//! `TurnTranslator`, `translateItem`, `rateLimitSnapshotOf` and `configArguments`
//! (`providers/codexClient.ts`): the app-server's notifications as the `ThreadEvent`s the
//! adapter reads, and the agent's configuration as `-c` overrides.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::attachments::js_keys;

const HEARTBEAT_EVERY: Duration = Duration::from_millis(5_000);
const COMPACTION_ECHO: Duration = Duration::from_millis(10_000);

const IGNORED_NOTIFICATIONS: &[&str] = &[
    "thread/started",
    "thread/status/changed",
    "thread/name/updated",
    "thread/settings/updated",
    "thread/goal/updated",
    "thread/goal/cleared",
    "thread/queue/changed",
    "thread/environment/connected",
    "thread/environment/disconnected",
    "thread/project/updated",
    "thread/prediction/updated",
    "thread/attachment/updated",
    "thread/archived",
    "thread/unarchived",
    "thread/closed",
    "thread/deleted",
    "thread/reverted",
    "thread/readState/changed",
    "thread/section/changed",
    "thread/search/partial",
    "project/changed",
    "skills/changed",
    "remoteControl/status/changed",
    "account/updated",
    "account/gatewayOAuth/changed",
    "account/login/completed",
    "app/list/updated",
    "mcpServer/oauthLogin/completed",
    "mcpServer/event/stream/notification",
    "model/verification",
    "model/safetyBuffering/updated",
    "modelProvider/authRecoveryStarted",
    "modelProvider/authRecoveryCompleted",
    "turn/diff/updated",
    "turn/moderationMetadata",
    "item/plan/delta",
    "item/reasoning/textDelta",
    "item/commandExecution/outputDelta",
    "item/commandExecution/terminalInteraction",
    "item/fileChange/outputDelta",
    "item/fileChange/patchUpdated",
    "item/mcpToolCall/progress",
    "item/autoApprovalReview/started",
    "item/autoApprovalReview/completed",
    "autoApprovalReview/strictReviewRequired",
    "rawResponseItem/completed",
    "rawResponse/completed",
    "serverRequest/resolved",
    "hook/started",
    "hook/completed",
    "command/exec/outputDelta",
    "process/outputDelta",
    "process/exited",
    "fs/changed",
    "fuzzyFileSearch/sessionUpdated",
    "fuzzyFileSearch/sessionCompleted",
    "externalAgentConfig/import/progress",
    "externalAgentConfig/import/completed",
    "windowsSandbox/setupCompleted",
    "windows/worldWritableWarning",
    "deprecationNotice",
];

const WORKING_NOTIFICATIONS: &[&str] = &[
    "item/commandExecution/outputDelta",
    "item/commandExecution/terminalInteraction",
    "item/fileChange/outputDelta",
    "item/fileChange/patchUpdated",
    "item/mcpToolCall/progress",
    "item/reasoning/textDelta",
    "item/plan/delta",
];

const IGNORED_ITEMS: &[&str] = &[
    "userMessage",
    "hookPrompt",
    "contextCompaction",
    "imageView",
    "enteredReviewMode",
    "exitedReviewMode",
    "sleep",
];

/// A token count, as `count` reads one.
fn count(value: Option<&Value>) -> f64 {
    value
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .unwrap_or(0.0)
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Usage {
    pub input: f64,
    pub cached: f64,
    pub cache_write: f64,
    pub output: f64,
    pub reasoning: f64,
}

fn num(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9.0e15 {
        #[allow(clippy::cast_possible_truncation)]
        return json!(f as i64);
    }
    serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)
}

impl Usage {
    fn of(breakdown: Option<&Value>) -> Self {
        let field = |k: &str| count(breakdown.and_then(|b| b.get(k)));
        Self {
            input: field("inputTokens"),
            cached: field("cachedInputTokens"),
            cache_write: field("cacheWriteInputTokens"),
            output: field("outputTokens"),
            reasoning: field("reasoningOutputTokens"),
        }
    }

    fn less(self, start: Self) -> Self {
        Self {
            input: (self.input - start.input).max(0.0),
            cached: (self.cached - start.cached).max(0.0),
            cache_write: (self.cache_write - start.cache_write).max(0.0),
            output: (self.output - start.output).max(0.0),
            reasoning: (self.reasoning - start.reasoning).max(0.0),
        }
    }

    pub fn to_json(self) -> Value {
        json!({ "input_tokens": num(self.input), "cached_input_tokens": num(self.cached), "cache_write_input_tokens": num(self.cache_write), "output_tokens": num(self.output), "reasoning_output_tokens": num(self.reasoning) })
    }
}

fn string_or(value: Option<&Value>) -> String {
    value.and_then(Value::as_str).unwrap_or("").to_string()
}

/// `translateItem`: one app-server item as the adapter's, or ignored, or not known (`None`).
pub enum Item {
    Known(Value),
    Ignored,
    Unknown,
}

pub fn translate_item(value: Option<&Value>) -> Item {
    let Some(item) = value.and_then(Value::as_object) else {
        return Item::Unknown;
    };
    let id = string_or(item.get("id"));
    let status = |completed: &str| match item.get("status").and_then(Value::as_str) {
        Some("completed") => completed.to_string(),
        Some("inProgress") if completed == "completed" => "in_progress".to_string(),
        _ => "failed".to_string(),
    };
    match item.get("type").and_then(Value::as_str) {
        Some("agentMessage") => Item::Known(
            json!({ "id": id, "type": "agent_message", "text": string_or(item.get("text")) }),
        ),
        Some("reasoning") => {
            let strings = |k: &str| {
                item.get(k)
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            let summary = strings("summary");
            let text = if summary.is_empty() {
                strings("content")
            } else {
                summary
            }
            .join("\n");
            if text.is_empty() {
                Item::Ignored
            } else {
                Item::Known(json!({ "id": id, "type": "reasoning", "text": text }))
            }
        }
        Some("commandExecution") => {
            let mut out = Map::new();
            out.insert("id".into(), json!(id));
            out.insert("type".into(), json!("command_execution"));
            out.insert("command".into(), json!(string_or(item.get("command"))));
            out.insert(
                "aggregated_output".into(),
                json!(string_or(item.get("aggregatedOutput"))),
            );
            if let Some(code) = item.get("exitCode").filter(|c| c.is_number()) {
                out.insert("exit_code".into(), code.clone());
            }
            out.insert("status".into(), json!(status("completed")));
            Item::Known(Value::Object(out))
        }
        Some("fileChange") => {
            let changes: Vec<Value> = item
                .get("changes")
                .and_then(Value::as_array)
                .map(|changes| {
                    changes
                        .iter()
                        .filter_map(|change| {
                            let path = change.get("path")?.as_str()?;
                            let kind = change
                                .get("kind")
                                .and_then(|k| k.get("type"))
                                .and_then(Value::as_str)
                                .filter(|k| matches!(*k, "add" | "delete"))
                                .unwrap_or("update");
                            Some(json!({ "path": path, "kind": kind }))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let done = if item.get("status").and_then(Value::as_str) == Some("completed") {
                "completed"
            } else {
                "failed"
            };
            Item::Known(
                json!({ "id": id, "type": "file_change", "changes": changes, "status": done }),
            )
        }
        Some("mcpToolCall") => {
            let mut out = Map::new();
            out.insert("id".into(), json!(id));
            out.insert("type".into(), json!("mcp_tool_call"));
            out.insert("server".into(), json!(string_or(item.get("server"))));
            out.insert("tool".into(), json!(string_or(item.get("tool"))));
            if let Some(arguments) = item.get("arguments") {
                out.insert("arguments".into(), arguments.clone());
            }
            if let Some(result) = item.get("result").filter(|r| r.is_object()) {
                let mut r = Map::new();
                r.insert(
                    "content".into(),
                    result
                        .get("content")
                        .filter(|c| c.is_array())
                        .cloned()
                        .unwrap_or_else(|| json!([])),
                );
                r.insert(
                    "structured_content".into(),
                    result
                        .get("structuredContent")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                if let Some(meta) = result.get("_meta").filter(|m| !m.is_null()) {
                    r.insert("_meta".into(), meta.clone());
                }
                out.insert("result".into(), Value::Object(r));
            }
            if let Some(error) = item.get("error").filter(|e| e.is_object()) {
                out.insert(
                    "error".into(),
                    json!({ "message": string_or(error.get("message")) }),
                );
            }
            out.insert("status".into(), json!(status("completed")));
            Item::Known(Value::Object(out))
        }
        Some("webSearch") => Item::Known(
            json!({ "id": id, "type": "web_search", "query": string_or(item.get("query")) }),
        ),
        Some(kind) if IGNORED_ITEMS.contains(&kind) => Item::Ignored,
        _ => Item::Unknown,
    }
}

fn window_of(value: Option<&Value>) -> Option<Value> {
    let window = value?.as_object()?;
    let used = window
        .get("usedPercent")?
        .as_f64()
        .filter(|n| n.is_finite())?;
    let _ = used;
    Some(json!({
        "usedPercent": window["usedPercent"],
        "windowDurationMins": window.get("windowDurationMins").filter(|v| v.is_number()).cloned().unwrap_or(Value::Null),
        "resetsAt": window.get("resetsAt").filter(|v| v.is_number()).cloned().unwrap_or(Value::Null),
    }))
}

/// `rateLimitSnapshotOf`.
pub fn rate_limit_snapshot_of(value: Option<&Value>) -> Option<Value> {
    let snapshot = value?.as_object()?;
    let primary = window_of(snapshot.get("primary"));
    let secondary = window_of(snapshot.get("secondary"));
    let individual = snapshot.get("individualLimit").and_then(Value::as_object).and_then(|l| {
        l.get("remainingPercent").and_then(Value::as_f64).filter(|n| n.is_finite())?;
        Some(json!({ "remainingPercent": l["remainingPercent"], "resetsAt": l.get("resetsAt").filter(|v| v.is_number()).cloned().unwrap_or(Value::Null) }))
    });
    if primary.is_none() && secondary.is_none() && individual.is_none() {
        return None;
    }
    let mut out = Map::new();
    out.insert(
        "limitId".into(),
        snapshot
            .get("limitId")
            .filter(|v| v.is_string())
            .cloned()
            .unwrap_or(Value::Null),
    );
    out.insert(
        "limitName".into(),
        snapshot
            .get("limitName")
            .filter(|v| v.is_string())
            .cloned()
            .unwrap_or(Value::Null),
    );
    out.insert("primary".into(), primary.unwrap_or(Value::Null));
    out.insert("secondary".into(), secondary.unwrap_or(Value::Null));
    if let Some(individual) = individual {
        out.insert("individualLimit".into(), individual);
    }
    if let Some(reached) = snapshot
        .get("spendControlReached")
        .filter(|v| v.is_boolean())
    {
        out.insert("spendControlReached".into(), reached.clone());
    }
    Some(Value::Object(out))
}

fn error_info(value: Option<&Value>) -> Option<Value> {
    value.filter(|v| !v.is_null()).cloned()
}

pub struct Translation {
    pub events: Vec<Value>,
    pub recognised: bool,
    pub done: bool,
}

fn t(events: Vec<Value>) -> Translation {
    Translation {
        events,
        recognised: true,
        done: false,
    }
}

pub struct TurnTranslator {
    thread_id: String,
    turn_id: String,
    configured: Vec<String>,
    model: Option<String>,
    baseline: Option<Usage>,
    total: Option<Usage>,
    last_request: Option<Usage>,
    plan: Option<Vec<Value>>,
    warnings: u64,
    last_heartbeat: Option<Instant>,
    compaction_items: Vec<String>,
    last_compaction: HashMap<&'static str, Option<Instant>>,
    last_reading: Option<String>,
    startups: Vec<(String, Value)>,
    startups_reported: bool,
}

impl TurnTranslator {
    pub fn new(
        thread_id: &str,
        turn_id: &str,
        configured: Vec<String>,
        model: Option<String>,
    ) -> Self {
        Self {
            thread_id: thread_id.into(),
            turn_id: turn_id.into(),
            configured,
            model,
            baseline: None,
            total: None,
            last_request: None,
            plan: None,
            warnings: 0,
            last_heartbeat: None,
            compaction_items: Vec::new(),
            last_compaction: HashMap::new(),
            last_reading: None,
            startups: Vec::new(),
            startups_reported: false,
        }
    }

    fn our_turn(&self, id: Option<&Value>) -> bool {
        id.and_then(Value::as_str) == Some(self.turn_id.as_str())
    }

    fn our_thread(&self, id: Option<&Value>) -> bool {
        match id {
            None | Some(Value::Null) => true,
            Some(v) => v.as_str() == Some(self.thread_id.as_str()),
        }
    }

    fn compaction(&mut self, by: &'static str, id: Option<String>) -> Vec<Value> {
        let at = Instant::now();
        if let Some(id) = id {
            if self.compaction_items.contains(&id) {
                return Vec::new();
            }
            self.compaction_items.push(id);
        }
        let other = if by == "item" { "notice" } else { "item" };
        let echo = self
            .last_compaction
            .get(other)
            .copied()
            .flatten()
            .is_some_and(|then| at.duration_since(then) < COMPACTION_ECHO);
        self.last_compaction.insert(by, Some(at));
        if echo {
            self.last_compaction.insert(other, None);
            return Vec::new();
        }
        vec![json!({ "type": "compacted" })]
    }

    fn model_named(&self, event: &mut Map<String, Value>) {
        if let Some(model) = &self.model {
            event.insert("model".into(), json!(model));
        }
    }

    fn turn_usage(&self) -> Usage {
        let start = self.baseline.unwrap_or_default();
        self.total.unwrap_or(start).less(start)
    }

    fn startup_report(&mut self, last: bool) -> Vec<Value> {
        if self.startups_reported || self.startups.is_empty() {
            return Vec::new();
        }
        if !last {
            if self.configured.is_empty() {
                return Vec::new();
            }
            let settled = self.configured.iter().all(|name| {
                let status = self
                    .startups
                    .iter()
                    .find(|(n, _)| n == name)
                    .and_then(|(_, s)| s.get("status"))
                    .and_then(Value::as_str);
                status.is_some_and(|s| s != "starting")
            });
            if !settled {
                return Vec::new();
            }
        }
        self.startups_reported = true;
        vec![
            json!({ "type": "mcp_servers.started", "servers": self.startups.iter().map(|(_, s)| s.clone()).collect::<Vec<_>>() }),
        ]
    }

    fn warning(&mut self, message: &str) -> Value {
        let id = format!("{}-warning-{}", self.turn_id, self.warnings);
        self.warnings += 1;
        json!({ "type": "item.completed", "item": { "id": id, "type": "error", "message": message } })
    }

    pub fn translate(&mut self, method: &str, params: &Value) -> Translation {
        let get = |k: &str| params.get(k);
        match method {
            "turn/started" => t(
                if self.our_turn(params.get("turn").and_then(|turn| turn.get("id"))) {
                    vec![json!({ "type": "turn.started" })]
                } else {
                    Vec::new()
                },
            ),
            "item/reasoning/summaryPartAdded" => {
                if !self.our_turn(get("turnId")) {
                    return t(Vec::new());
                }
                let index = get("summaryIndex").and_then(Value::as_f64).unwrap_or(0.0);
                t(if index > 0.0 {
                    vec![json!({ "type": "item.delta", "stream": "reasoning", "text": "\n" })]
                } else {
                    Vec::new()
                })
            }
            "item/agentMessage/delta" | "item/reasoning/summaryTextDelta" => {
                if !self.our_turn(get("turnId")) {
                    return t(Vec::new());
                }
                let text = get("delta").and_then(Value::as_str).unwrap_or("");
                let stream = if method == "item/agentMessage/delta" {
                    "text"
                } else {
                    "reasoning"
                };
                t(if text.is_empty() {
                    Vec::new()
                } else {
                    vec![json!({ "type": "item.delta", "stream": stream, "text": text })]
                })
            }
            "thread/compacted" => {
                if !self.our_thread(get("threadId")) {
                    return t(Vec::new());
                }
                t(self.compaction("notice", None))
            }
            "item/started" => {
                if !self.our_turn(get("turnId")) {
                    return t(Vec::new());
                }
                match translate_item(get("item")) {
                    Item::Known(item)
                        if matches!(
                            item["type"].as_str(),
                            Some("command_execution" | "mcp_tool_call")
                        ) =>
                    {
                        t(vec![json!({ "type": "item.started", "item": item })])
                    }
                    _ => t(Vec::new()),
                }
            }
            "item/completed" => {
                if !self.our_turn(get("turnId")) {
                    return t(Vec::new());
                }
                let completing = get("item");
                if completing
                    .and_then(|i| i.get("type"))
                    .and_then(Value::as_str)
                    == Some("contextCompaction")
                {
                    let id = completing
                        .and_then(|i| i.get("id"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    return t(self.compaction("item", id));
                }
                match translate_item(completing) {
                    Item::Known(item) => t(vec![json!({ "type": "item.completed", "item": item })]),
                    Item::Ignored => t(Vec::new()),
                    Item::Unknown => Translation {
                        events: Vec::new(),
                        recognised: false,
                        done: false,
                    },
                }
            }
            "thread/tokenUsage/updated" => {
                let reading = get("tokenUsage");
                let total = Usage::of(reading.and_then(|r| r.get("total")));
                let last = reading.and_then(|r| r.get("last"));
                if !self.our_turn(get("turnId")) {
                    if self.our_thread(get("threadId")) {
                        self.baseline = Some(total);
                    }
                    return t(Vec::new());
                }
                if self.baseline.is_none() {
                    self.baseline = Some(match last {
                        None => Usage::default(),
                        Some(last) => total.less(Usage::of(Some(last))),
                    });
                }
                self.total = Some(total);
                if let Some(last) = last {
                    self.last_request = Some(Usage::of(Some(last)));
                }
                let mut event = Map::new();
                event.insert("type".into(), json!("turn.usage"));
                event.insert("usage".into(), self.turn_usage().to_json());
                self.model_named(&mut event);
                t(vec![Value::Object(event)])
            }
            "model/rerouted" => {
                if self.our_turn(get("turnId"))
                    && let Some(model) = get("toModel")
                        .and_then(Value::as_str)
                        .filter(|m| !m.is_empty())
                {
                    self.model = Some(model.into());
                }
                t(Vec::new())
            }
            "turn/plan/updated" => {
                if self.our_turn(get("turnId"))
                    && let Some(plan) = get("plan").and_then(Value::as_array)
                {
                    self.plan = Some(plan.clone());
                }
                t(Vec::new())
            }
            "turn/completed" => self.completed(get("turn")),
            "error" => {
                if !self.our_thread(get("threadId")) {
                    return t(Vec::new());
                }
                let error = get("error");
                let message = error
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("Codex reported an error")
                    .to_string();
                if get("willRetry") == Some(&json!(true)) {
                    return t(vec![json!({ "type": "retrying", "message": message })]);
                }
                let mut event = Map::new();
                event.insert("type".into(), json!("error"));
                event.insert("message".into(), json!(message));
                if let Some(info) = error_info(error.and_then(|e| e.get("codexErrorInfo"))) {
                    event.insert("codex_error_info".into(), info);
                }
                t(vec![Value::Object(event)])
            }
            "account/rateLimits/updated" => {
                let Some(snapshot) = rate_limit_snapshot_of(get("rateLimits")) else {
                    return t(Vec::new());
                };
                let key = snapshot.to_string();
                if self.last_reading.as_deref() == Some(key.as_str()) {
                    return t(Vec::new());
                }
                self.last_reading = Some(key);
                t(vec![
                    json!({ "type": "rate_limits.updated", "rate_limits": snapshot }),
                ])
            }
            "mcpServer/startupStatus/updated" => {
                if !self.our_thread(get("threadId")) {
                    return t(Vec::new());
                }
                let (Some(name), Some(status)) = (
                    get("name").and_then(Value::as_str),
                    get("status").and_then(Value::as_str),
                ) else {
                    return t(Vec::new());
                };
                let mut startup = Map::new();
                startup.insert("name".into(), json!(name));
                startup.insert("status".into(), json!(status));
                if let Some(error) = get("error")
                    .and_then(Value::as_str)
                    .filter(|e| !e.is_empty())
                {
                    startup.insert("error".into(), json!(error));
                }
                match self.startups.iter_mut().find(|(n, _)| n == name) {
                    Some(entry) => entry.1 = Value::Object(startup),
                    None => self.startups.push((name.into(), Value::Object(startup))),
                }
                t(self.startup_report(false))
            }
            "warning" | "guardianWarning" => {
                if !self.our_thread(get("threadId")) {
                    return t(Vec::new());
                }
                let message = get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                t(if message.is_empty() {
                    Vec::new()
                } else {
                    vec![self.warning(&message)]
                })
            }
            "configWarning" => {
                let summary = get("summary").and_then(Value::as_str).unwrap_or("");
                let details = get("details").and_then(Value::as_str).unwrap_or("");
                let message = [summary, details]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join("\n");
                t(if message.is_empty() {
                    Vec::new()
                } else {
                    vec![self.warning(&message)]
                })
            }
            _ => {
                if WORKING_NOTIFICATIONS.contains(&method) && self.our_thread(get("threadId")) {
                    let at = Instant::now();
                    if self
                        .last_heartbeat
                        .is_some_and(|then| at.duration_since(then) < HEARTBEAT_EVERY)
                    {
                        return t(Vec::new());
                    }
                    self.last_heartbeat = Some(at);
                    return t(vec![json!({ "type": "heartbeat" })]);
                }
                if method == "deprecationNotice" {
                    eprintln!(
                        "[codex] app-server deprecation notice: {}",
                        get("summary").and_then(Value::as_str).unwrap_or("")
                    );
                }
                Translation {
                    events: Vec::new(),
                    recognised: IGNORED_NOTIFICATIONS.contains(&method),
                    done: false,
                }
            }
        }
    }

    fn completed(&mut self, turn: Option<&Value>) -> Translation {
        if !self.our_turn(turn.and_then(|t| t.get("id"))) {
            return t(Vec::new());
        }
        let mut events = self.startup_report(true);
        if let Some(plan) = self.plan.as_ref().filter(|p| !p.is_empty()) {
            let items: Vec<Value> = plan
                .iter()
                .map(|step| json!({ "text": crate::text::js_string(step.get("step").unwrap_or(&Value::Null)), "completed": step.get("status").and_then(Value::as_str) == Some("completed") }))
                .collect();
            events.push(json!({ "type": "item.completed", "item": { "id": format!("{}-plan", self.turn_id), "type": "todo_list", "items": items } }));
        }
        let status = turn.and_then(|t| t.get("status"));
        let mut event = Map::new();
        if status.and_then(Value::as_str) == Some("completed") {
            event.insert("type".into(), json!("turn.completed"));
            event.insert("usage".into(), self.turn_usage().to_json());
            self.model_named(&mut event);
            if let Some(last) = self.last_request {
                event.insert("lastRequest".into(), last.to_json());
            }
            event.insert("turnId".into(), json!(self.turn_id));
        } else {
            let error = turn.and_then(|t| t.get("error")).filter(|e| e.is_object());
            let message = match error
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty())
            {
                Some(m) => m.to_string(),
                None => format!(
                    "Codex turn {}",
                    status.map_or_else(
                        || "ended".to_string(),
                        |s| if s.is_null() {
                            "ended".into()
                        } else {
                            crate::text::js_string(s)
                        }
                    )
                ),
            };
            let mut failure = Map::new();
            failure.insert("message".into(), json!(message));
            if let Some(info) = error_info(error.and_then(|e| e.get("codexErrorInfo"))) {
                failure.insert("codex_error_info".into(), info);
            }
            event.insert("type".into(), json!("turn.failed"));
            event.insert("error".into(), Value::Object(failure));
            if self.total.is_some() {
                event.insert("usage".into(), self.turn_usage().to_json());
                self.model_named(&mut event);
            }
        }
        events.push(Value::Object(event));
        Translation {
            events,
            recognised: true,
            done: true,
        }
    }
}

/// `toTomlValue`.
fn toml_value(value: &Value, path: &str) -> Result<String, String> {
    match value {
        Value::String(s) => Ok(Value::String(s.clone()).to_string()),
        Value::Number(n) => Ok(crate::text::js_number(n)),
        Value::Bool(b) => Ok(if *b { "true".into() } else { "false".into() }),
        Value::Array(items) => {
            let parts: Result<Vec<String>, String> = items
                .iter()
                .enumerate()
                .map(|(i, item)| toml_value(item, &format!("{path}[{i}]")))
                .collect();
            Ok(format!("[{}]", parts?.join(", ")))
        }
        Value::Object(object) => {
            let mut parts = Vec::new();
            for key in js_keys(object) {
                if key.is_empty() {
                    return Err("Codex config override keys must be non-empty strings".into());
                }
                let bare = key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
                let name = if bare {
                    key.clone()
                } else {
                    Value::String(key.clone()).to_string()
                };
                parts.push(format!(
                    "{name} = {}",
                    toml_value(&object[key.as_str()], &format!("{path}.{key}"))?
                ));
            }
            Ok(format!("{{{}}}", parts.join(", ")))
        }
        Value::Null => Err(format!(
            "Unsupported Codex config override value at {path}: null"
        )),
    }
}

fn flatten(
    value: &Map<String, Value>,
    prefix: &str,
    overrides: &mut Vec<String>,
) -> Result<(), String> {
    if !prefix.is_empty() && value.is_empty() {
        overrides.push(format!("{prefix}={{}}"));
        return Ok(());
    }
    if value.keys().any(|k| k.contains('.')) {
        if prefix.is_empty() {
            return Err(
                "Codex config override keys at the top level must not contain a dot".into(),
            );
        }
        overrides.push(format!(
            "{prefix}={}",
            toml_value(&Value::Object(value.clone()), prefix)?
        ));
        return Ok(());
    }
    for key in js_keys(value) {
        if key.is_empty() {
            return Err("Codex config override keys must be non-empty strings".into());
        }
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match &value[key.as_str()] {
            Value::Object(child) => flatten(child, &path, overrides)?,
            child => overrides.push(format!("{path}={}", toml_value(child, &path)?)),
        }
    }
    Ok(())
}

/// `configArguments`: the agent's configuration, and the turn's web search, as `-c` pairs.
pub fn config_arguments(
    config: Option<&Map<String, Value>>,
    thread: &Map<String, Value>,
) -> Result<Vec<String>, String> {
    let mut overrides = Vec::new();
    if let Some(config) = config {
        flatten(config, "", &mut overrides)?;
    }
    match thread.get("webSearchEnabled").and_then(Value::as_bool) {
        Some(true) => overrides.push("web_search=\"live\"".into()),
        Some(false) => overrides.push("web_search=\"disabled\"".into()),
        None => {}
    }
    Ok(overrides
        .into_iter()
        .flat_map(|o| ["-c".to_string(), o])
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialises_overrides_as_the_typescript_does() {
        let config: Map<String, Value> = serde_json::from_str(r#"{"model":"gpt-x","mcp_servers":{"eo":{"command":"node","args":["a"],"env":{"A":"1"}}},"features":{},"n":1.5}"#).unwrap_or_default();
        let args = config_arguments(Some(&config), &Map::new()).unwrap_or_default();
        assert_eq!(
            args,
            [
                "-c",
                "model=\"gpt-x\"",
                "-c",
                "mcp_servers.eo.command=\"node\"",
                "-c",
                "mcp_servers.eo.args=[\"a\"]",
                "-c",
                "mcp_servers.eo.env.A=\"1\"",
                "-c",
                "features={}",
                "-c",
                "n=1.5"
            ]
        );
    }

    #[test]
    fn translates_a_turn() {
        let mut translator = TurnTranslator::new("thr", "turn-1", Vec::new(), Some("gpt".into()));
        let started = translator.translate("turn/started", &json!({ "turn": { "id": "turn-1" } }));
        assert_eq!(started.events, vec![json!({ "type": "turn.started" })]);
        let usage = translator.translate("thread/tokenUsage/updated", &json!({ "threadId": "thr", "turnId": "turn-1", "tokenUsage": { "total": { "inputTokens": 100, "outputTokens": 20 }, "last": { "inputTokens": 100, "outputTokens": 20 } } }));
        assert_eq!(usage.events[0]["usage"]["input_tokens"], json!(100));
        let done = translator.translate(
            "turn/completed",
            &json!({ "turn": { "id": "turn-1", "status": "completed" } }),
        );
        assert!(done.done);
        assert_eq!(done.events[0]["type"], "turn.completed");
        assert_eq!(done.events[0]["model"], "gpt");
    }
}
