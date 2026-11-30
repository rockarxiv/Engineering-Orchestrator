//! The CLI's bidirectional control protocol, on top of a [`Transport`].
//!
//! Ported from Anthropic's Python SDK, `claude_agent_sdk/_internal/query.py` (MIT,
//! © 2025 Anthropic, PBC), with the request shapes the TypeScript SDK's declarations give for
//! the requests the Python SDK does not send.
//!
//! One background task reads the CLI's stdout and routes each line:
//!
//! - `control_response` resolves the request it answers (matched by `request_id`), as a
//!   success payload or as an error;
//! - `control_request` (a hook callback, a permission prompt, an in-process MCP message) is
//!   answered on a task of its own, so a slow hook never stalls the stream; every request is
//!   answered, with an error response when it cannot be served;
//! - `control_cancel_request` aborts the task answering that request (and no answer is sent,
//!   since the CLI has given up on it);
//! - `keep_alive` is dropped, as the TypeScript SDK drops it;
//! - `session_state_changed` frames update [`QueryFull::session_state`]; those marked
//!   `sdk_host_only` (sent only because the host set `CLAUDE_CODE_SDK_READS_SESSION_STATE`)
//!   are consumed, the rest pass through;
//! - everything else goes to the message channel, unparsed.
//!
//! Writes go straight to the transport, whose stdin has its own lock, so any number of tasks
//! can send user messages and control requests while another reads the stream.

use dashmap::DashMap;
use futures::stream::StreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

use crate::errors::{ClaudeError, Result};
use crate::types::control::{InterruptReceipt, McpServerStatus, ModelInfo};
use crate::types::hooks::{
    HookCallback, HookContext, HookInput, HookMatcher, RawHookCallback, RawHooks,
};
use crate::types::mcp::McpSdkServerConfig;
use crate::types::permissions::{
    CanUseToolCallback, PermissionResult, PermissionUpdate, ToolPermissionContext,
};

use super::transport::Transport;

/// What the message channel carries: a raw message, or an error the transport reported.
pub(crate) type MessageItem = Result<Value>;

/// How long a control request waits for its answer unless told otherwise (the Python SDK's
/// default).
pub(crate) const DEFAULT_CONTROL_TIMEOUT: Duration = Duration::from_secs(60);

/// Each waiter is handed the answer's `response` object (`{"subtype", "request_id", ...}`).
type PendingResponses = DashMap<String, oneshot::Sender<Value>>;

/// A registered hook function: typed, or working on the wire values.
#[derive(Clone)]
enum RegisteredHook {
    Typed(HookCallback),
    Raw(RawHookCallback),
}

/// How a control request this side sent was answered.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlAnswer {
    /// `subtype: "success"`: the answer's `response` payload as the CLI wrote it, if it had one.
    Success(Option<Value>),
    /// `subtype: "error"`: the answer's `error` text as the CLI wrote it.
    Error(String),
}

/// Full Query implementation with bidirectional control protocol
pub struct QueryFull {
    /// Transport for communication - uses &self methods via internal sync
    pub(crate) transport: Arc<dyn Transport>,
    hook_callbacks: Arc<DashMap<String, RegisteredHook>>,
    sdk_mcp_servers: Arc<DashMap<String, McpSdkServerConfig>>,
    can_use_tool: Option<CanUseToolCallback>,
    /// Raw hooks, registered after the typed ones (`ClaudeAgentOptions::raw_hooks`).
    raw_hooks: Option<RawHooks>,
    /// Leave `hooks` out of `initialize` when there are none, rather than send `null`.
    omit_absent_hooks: bool,
    next_callback_id: AtomicU64,
    request_counter: AtomicU64,
    /// Control requests this side sent, waiting for the CLI's answer.
    pending_responses: Arc<PendingResponses>,
    /// Control requests the CLI sent, being answered here (for `control_cancel_request`).
    inflight_requests: Arc<DashMap<String, tokio::task::AbortHandle>>,
    /// Taken by the reader task, so the channel closes when the reader ends.
    message_tx: Mutex<Option<flume::Sender<MessageItem>>>,
    /// Message receiver - cloneable without mutex thanks to flume
    pub(crate) message_rx: flume::Receiver<MessageItem>,
    initialization_result: RwLock<Option<Value>>,
    /// The `initialize` request as sent, for `reinitialize`.
    initialize_request: Mutex<Option<Value>>,
    /// Further `initialize` fields (`agents`, `promptSuggestions`, ...), set by the client.
    initialize_extras: serde_json::Map<String, Value>,
    control_timeout: Duration,
    initialize_timeout: Duration,
    reader_done: Arc<AtomicBool>,
    /// Counts `result` messages routed so far (bumped once more when the output ends).
    results_seen: Arc<watch::Sender<u64>>,
    /// The CLI's latest `session_state_changed` state (`idle`, `running`, ...).
    session_state: Arc<RwLock<Option<String>>>,
}

impl QueryFull {
    /// Create a new Query
    pub fn new(transport: Box<dyn Transport>) -> Self {
        Self::from_arc(Arc::from(transport))
    }

    /// Create a new Query with a pre-existing Arc transport (for testing)
    #[cfg(feature = "testing")]
    pub fn new_with_transport(transport: Arc<dyn Transport>) -> Self {
        Self::from_arc(transport)
    }

    fn from_arc(transport: Arc<dyn Transport>) -> Self {
        let (message_tx, message_rx) = flume::unbounded();
        let (results_seen, _) = watch::channel(0);
        Self {
            transport,
            hook_callbacks: Arc::new(DashMap::new()),
            sdk_mcp_servers: Arc::new(DashMap::new()),
            can_use_tool: None,
            raw_hooks: None,
            omit_absent_hooks: false,
            next_callback_id: AtomicU64::new(0),
            request_counter: AtomicU64::new(0),
            pending_responses: Arc::new(DashMap::new()),
            inflight_requests: Arc::new(DashMap::new()),
            message_tx: Mutex::new(Some(message_tx)),
            message_rx,
            initialization_result: RwLock::new(None),
            initialize_request: Mutex::new(None),
            initialize_extras: serde_json::Map::new(),
            control_timeout: DEFAULT_CONTROL_TIMEOUT,
            initialize_timeout: DEFAULT_CONTROL_TIMEOUT,
            reader_done: Arc::new(AtomicBool::new(false)),
            results_seen: Arc::new(results_seen),
            session_state: Arc::new(RwLock::new(None)),
        }
    }

    /// Set SDK MCP servers
    pub fn set_sdk_mcp_servers(&mut self, servers: HashMap<String, McpSdkServerConfig>) {
        self.sdk_mcp_servers.clear();
        for (name, config) in servers {
            self.sdk_mcp_servers.insert(name, config);
        }
    }

    /// Set the callback that answers the CLI's `can_use_tool` permission prompts.
    pub fn set_can_use_tool(&mut self, callback: Option<CanUseToolCallback>) {
        self.can_use_tool = callback;
    }

    /// Raw hooks to register at `initialize`, after the typed ones, in the order given.
    pub fn set_raw_hooks(&mut self, hooks: Option<RawHooks>) {
        self.raw_hooks = hooks;
    }

    /// When `true`, `initialize` leaves `hooks` out when neither typed nor raw hooks were
    /// given (as the TypeScript SDK does) instead of sending `"hooks": null`.
    pub fn set_omit_absent_hooks(&mut self, omit: bool) {
        self.omit_absent_hooks = omit;
    }

    /// How long each control request waits for its answer.
    pub fn set_control_timeout(&mut self, timeout: Duration) {
        self.control_timeout = timeout;
    }

    /// How long `initialize` waits for its answer (MCP servers may take a while to start).
    pub fn set_initialize_timeout(&mut self, timeout: Duration) {
        self.initialize_timeout = timeout;
    }

    /// Further fields for the `initialize` request. They never replace `subtype` or `hooks`.
    pub fn set_initialize_extras(&mut self, extras: serde_json::Map<String, Value>) {
        self.initialize_extras = extras;
    }

    /// Whether the CLI may send control requests that need an answer from this side:
    /// hooks, in-process MCP servers, or a permission callback. Closing stdin while any of
    /// these are configured makes the CLI's later requests fail with "Stream closed".
    pub fn has_bidirectional_needs(&self) -> bool {
        !self.hook_callbacks.is_empty()
            || !self.sdk_mcp_servers.is_empty()
            || self.can_use_tool.is_some()
    }

    /// Watch the number of `result` messages routed so far.
    pub(crate) fn subscribe_results(&self) -> watch::Receiver<u64> {
        self.results_seen.subscribe()
    }

    /// The state the CLI last reported in a `session_state_changed` frame (`idle`,
    /// `running`, `requires_action`), or `None` if it has reported none.
    pub fn session_state(&self) -> Option<String> {
        self.session_state
            .read()
            .expect("session state lock")
            .clone()
    }

    /// Whether the reader has seen the end of the CLI's output.
    pub fn is_finished(&self) -> bool {
        self.reader_done.load(Ordering::SeqCst)
    }

    /// Initialize with hooks
    ///
    /// Registers each hook function under a fresh callback id and sends the `initialize`
    /// control request. Returns the CLI's answer
    /// (`commands`, `agents`, `models`, `account`, `output_style`, ...).
    pub async fn initialize(
        &self,
        hooks: Option<HashMap<String, Vec<HookMatcher>>>,
    ) -> Result<Value> {
        let any_hooks = hooks.is_some() || self.raw_hooks.is_some();
        let mut hooks_config = serde_json::Map::new();
        for (event, matchers) in hooks.unwrap_or_default() {
            if matchers.is_empty() {
                continue;
            }
            let mut event_matchers = Vec::new();
            for matcher in matchers {
                let callback_ids: Vec<String> = matcher
                    .hooks
                    .into_iter()
                    .map(|callback| self.register_hook(RegisteredHook::Typed(callback)))
                    .collect();
                let mut matcher_json = json!({
                    "matcher": matcher.matcher,
                    "hookCallbackIds": callback_ids,
                });
                if let Some(timeout) = matcher.timeout {
                    matcher_json["timeout"] = json!(timeout);
                }
                event_matchers.push(matcher_json);
            }
            hooks_config.insert(event, Value::Array(event_matchers));
        }
        for (event, matchers) in self.raw_hooks.clone().unwrap_or_default() {
            if matchers.is_empty() {
                continue;
            }
            let mut event_matchers = Vec::new();
            for matcher in matchers {
                let mut matcher_json = serde_json::Map::new();
                if let Some(pattern) = matcher.matcher {
                    matcher_json.insert("matcher".into(), Value::String(pattern));
                }
                let callback_ids: Vec<Value> = matcher
                    .hooks
                    .into_iter()
                    .map(|callback| {
                        Value::String(self.register_hook(RegisteredHook::Raw(callback)))
                    })
                    .collect();
                matcher_json.insert("hookCallbackIds".into(), Value::Array(callback_ids));
                if let Some(timeout) = matcher.timeout {
                    matcher_json.insert("timeout".into(), Value::Number(timeout));
                }
                event_matchers.push(Value::Object(matcher_json));
            }
            match hooks_config.get_mut(&event) {
                Some(Value::Array(existing)) => existing.extend(event_matchers),
                _ => {
                    hooks_config.insert(event, Value::Array(event_matchers));
                }
            }
        }

        let mut request = serde_json::Map::new();
        request.insert("subtype".into(), "initialize".into());
        if !(self.omit_absent_hooks && !any_hooks) {
            request.insert(
                "hooks".into(),
                if hooks_config.is_empty() && !self.omit_absent_hooks {
                    Value::Null
                } else {
                    Value::Object(hooks_config)
                },
            );
        }
        // In-process MCP servers reach the CLI through `--mcp-config` as `{"type": "sdk"}`
        // entries (the transport writes them, as the Python SDK does), so they are not named
        // again here as the TypeScript SDK's `sdkMcpServers`; the CLI does not need both.
        for (key, value) in &self.initialize_extras {
            request.entry(key.clone()).or_insert_with(|| value.clone());
        }
        let request = Value::Object(request);

        *self.initialize_request.lock().expect("initialize lock") = Some(request.clone());
        self.send_initialize(request).await
    }

    /// Register one hook function under the next `hook_<n>` id.
    fn register_hook(&self, hook: RegisteredHook) -> String {
        let callback_id = format!(
            "hook_{}",
            self.next_callback_id.fetch_add(1, Ordering::SeqCst)
        );
        self.hook_callbacks.insert(callback_id.clone(), hook);
        callback_id
    }

    /// Send the `initialize` request again, exactly as first sent, and return the fresh
    /// answer (the TypeScript SDK's `reinitialize`).
    pub async fn reinitialize(&self) -> Result<Value> {
        let request = self
            .initialize_request
            .lock()
            .expect("initialize lock")
            .clone()
            .ok_or_else(|| {
                ClaudeError::ControlProtocol(
                    "reinitialize: this session was never initialized".to_string(),
                )
            })?;
        self.send_initialize(request).await
    }

    async fn send_initialize(&self, request: Value) -> Result<Value> {
        let response = self
            .send_control_request_with_timeout(request, self.initialize_timeout)
            .await?;
        *self.initialization_result.write().expect("init lock") = Some(response.clone());
        Ok(response)
    }

    /// Start reading messages in background
    ///
    /// Returns a receiver that signals when the background task completes.
    /// The caller should store this and await it during disconnect.
    pub async fn start(&self) -> Result<oneshot::Receiver<()>> {
        let message_tx = self
            .message_tx
            .lock()
            .expect("message_tx lock")
            .take()
            .ok_or_else(|| ClaudeError::ControlProtocol("Query already started".to_string()))?;

        let router = Router {
            transport: Arc::clone(&self.transport),
            hook_callbacks: Arc::clone(&self.hook_callbacks),
            sdk_mcp_servers: Arc::clone(&self.sdk_mcp_servers),
            can_use_tool: self.can_use_tool.clone(),
            pending_responses: Arc::clone(&self.pending_responses),
            inflight_requests: Arc::clone(&self.inflight_requests),
            results_seen: Arc::clone(&self.results_seen),
            session_state: Arc::clone(&self.session_state),
        };
        let reader_done = Arc::clone(&self.reader_done);

        let (ready_tx, ready_rx) = oneshot::channel();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();

        tokio::spawn(async move {
            let transport = Arc::clone(&router.transport);
            {
                let mut stream = transport.read_messages();
                let _ = ready_tx.send(());

                while let Some(item) = stream.next().await {
                    match item {
                        Ok(message) => router.route(message, &message_tx),
                        // A line the transport could not read (bad JSON, say) is reported to
                        // the consumer; the transport decides whether the stream goes on.
                        Err(e) => {
                            let _ = message_tx.send(Err(e));
                        }
                    }
                }
            }

            // The CLI's output has ended: nothing will answer the requests still waiting,
            // so wake them now rather than leaving them to their timeout.
            reader_done.store(true, Ordering::SeqCst);
            router.pending_responses.clear();
            // Wake anything waiting for a result: none will come now.
            router
                .results_seen
                .send_modify(|count| *count = count.saturating_add(1));
            drop(message_tx);
            let _ = shutdown_tx.send(());
        });

        ready_rx
            .await
            .map_err(|_| ClaudeError::Transport("Background task failed to start".to_string()))?;

        Ok(shutdown_rx)
    }

    /// Send a control request and wait for its answer, with the default timeout.
    ///
    /// `request` is the inner request object (`{"subtype": ..., ...}`). Returns the answer's
    /// `response` payload (`{}` when the CLI only acknowledged it); an error response from
    /// the CLI, a timeout, or the CLI going away first is an error.
    pub async fn send_control_request(&self, request: Value) -> Result<Value> {
        self.send_control_request_with_timeout(request, self.control_timeout)
            .await
    }

    /// [`send_control_request`](Self::send_control_request) with an explicit timeout.
    pub async fn send_control_request_with_timeout(
        &self,
        request: Value,
        timeout: Duration,
    ) -> Result<Value> {
        let subtype = request
            .get("subtype")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        match self.send_control_request_raw(request, timeout).await? {
            ControlAnswer::Success(Some(payload)) if payload.is_object() => Ok(payload),
            ControlAnswer::Success(_) => Ok(json!({})),
            ControlAnswer::Error(message) => Err(ClaudeError::ControlProtocol(format!(
                "control request `{subtype}` failed: {message}"
            ))),
        }
    }

    /// Send a control request and return the CLI's answer as it wrote it: the success payload
    /// unchanged (absent or not an object included), or the error text unchanged. A timeout,
    /// or the CLI's output ending first, is still an `Err`.
    pub async fn send_control_request_raw(
        &self,
        request: Value,
        timeout: Duration,
    ) -> Result<ControlAnswer> {
        self.write_control_request(request, timeout)
            .await?
            .answer()
            .await
    }

    /// Write a control request now and return what waits for its answer, so a caller can go on
    /// writing (user messages, more requests) in order while the answer is outstanding.
    pub async fn write_control_request(
        &self,
        request: Value,
        timeout: Duration,
    ) -> Result<PendingControl> {
        let subtype = request
            .get("subtype")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let request_id = format!(
            "req_{}_{}",
            self.request_counter.fetch_add(1, Ordering::SeqCst) + 1,
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );

        let (tx, rx) = oneshot::channel();
        self.pending_responses.insert(request_id.clone(), tx);
        if self.reader_done.load(Ordering::SeqCst) {
            self.pending_responses.remove(&request_id);
            return Err(closed_before_answer(&subtype));
        }

        // Keys in the TypeScript SDK's order (it matters only where serde_json keeps order).
        let control_request = json!({
            "request_id": request_id,
            "type": "control_request",
            "request": request,
        });
        if let Err(e) = self.transport.write(&control_request.to_string()).await {
            self.pending_responses.remove(&request_id);
            return Err(e);
        }
        Ok(PendingControl {
            subtype,
            request_id,
            rx,
            timeout,
            pending: Arc::clone(&self.pending_responses),
        })
    }

    /// How long control requests wait for their answer (`set_control_timeout`).
    pub fn control_timeout(&self) -> Duration {
        self.control_timeout
    }

    /// Receive messages
    #[allow(dead_code)]
    pub async fn receive_messages(&self) -> Vec<Value> {
        let mut messages = Vec::new();
        let rx = self.message_rx.clone();
        while let Ok(Ok(message)) = rx.recv_async().await {
            messages.push(message);
        }
        messages
    }

    // ---------------------------------------------------------------------------------
    // Requests to the CLI (the TypeScript SDK's `Query` methods)
    // ---------------------------------------------------------------------------------

    /// Send interrupt signal to Claude
    pub async fn interrupt(&self) -> Result<()> {
        self.interrupt_with_receipt(false).await.map(|_| ())
    }

    /// Interrupt the running turn and return the CLI's receipt: the queued user messages
    /// that will still run (`None` from a CLI older than `interrupt_receipt_v1`). With
    /// `cancel_queued`, the queued messages are cancelled too.
    pub async fn interrupt_with_receipt(
        &self,
        cancel_queued: bool,
    ) -> Result<Option<InterruptReceipt>> {
        let mut request = json!({"subtype": "interrupt"});
        if cancel_queued {
            request["cancel_queued"] = json!(true);
        }
        let response = self.send_control_request(request).await?;
        if !response.get("still_queued").is_some_and(Value::is_array) {
            return Ok(None);
        }
        Ok(serde_json::from_value(response).ok())
    }

    /// Change permission mode dynamically
    pub async fn set_permission_mode(
        &self,
        mode: crate::types::config::PermissionMode,
    ) -> Result<()> {
        let mode = serde_json::to_value(mode).map_err(|e| {
            ClaudeError::InvalidConfig(format!("Cannot serialize permission mode: {e}"))
        })?;
        self.send_control_request(json!({"subtype": "set_permission_mode", "mode": mode}))
            .await?;
        Ok(())
    }

    /// Change the permission mode by its wire name (`"dontAsk"`, `"auto"`, ... included).
    pub async fn set_permission_mode_str(&self, mode: &str) -> Result<()> {
        self.send_control_request(json!({"subtype": "set_permission_mode", "mode": mode}))
            .await?;
        Ok(())
    }

    /// Change AI model dynamically
    pub async fn set_model(&self, model: Option<&str>) -> Result<()> {
        self.send_control_request(json!({"subtype": "set_model", "model": model}))
            .await?;
        Ok(())
    }

    /// Set (or clear, with `None`) the thinking-token limit. `thinking_display`: `None`
    /// leaves the display mode alone, `Some(None)` clears its override, `Some(Some(mode))`
    /// sets it (`summarized`, `omitted`, `highlights`).
    pub async fn set_max_thinking_tokens(
        &self,
        max_thinking_tokens: Option<u64>,
        thinking_display: Option<Option<&str>>,
    ) -> Result<()> {
        let mut request = json!({
            "subtype": "set_max_thinking_tokens",
            "max_thinking_tokens": max_thinking_tokens,
        });
        if let Some(display) = thinking_display {
            request["thinking_display"] = json!(display);
        }
        self.send_control_request(request).await?;
        Ok(())
    }

    /// The status of every configured MCP server (`mcp_status`, read from `mcpServers`).
    pub async fn mcp_server_status(&self) -> Result<Vec<McpServerStatus>> {
        let response = self
            .send_control_request(json!({"subtype": "mcp_status"}))
            .await?;
        let servers = response
            .get("mcpServers")
            .cloned()
            .unwrap_or_else(|| json!([]));
        serde_json::from_value(servers)
            .map_err(|e| ClaudeError::ControlProtocol(format!("Unexpected mcp_status answer: {e}")))
    }

    /// The models this session can use. Like the TypeScript SDK, this reads `models` from
    /// the `initialize` answer rather than sending a request.
    pub fn supported_models(&self) -> Result<Vec<ModelInfo>> {
        let models = self.initialization_field("models")?;
        if models.is_null() {
            return Ok(Vec::new());
        }
        serde_json::from_value(models)
            .map_err(|e| ClaudeError::ControlProtocol(format!("Unexpected models list: {e}")))
    }

    /// The slash commands and skills this session has (`commands` from `initialize`).
    pub fn supported_commands(&self) -> Result<Vec<Value>> {
        Ok(as_array(self.initialization_field("commands")?))
    }

    /// The subagents this session has (`agents` from `initialize`).
    pub fn supported_agents(&self) -> Result<Vec<Value>> {
        Ok(as_array(self.initialization_field("agents")?))
    }

    /// The signed-in account (`account` from `initialize`).
    pub fn account_info(&self) -> Result<Value> {
        self.initialization_field("account")
    }

    fn initialization_field(&self, field: &str) -> Result<Value> {
        let guard = self.initialization_result.read().expect("init lock");
        let init = guard.as_ref().ok_or_else(|| {
            ClaudeError::ControlProtocol(
                "The session has not been initialized (no initialize answer yet)".to_string(),
            )
        })?;
        Ok(init.get(field).cloned().unwrap_or(Value::Null))
    }

    /// A breakdown of the context window's usage (`get_context_usage`); `detail` is
    /// `"summary"` or `"full"`.
    pub async fn get_context_usage(&self, detail: Option<&str>) -> Result<Value> {
        let mut request = json!({"subtype": "get_context_usage"});
        if let Some(detail) = detail {
            request["detail"] = json!(detail);
        }
        self.send_control_request(request).await
    }

    /// Rewind tracked files to their state at a specific user message.
    ///
    /// Requires:
    /// - `enable_file_checkpointing=true` to track file changes
    /// - `extra_args={"replay-user-messages": None}` to receive UserMessage
    ///   objects with `uuid` in the response stream
    pub async fn rewind_files(&self, user_message_id: &str) -> Result<()> {
        self.rewind_files_with(user_message_id, None)
            .await
            .map(|_| ())
    }

    /// Rewind (or, with `dry_run`, preview rewinding) files, returning the CLI's answer
    /// (`canRewind`, file change statistics).
    pub async fn rewind_files_with(
        &self,
        user_message_id: &str,
        dry_run: Option<bool>,
    ) -> Result<Value> {
        let mut request = json!({
            "subtype": "rewind_files",
            "user_message_id": user_message_id,
        });
        if let Some(dry_run) = dry_run {
            request["dry_run"] = json!(dry_run);
        }
        self.send_control_request(request).await
    }

    /// Reconnect an MCP server by name.
    pub async fn reconnect_mcp_server(&self, server_name: &str) -> Result<()> {
        self.send_control_request(json!({"subtype": "mcp_reconnect", "serverName": server_name}))
            .await?;
        Ok(())
    }

    /// Enable or disable an MCP server by name.
    pub async fn toggle_mcp_server(&self, server_name: &str, enabled: bool) -> Result<()> {
        self.send_control_request(json!({
            "subtype": "mcp_toggle",
            "serverName": server_name,
            "enabled": enabled,
        }))
        .await?;
        Ok(())
    }

    /// Stop a background task by the `task_id` its task events carry.
    pub async fn stop_task(&self, task_id: &str) -> Result<()> {
        self.send_control_request(json!({"subtype": "stop_task", "task_id": task_id}))
            .await?;
        Ok(())
    }

    /// Move running foreground work (or the one tool call named) to the background.
    /// Returns whether anything was backgrounded.
    pub async fn background_tasks(&self, tool_use_id: Option<&str>) -> Result<bool> {
        let mut request = json!({"subtype": "background_tasks"});
        if let Some(id) = tool_use_id {
            request["tool_use_id"] = json!(id);
        }
        let response = self.send_control_request(request).await?;
        Ok(response
            .get("backgrounded")
            .and_then(Value::as_bool)
            .unwrap_or(true))
    }

    /// Merge settings into the session's flag-settings layer (`apply_flag_settings`).
    pub async fn apply_flag_settings(&self, settings: Value) -> Result<()> {
        self.send_control_request(json!({"subtype": "apply_flag_settings", "settings": settings}))
            .await?;
        Ok(())
    }

    /// Cancel a queued user message by the UUID it was sent with. Returns whether it was
    /// cancelled before it ran.
    pub async fn cancel_async_message(&self, message_uuid: &str) -> Result<bool> {
        let response = self
            .send_control_request(json!({
                "subtype": "cancel_async_message",
                "message_uuid": message_uuid,
            }))
            .await?;
        Ok(response
            .get("cancelled")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    /// Seed the CLI's record of a file read (`seed_read_state`).
    pub async fn seed_read_state(&self, path: &str, mtime_ms: u64) -> Result<()> {
        self.send_control_request(json!({
            "subtype": "seed_read_state",
            "path": path,
            "mtime": mtime_ms,
        }))
        .await?;
        Ok(())
    }

    /// Get server initialization info
    ///
    /// Returns the initialization result that was obtained during connect().
    /// This includes information about available commands, output styles, and server capabilities.
    pub fn get_initialization_result(&self) -> Option<Value> {
        self.initialization_result
            .read()
            .expect("init lock")
            .clone()
    }
}

/// A control request already written, waiting for the CLI's answer.
pub struct PendingControl {
    subtype: String,
    request_id: String,
    rx: oneshot::Receiver<Value>,
    timeout: Duration,
    pending: Arc<PendingResponses>,
}

impl std::fmt::Debug for PendingControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingControl")
            .field("subtype", &self.subtype)
            .field("request_id", &self.request_id)
            .finish_non_exhaustive()
    }
}

impl PendingControl {
    /// The CLI's answer, as it wrote it (see [`ControlAnswer`]). A timeout, or the CLI's
    /// output ending first, is an `Err`.
    pub async fn answer(self) -> Result<ControlAnswer> {
        let PendingControl {
            subtype,
            request_id,
            rx,
            timeout,
            pending,
        } = self;
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(response)) => {
                if response.get("subtype").and_then(Value::as_str) == Some("error") {
                    Ok(ControlAnswer::Error(
                        response
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("Unknown error")
                            .to_string(),
                    ))
                } else {
                    Ok(ControlAnswer::Success(response.get("response").cloned()))
                }
            }
            Ok(Err(_)) => Err(closed_before_answer(&subtype)),
            Err(_) => {
                pending.remove(&request_id);
                Err(ClaudeError::ControlProtocol(format!(
                    "Control request timeout: {subtype} (no answer within {timeout:?})"
                )))
            }
        }
    }
}

fn closed_before_answer(subtype: &str) -> ClaudeError {
    ClaudeError::ControlProtocol(format!(
        "The CLI's output ended before it answered control request `{subtype}`"
    ))
}

fn as_array(value: Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items,
        _ => Vec::new(),
    }
}

/// The reader task's share of the query state.
#[derive(Clone)]
struct Router {
    transport: Arc<dyn Transport>,
    hook_callbacks: Arc<DashMap<String, RegisteredHook>>,
    sdk_mcp_servers: Arc<DashMap<String, McpSdkServerConfig>>,
    can_use_tool: Option<CanUseToolCallback>,
    pending_responses: Arc<PendingResponses>,
    inflight_requests: Arc<DashMap<String, tokio::task::AbortHandle>>,
    results_seen: Arc<watch::Sender<u64>>,
    session_state: Arc<RwLock<Option<String>>>,
}

impl Router {
    fn route(&self, message: Value, message_tx: &flume::Sender<MessageItem>) {
        match message.get("type").and_then(Value::as_str) {
            Some("control_response") => self.resolve_response(&message),
            Some("control_request") => self.answer_request(message),
            Some("control_cancel_request") => {
                if let Some(id) = message.get("request_id").and_then(Value::as_str)
                    && let Some((_, handle)) = self.inflight_requests.remove(id)
                {
                    handle.abort();
                }
            }
            Some("keep_alive") => {}
            Some("system")
                if message.get("subtype").and_then(Value::as_str)
                    == Some("session_state_changed") =>
            {
                if let Some(state) = message.get("state").and_then(Value::as_str) {
                    *self.session_state.write().expect("session state lock") =
                        Some(state.to_string());
                }
                // Frames the CLI sends only because the host asked for them
                // (`CLAUDE_CODE_SDK_READS_SESSION_STATE`) are the SDK's, not the caller's:
                // consumed here, as both official SDKs do. Unmarked ones pass through.
                if message.get("sdk_host_only").and_then(Value::as_bool) != Some(true) {
                    let _ = message_tx.send(Ok(message));
                }
            }
            message_type => {
                let is_result = message_type == Some("result");
                let _ = message_tx.send(Ok(message));
                if is_result {
                    self.results_seen.send_modify(|count| *count += 1);
                }
            }
        }
    }

    fn resolve_response(&self, message: &Value) {
        let Some(response) = message.get("response") else {
            return;
        };
        let Some(request_id) = response.get("request_id").and_then(Value::as_str) else {
            return;
        };
        let Some((_, waiter)) = self.pending_responses.remove(request_id) else {
            return;
        };
        let _ = waiter.send(response.clone());
    }

    fn answer_request(&self, message: Value) {
        let Some(request_id) = message
            .get("request_id")
            .and_then(Value::as_str)
            .map(String::from)
        else {
            tracing::warn!("control_request without a request_id cannot be answered");
            return;
        };
        let request = message.get("request").cloned().unwrap_or(Value::Null);
        let router = self.clone();
        let id = request_id.clone();

        // The task waits until its abort handle is registered, so it cannot finish (and
        // deregister) before it is registered.
        let (registered_tx, registered_rx) = oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            let _ = registered_rx.await;
            let outcome = router.handle_control_request(&request).await;
            let response = match outcome {
                Ok(payload) => json!({
                    "type": "control_response",
                    "response": {"subtype": "success", "request_id": id, "response": payload},
                }),
                Err(e) => json!({
                    "type": "control_response",
                    "response": {"subtype": "error", "request_id": id, "error": e.to_string()},
                }),
            };
            router.inflight_requests.remove(&id);
            if let Err(e) = router.transport.write(&response.to_string()).await {
                tracing::warn!("Could not answer control request {id}: {e}");
            }
        });
        self.inflight_requests
            .insert(request_id, handle.abort_handle());
        let _ = registered_tx.send(());
    }

    async fn handle_control_request(&self, request: &Value) -> Result<Value> {
        let subtype = request
            .get("subtype")
            .and_then(Value::as_str)
            .ok_or_else(|| ClaudeError::ControlProtocol("Missing subtype".to_string()))?;

        match subtype {
            "hook_callback" => self.hook_callback(request).await,
            "can_use_tool" => self.can_use_tool(request).await,
            "mcp_message" => self.mcp_message(request).await,
            other => Err(ClaudeError::ControlProtocol(format!(
                "Unsupported control request subtype: {other}"
            ))),
        }
    }

    async fn hook_callback(&self, request: &Value) -> Result<Value> {
        let callback_id = request
            .get("callback_id")
            .and_then(Value::as_str)
            .ok_or_else(|| ClaudeError::ControlProtocol("Missing callback_id".to_string()))?;
        let callback = self
            .hook_callbacks
            .get(callback_id)
            .map(|entry| entry.value().clone())
            .ok_or_else(|| {
                ClaudeError::ControlProtocol(format!(
                    "No hook callback found for ID: {callback_id}"
                ))
            })?;

        let raw_input = request.get("input").cloned().unwrap_or_else(|| json!({}));
        let tool_use_id = request
            .get("tool_use_id")
            .and_then(Value::as_str)
            .map(String::from);

        match callback {
            RegisteredHook::Raw(callback) => callback(raw_input, tool_use_id)
                .await
                // `Other` displays as the message alone, so the answer's `error` is the text.
                .map_err(|message| ClaudeError::Other(anyhow::anyhow!(message))),
            RegisteredHook::Typed(callback) => {
                let input = serde_json::from_value::<HookInput>(raw_input.clone())
                    .unwrap_or(HookInput::Other(raw_input));
                let output = callback(input, tool_use_id, HookContext::default()).await;
                serde_json::to_value(&output).map_err(|e| {
                    ClaudeError::ControlProtocol(format!("Failed to serialize hook output: {e}"))
                })
            }
        }
    }

    async fn can_use_tool(&self, request: &Value) -> Result<Value> {
        let callback = self.can_use_tool.clone().ok_or_else(|| {
            ClaudeError::ControlProtocol("canUseTool callback is not provided".to_string())
        })?;
        let tool_name = request
            .get("tool_name")
            .and_then(Value::as_str)
            .ok_or_else(|| ClaudeError::ControlProtocol("Missing tool_name".to_string()))?
            .to_string();
        let original_input = request.get("input").cloned().unwrap_or_else(|| json!({}));
        let text = |key: &str| request.get(key).and_then(Value::as_str).map(String::from);
        let suggestions = request
            .get("permission_suggestions")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|s| serde_json::from_value::<PermissionUpdate>(s.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        let context = ToolPermissionContext {
            signal: None,
            suggestions,
            tool_use_id: text("tool_use_id"),
            agent_id: text("agent_id"),
            blocked_path: text("blocked_path"),
            decision_reason: text("decision_reason"),
            title: text("title"),
            display_name: text("display_name"),
            description: text("description"),
            raw_request: request.clone(),
        };

        Ok(
            match callback(tool_name, original_input.clone(), context).await {
                PermissionResult::Allow(allow) => {
                    let mut answer = json!({
                        "behavior": "allow",
                        "updatedInput": allow.updated_input.unwrap_or(original_input),
                    });
                    if let Some(updates) = allow.updated_permissions {
                        answer["updatedPermissions"] =
                            serde_json::to_value(updates).map_err(|e| {
                                ClaudeError::ControlProtocol(format!(
                                    "Failed to serialize permission updates: {e}"
                                ))
                            })?;
                    }
                    answer
                }
                PermissionResult::Deny(deny) => {
                    let mut answer = json!({"behavior": "deny", "message": deny.message});
                    if deny.interrupt {
                        answer["interrupt"] = json!(true);
                    }
                    answer
                }
            },
        )
    }

    async fn mcp_message(&self, request: &Value) -> Result<Value> {
        let server_name = request
            .get("server_name")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ClaudeError::ControlProtocol("Missing server_name for mcp_message".to_string())
            })?;
        let message = request.get("message").cloned().ok_or_else(|| {
            ClaudeError::ControlProtocol("Missing message for mcp_message".to_string())
        })?;
        let id = message.get("id").cloned();
        let is_notification = id.is_none();

        let server = self
            .sdk_mcp_servers
            .get(server_name)
            .map(|entry| entry.value().clone());
        let reply = match server {
            None => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": format!("Server '{server_name}' not found")},
            }),
            Some(server) => match server.instance.handle_message(message).await {
                Ok(Value::Null) => json!({"jsonrpc": "2.0", "result": {}}),
                Ok(reply) => reply,
                // A notification gets no JSON-RPC reply, but the control request that
                // carried it still expects an acknowledgement.
                Err(_) if is_notification => json!({"jsonrpc": "2.0", "result": {}}),
                Err(e) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32603, "message": e.to_string()},
                }),
            },
        };
        Ok(json!({"mcp_response": reply}))
    }
}
