//! ClaudeClient for bidirectional streaming interactions with hook support
//!
//! A connected [`ClaudeClient`] hands out two independent halves:
//!
//! - a [`ClaudeSender`] (cheap to clone, `Send + Sync + 'static`) that writes user messages,
//!   steering messages and control requests, and
//! - a [`MessageStream`] (`'static`, owns nothing borrowed from the client) that yields what
//!   the CLI sends.
//!
//! so a task can read the stream while others steer the running turn, interrupt it or ask
//! the CLI something. [`ClaudeClient::split`] returns both at once. The older borrowing API
//! (`query`, `receive_response`, ...) is kept and implemented on top of these.

use futures::stream::{Stream, StreamExt};
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::errors::{ClaudeError, Result};
use crate::internal::message_parser::MessageParser;
use crate::internal::query_full::{ControlAnswer, PendingControl};
use crate::internal::query_full::{DEFAULT_CONTROL_TIMEOUT, MessageItem, QueryFull};
use crate::internal::transport::subprocess::QueryPrompt;
use crate::internal::transport::{SubprocessTransport, Transport};
use crate::types::config::{ClaudeAgentOptions, CliDialect, PermissionMode, SystemPrompt};
use crate::types::control::{InterruptReceipt, McpServerStatus, ModelInfo};
use crate::types::efficiency::{build_efficiency_hooks, merge_hooks};
use crate::types::hooks::HookMatcher;
use crate::types::input::UserInput;
use crate::types::mcp::McpSdkServerConfig;
use crate::types::messages::{Message, UserContentBlock};

/// A stream of parsed messages from the CLI that borrows nothing.
pub type MessageStream = Pin<Box<dyn Stream<Item = Result<Message>> + Send + 'static>>;

/// A stream of the CLI's messages as the JSON values it wrote, unparsed, that borrows nothing.
pub type RawMessageStream = Pin<Box<dyn Stream<Item = Result<serde_json::Value>> + Send + 'static>>;

/// The environment variable the Python SDK reads for the `initialize` timeout (milliseconds).
const INITIALIZE_TIMEOUT_ENV: &str = "CLAUDE_CODE_STREAM_CLOSE_TIMEOUT";

/// Client for bidirectional streaming interactions with Claude
///
/// This client provides the same functionality as Python's ClaudeSDKClient,
/// supporting bidirectional communication, streaming responses, and dynamic
/// control over the Claude session.
///
/// # Example
///
/// ```no_run
/// use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions};
/// use futures::StreamExt;
///
/// #[tokio::main]
/// async fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let mut client = ClaudeClient::new(ClaudeAgentOptions::default());
///
///     // Connect to Claude
///     client.connect().await?;
///
///     // Send a query
///     client.query("Hello Claude!").await?;
///
///     // Receive responses as a stream
///     {
///         let mut stream = client.receive_response();
///         while let Some(message) = stream.next().await {
///             println!("Received: {:?}", message?);
///         }
///     }
///
///     // Disconnect
///     client.disconnect().await?;
///     Ok(())
/// }
/// ```
///
/// # Sending while reading
///
/// ```no_run
/// use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions, Message, UserInput};
/// use futures::StreamExt;
///
/// #[tokio::main]
/// async fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let mut client = ClaudeClient::new(ClaudeAgentOptions::default());
///     client.connect().await?;
///     let (sender, mut stream) = client.split()?;
///
///     sender.send(UserInput::text("Refactor the parser")).await?;
///     let steer = sender.clone();
///     tokio::spawn(async move {
///         // Folded into the running turn (priority "next", shouldQuery false).
///         let _ = steer.steer("and keep the public API unchanged").await;
///     });
///
///     while let Some(message) = stream.next().await {
///         if matches!(message?, Message::Result(_)) {
///             break;
///         }
///     }
///     client.disconnect().await?;
///     Ok(())
/// }
/// ```
pub struct ClaudeClient {
    options: ClaudeAgentOptions,
    /// Query state - all internal fields are already synchronized (DashMap, Mutex, Atomic, etc.)
    query: Option<Arc<QueryFull>>,
    /// Shutdown receiver - signals when background task completes
    shutdown_rx: Option<tokio::sync::oneshot::Receiver<()>>,
    connected: bool,
    control_timeout: Duration,
    initialize_timeout: Option<Duration>,
    initialize_extras: serde_json::Map<String, serde_json::Value>,
    /// Custom transport for testing (feature-gated)
    #[cfg(feature = "testing")]
    _custom_transport: Option<Arc<dyn Transport>>,
}

impl ClaudeClient {
    /// Create a new ClaudeClient
    ///
    /// # Arguments
    ///
    /// * `options` - Configuration options for the Claude client
    ///
    /// # Example
    ///
    /// ```no_run
    /// use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions};
    ///
    /// let client = ClaudeClient::new(ClaudeAgentOptions::default());
    /// ```
    pub fn new(options: ClaudeAgentOptions) -> Self {
        Self {
            options,
            query: None,
            shutdown_rx: None,
            connected: false,
            control_timeout: DEFAULT_CONTROL_TIMEOUT,
            initialize_timeout: None,
            initialize_extras: serde_json::Map::new(),
            #[cfg(feature = "testing")]
            _custom_transport: None,
        }
    }

    /// Create a new ClaudeClient with early validation
    ///
    /// Unlike `new()`, this validates the configuration eagerly by attempting
    /// to create the transport. This catches issues like invalid working directory
    /// or missing CLI before `connect()` is called.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The working directory does not exist or is not a directory
    /// - Claude CLI cannot be found
    ///
    /// # Example
    ///
    /// ```no_run
    /// use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions};
    ///
    /// let client = ClaudeClient::try_new(ClaudeAgentOptions::default())?;
    /// # Ok::<(), claude_agent_sdk_rs::ClaudeError>(())
    /// ```
    pub fn try_new(options: ClaudeAgentOptions) -> Result<Self> {
        // Validate by attempting to create transport (but don't keep it)
        let _ = SubprocessTransport::new(QueryPrompt::Streaming, options.clone())?;
        Ok(Self::new(options))
    }

    /// Create a client with a custom transport (for testing)
    ///
    /// This method allows injecting a mock transport for testing purposes,
    /// enabling deterministic tests without requiring the Claude Code CLI.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # #[cfg(feature = "testing")]
    /// # {
    /// use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions};
    /// use claude_agent_sdk_rs::testing::MockTransport;
    /// use std::sync::Arc;
    ///
    /// let transport = Arc::new(MockTransport::builder().build());
    /// let client = ClaudeClient::with_transport(transport, ClaudeAgentOptions::default());
    /// # }
    /// ```
    #[cfg(feature = "testing")]
    pub fn with_transport(transport: Arc<dyn Transport>, options: ClaudeAgentOptions) -> Self {
        let mut client = Self::new(options);
        client._custom_transport = Some(transport);
        client
    }

    /// How long each control request waits for the CLI's answer before failing with a
    /// timeout (default 60 seconds). Takes effect at `connect`.
    pub fn set_control_timeout(&mut self, timeout: Duration) {
        self.control_timeout = timeout;
    }

    /// How long the `initialize` handshake waits (default: the larger of 60 seconds and
    /// `CLAUDE_CODE_STREAM_CLOSE_TIMEOUT` milliseconds, read from `options.env` first and
    /// then the process environment, as the Python SDK does). Takes effect at `connect`.
    pub fn set_initialize_timeout(&mut self, timeout: Duration) {
        self.initialize_timeout = Some(timeout);
    }

    /// Add a field to the `initialize` control request (for example `promptSuggestions`,
    /// `agents`, `systemPrompt`, `excludeDynamicSections`, as the TypeScript SDK sends them).
    /// Fields the client sets itself (`subtype`, `hooks`) are not replaced. Only add a field
    /// the CLI reads from `initialize` and not from a flag the transport already passes.
    /// Takes effect at `connect`.
    pub fn set_initialize_field(&mut self, key: impl Into<String>, value: serde_json::Value) {
        self.initialize_extras.insert(key.into(), value);
    }

    // =========================================================================
    // Internal helpers
    // =========================================================================

    /// Extract SDK MCP servers from options
    fn extract_sdk_mcp_servers(&self) -> HashMap<String, McpSdkServerConfig> {
        if let crate::types::mcp::McpServers::Dict(servers_dict) = &self.options.mcp_servers {
            servers_dict
                .iter()
                .filter_map(|(name, config)| {
                    if let crate::types::mcp::McpServerConfig::Sdk(sdk_config) = config {
                        Some((name.clone(), sdk_config.clone()))
                    } else {
                        None
                    }
                })
                .collect()
        } else {
            HashMap::new()
        }
    }

    /// Build and merge hooks from options, keyed by the CLI's event names.
    fn build_hooks_config(&self) -> Option<HashMap<String, Vec<HookMatcher>>> {
        let efficiency_hooks = self
            .options
            .efficiency
            .as_ref()
            .map(build_efficiency_hooks)
            .unwrap_or_default();
        let merged_hooks = merge_hooks(self.options.hooks.clone(), efficiency_hooks);
        merged_hooks.as_ref().map(|hooks_map| {
            hooks_map
                .iter()
                .map(|(event, matchers)| (event.as_str().to_string(), matchers.clone()))
                .collect()
        })
    }

    /// The `initialize` timeout, as the Python SDK computes it.
    fn effective_initialize_timeout(&self) -> Duration {
        if let Some(timeout) = self.initialize_timeout {
            return timeout;
        }
        let from_env = self
            .options
            .env
            .as_ref()
            .and_then(|env| env.get(INITIALIZE_TIMEOUT_ENV))
            .cloned()
            .or_else(|| std::env::var(INITIALIZE_TIMEOUT_ENV).ok())
            .and_then(|ms| ms.trim().parse::<u64>().ok())
            .map(Duration::from_millis)
            .unwrap_or(DEFAULT_CONTROL_TIMEOUT);
        from_env.max(DEFAULT_CONTROL_TIMEOUT)
    }

    /// The options the CLI is started with. A permission callback is answered over the
    /// control protocol, so the CLI must be told to send its prompts there
    /// (`--permission-prompt-tool stdio`, as both official SDKs do).
    fn effective_options(&self) -> Result<ClaudeAgentOptions> {
        let mut options = self.options.clone();
        if options.can_use_tool.is_some() {
            if options.permission_prompt_tool_name.is_some() {
                return Err(ClaudeError::InvalidConfig(
                    "can_use_tool and permission_prompt_tool_name cannot be used together"
                        .to_string(),
                ));
            }
            options.permission_prompt_tool_name = Some("stdio".to_string());
        }
        Ok(options)
    }

    /// Common setup for QueryFull after transport is connected
    async fn setup_query(&mut self, mut query: QueryFull, initialize: bool) -> Result<()> {
        query.set_sdk_mcp_servers(self.extract_sdk_mcp_servers());
        query.set_can_use_tool(self.options.can_use_tool.clone());
        query.set_control_timeout(self.control_timeout);
        query.set_initialize_timeout(self.effective_initialize_timeout());
        query.set_raw_hooks(self.options.raw_hooks.clone());
        let mut extras = serde_json::Map::new();
        if self.options.cli_dialect == CliDialect::TypeScript {
            query.set_omit_absent_hooks(true);
            extras = typescript_initialize_fields(&self.options)?;
        }
        for (key, value) in &self.initialize_extras {
            extras.insert(key.clone(), value.clone());
        }
        query.set_initialize_extras(extras);

        let hooks = self.build_hooks_config();
        let shutdown_rx = query.start().await?;

        if initialize && let Err(e) = query.initialize(hooks).await {
            let _ = query.transport.close().await;
            return Err(e);
        }

        self.query = Some(Arc::new(query));
        self.shutdown_rx = Some(shutdown_rx);
        self.connected = true;
        Ok(())
    }

    #[cfg(feature = "testing")]
    async fn connect_custom(&mut self, initialize: bool) -> Result<()> {
        if self.connected {
            return Ok(());
        }
        let transport = self._custom_transport.take().ok_or_else(|| {
            ClaudeError::InvalidConfig(
                "No custom transport configured. Use with_transport() first.".to_string(),
            )
        })?;
        transport.connect().await?;
        let query = QueryFull::new_with_transport(transport);
        self.setup_query(query, initialize).await
    }

    /// Connect with a pre-configured transport (for testing)
    ///
    /// This method uses the mock transport for testing purposes, skipping
    /// the initialization step since there's no real CLI to communicate with.
    #[cfg(feature = "testing")]
    pub async fn connect_with_transport(&mut self) -> Result<()> {
        self.connect_custom(false).await
    }

    /// Connect with a pre-configured transport and run the `initialize` handshake over it,
    /// for tests whose transport scripts the CLI's side of the control protocol.
    #[cfg(feature = "testing")]
    pub async fn connect_with_transport_and_initialize(&mut self) -> Result<()> {
        self.connect_custom(true).await
    }

    /// Connect to Claude (analogous to Python's __aenter__)
    ///
    /// This establishes the connection to the Claude Code CLI and initializes
    /// the bidirectional communication channel.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - Claude CLI cannot be found or started
    /// - The initialization handshake fails or times out
    /// - Hook registration fails
    pub async fn connect(&mut self) -> Result<()> {
        if self.connected {
            return Ok(());
        }
        let transport =
            SubprocessTransport::new(QueryPrompt::Streaming, self.effective_options()?)?;
        transport.connect().await?;
        let query = QueryFull::new(Box::new(transport));
        self.setup_query(query, true).await
    }

    fn connected_query(&self) -> Result<&Arc<QueryFull>> {
        self.query.as_ref().ok_or_else(not_connected)
    }

    // =========================================================================
    // The two halves
    // =========================================================================

    /// A cloneable handle that sends user messages and control requests. It can be used
    /// from any task while another reads the message stream.
    pub fn sender(&self) -> Result<ClaudeSender> {
        Ok(ClaudeSender {
            query: Arc::clone(self.connected_query()?),
        })
    }

    /// Every message the CLI sends, as a stream that borrows nothing from the client. It
    /// ends when the CLI's output ends (the process exited or the client disconnected).
    ///
    /// Messages go to whichever stream asks first: read with one stream at a time.
    pub fn message_stream(&self) -> MessageStream {
        match &self.query {
            Some(query) => parsed_stream(query.message_rx.clone(), false),
            None => not_connected_stream(),
        }
    }

    /// Like [`message_stream`](Self::message_stream), but ends after the next `result`
    /// message (one turn).
    pub fn response_stream(&self) -> MessageStream {
        match &self.query {
            Some(query) => parsed_stream(query.message_rx.clone(), true),
            None => not_connected_stream(),
        }
    }

    /// Every message the CLI sends, as the JSON value it wrote: the same messages as
    /// [`message_stream`](Self::message_stream) (control traffic, `keep_alive` and host-only
    /// `session_state_changed` frames are not messages), none parsed. Read with one stream at a
    /// time.
    pub fn raw_message_stream(&self) -> RawMessageStream {
        match &self.query {
            Some(query) => {
                let rx = query.message_rx.clone();
                Box::pin(async_stream::stream! {
                    while let Ok(item) = rx.recv_async().await {
                        yield item;
                    }
                })
            }
            None => Box::pin(futures::stream::once(async { Err(not_connected()) })),
        }
    }

    /// The sender and the full message stream at once.
    pub fn split(&self) -> Result<(ClaudeSender, MessageStream)> {
        Ok((self.sender()?, self.message_stream()))
    }

    /// Send one user message (see [`ClaudeSender::send`]).
    pub async fn send(&self, message: UserInput) -> Result<()> {
        self.sender()?.send(message).await
    }

    /// Steer the running turn (see [`ClaudeSender::steer`]).
    pub async fn steer(&self, text: impl Into<String>) -> Result<()> {
        self.sender()?.steer(text).await
    }

    // =========================================================================
    // Sending prompts (the original API)
    // =========================================================================

    /// Send a query to Claude
    ///
    /// This sends a new user prompt to Claude. Claude will remember the context
    /// of previous queries within the same session. Takes `&self`, so it can be
    /// called while a stream from this client is being read.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions};
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let mut client = ClaudeClient::new(ClaudeAgentOptions::default());
    /// # client.connect().await?;
    /// client.query("What is 2 + 2?").await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn query(&self, prompt: impl Into<String>) -> Result<()> {
        self.query_with_session(prompt, "default").await
    }

    /// Send a query to Claude with a specific session ID
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions};
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let mut client = ClaudeClient::new(ClaudeAgentOptions::default());
    /// # client.connect().await?;
    /// client.query_with_session("First question", "session-1").await?;
    /// client.query_with_session("Different question", "session-2").await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn query_with_session(
        &self,
        prompt: impl Into<String>,
        session_id: impl Into<String>,
    ) -> Result<()> {
        self.send(UserInput::text(prompt).with_session_id(session_id))
            .await
    }

    /// Send a query with structured content blocks (supports images)
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The content vector is empty (must include at least one text or image block)
    /// - The client is not connected (call `connect()` first)
    /// - Sending the message fails
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions, UserContentBlock};
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let mut client = ClaudeClient::new(ClaudeAgentOptions::default());
    /// # client.connect().await?;
    /// let base64_data = "iVBORw0KGgo..."; // base64 encoded image
    /// client.query_with_content(vec![
    ///     UserContentBlock::text("What's in this image?"),
    ///     UserContentBlock::image_base64("image/png", base64_data)?,
    /// ]).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn query_with_content(
        &self,
        content: impl Into<Vec<UserContentBlock>>,
    ) -> Result<()> {
        self.query_with_content_and_session(content, "default")
            .await
    }

    /// Send a query with structured content blocks and a specific session ID
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions, UserContentBlock};
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let mut client = ClaudeClient::new(ClaudeAgentOptions::default());
    /// # client.connect().await?;
    /// client.query_with_content_and_session(
    ///     vec![
    ///         UserContentBlock::text("Analyze this chart"),
    ///         UserContentBlock::image_url("https://example.com/chart.png"),
    ///     ],
    ///     "analysis-session",
    /// ).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn query_with_content_and_session(
        &self,
        content: impl Into<Vec<UserContentBlock>>,
        session_id: impl Into<String>,
    ) -> Result<()> {
        self.connected_query()?;
        self.send(UserInput::blocks(content)?.with_session_id(session_id))
            .await
    }

    /// Receive all messages as a stream (continuous)
    ///
    /// The stream continues until the CLI's output ends. It holds nothing borrowed in
    /// practice; [`message_stream`](Self::message_stream) returns the same stream typed
    /// `'static`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions};
    /// # use futures::StreamExt;
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let mut client = ClaudeClient::new(ClaudeAgentOptions::default());
    /// # client.connect().await?;
    /// # client.query("Hello").await?;
    /// let mut stream = client.receive_messages();
    /// while let Some(message) = stream.next().await {
    ///     println!("Received: {:?}", message?);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn receive_messages(&self) -> Pin<Box<dyn Stream<Item = Result<Message>> + Send + '_>> {
        self.message_stream()
    }

    /// Receive messages until a ResultMessage
    ///
    /// This is the most common pattern for handling Claude responses, as it
    /// processes one complete "turn" of the conversation.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions, Message};
    /// # use futures::StreamExt;
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let mut client = ClaudeClient::new(ClaudeAgentOptions::default());
    /// # client.connect().await?;
    /// # client.query("Hello").await?;
    /// let mut stream = client.receive_response();
    /// while let Some(message) = stream.next().await {
    ///     match message? {
    ///         Message::Assistant(msg) => println!("Assistant: {:?}", msg),
    ///         Message::Result(result) => {
    ///             println!("Done! Cost: ${:?}", result.total_cost_usd);
    ///             break;
    ///         }
    ///         _ => {}
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn receive_response(&self) -> Pin<Box<dyn Stream<Item = Result<Message>> + Send + '_>> {
        self.response_stream()
    }

    // =========================================================================
    // Control (the original API; everything else is on ClaudeSender)
    // =========================================================================

    /// Send an interrupt signal to stop the current Claude operation
    ///
    /// This is analogous to Python's `client.interrupt()`.
    pub async fn interrupt(&self) -> Result<()> {
        self.connected_query()?.interrupt().await
    }

    /// Change the permission mode dynamically
    ///
    /// This is analogous to Python's `client.set_permission_mode()`.
    pub async fn set_permission_mode(&self, mode: PermissionMode) -> Result<()> {
        self.connected_query()?.set_permission_mode(mode).await
    }

    /// Change the AI model dynamically
    ///
    /// This is analogous to Python's `client.set_model()`.
    pub async fn set_model(&self, model: Option<&str>) -> Result<()> {
        self.connected_query()?.set_model(model).await
    }

    /// The status of every configured MCP server (see [`ClaudeSender::mcp_server_status`]).
    pub async fn mcp_server_status(&self) -> Result<Vec<McpServerStatus>> {
        self.connected_query()?.mcp_server_status().await
    }

    /// The models this session can use (see [`ClaudeSender::supported_models`]).
    pub fn supported_models(&self) -> Result<Vec<ModelInfo>> {
        self.connected_query()?.supported_models()
    }

    /// Rewind tracked files to their state at a specific user message.
    ///
    /// This is analogous to Python's `client.rewind_files()`.
    ///
    /// # Requirements
    ///
    /// - `enable_file_checkpointing=true` in options to track file changes
    /// - `extra_args={"replay-user-messages": None}` to receive UserMessage
    ///   objects with `uuid` in the response stream
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions, Message};
    /// # use std::collections::HashMap;
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let options = ClaudeAgentOptions::builder()
    ///     .enable_file_checkpointing(true)
    ///     .extra_args(HashMap::from([("replay-user-messages".to_string(), None)]))
    ///     .build();
    /// let mut client = ClaudeClient::new(options);
    /// client.connect().await?;
    ///
    /// client.query("Make some changes to my files").await?;
    /// let mut checkpoint_id = None;
    /// {
    ///     let mut stream = client.receive_response();
    ///     use futures::StreamExt;
    ///     while let Some(Ok(msg)) = stream.next().await {
    ///         if let Message::User(user_msg) = &msg {
    ///             if let Some(uuid) = &user_msg.uuid {
    ///                 checkpoint_id = Some(uuid.clone());
    ///             }
    ///         }
    ///     }
    /// }
    ///
    /// // Later, rewind to that point
    /// if let Some(id) = checkpoint_id {
    ///     client.rewind_files(&id).await?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn rewind_files(&self, user_message_id: &str) -> Result<()> {
        self.connected_query()?.rewind_files(user_message_id).await
    }

    /// Get server initialization info including available commands and output styles
    ///
    /// Returns the `initialize` answer's payload (`commands`, `agents`, `models`,
    /// `account`, `output_style`, `available_output_styles`, ...), or `None` if not
    /// connected or not initialized.
    ///
    /// This is analogous to Python's `client.get_server_info()`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions};
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let mut client = ClaudeClient::new(ClaudeAgentOptions::default());
    /// # client.connect().await?;
    /// if let Some(info) = client.get_server_info() {
    ///     println!("Commands available: {}", info.get("commands").map(|c| c.as_array().map(|a| a.len()).unwrap_or(0)).unwrap_or(0));
    ///     println!("Output style: {:?}", info.get("output_style"));
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn get_server_info(&self) -> Option<serde_json::Value> {
        self.query.as_ref()?.get_initialization_result()
    }

    /// Start a new session by switching to a different session ID
    ///
    /// Equivalent to calling `query_with_session()` with a new session ID.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use claude_agent_sdk_rs::{ClaudeClient, ClaudeAgentOptions};
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let mut client = ClaudeClient::new(ClaudeAgentOptions::default());
    /// # client.connect().await?;
    /// client.query("Hello").await?;
    /// client.new_session("session-2", "Tell me about Rust").await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn new_session(
        &self,
        session_id: impl Into<String>,
        prompt: impl Into<String>,
    ) -> Result<()> {
        self.query_with_session(prompt, session_id).await
    }

    /// Disconnect from Claude (analogous to Python's __aexit__)
    ///
    /// Closes stdin, waits briefly for the reader to drain, and closes the transport.
    /// Senders handed out earlier fail from then on; message streams end.
    pub async fn disconnect(&mut self) -> Result<()> {
        if !self.connected {
            return Ok(());
        }

        // Mark as disconnected early to prevent Drop warning if close() fails
        self.connected = false;

        if let Some(query) = self.query.take() {
            // Close stdin first to signal CLI to exit
            let _ = query.transport.end_input().await;

            if let Some(rx) = self.shutdown_rx.take() {
                let _ = tokio::time::timeout(Duration::from_millis(500), rx).await;
            }

            query.transport.close().await?;
        }

        Ok(())
    }
}

impl Drop for ClaudeClient {
    fn drop(&mut self) {
        // Note: We can't run async code in Drop, so we can't guarantee clean shutdown
        // Users should call disconnect() explicitly
        if self.connected {
            eprintln!(
                "Warning: ClaudeClient dropped without calling disconnect(). Resources may not be cleaned up properly."
            );
        }
    }
}

/// The sending half of a connected session: user messages, steering and control requests.
///
/// Cloning is cheap; every clone talks to the same CLI process. Writes are serialised by
/// the transport, so any number of tasks may send at once, while another reads the
/// [`MessageStream`]. Control requests are matched to their answers by request id and fail
/// with a timeout (60 seconds unless [`ClaudeClient::set_control_timeout`] says otherwise)
/// rather than waiting forever, or at once if the CLI's output ends first.
#[derive(Clone)]
pub struct ClaudeSender {
    query: Arc<QueryFull>,
}

impl std::fmt::Debug for ClaudeSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeSender")
            .field("finished", &self.query.is_finished())
            .finish()
    }
}

impl ClaudeSender {
    // ---- user messages --------------------------------------------------------------

    /// Write one user message to the CLI's stdin.
    pub async fn send(&self, message: impl Into<UserInput>) -> Result<()> {
        let json = message.into().to_json()?;
        self.query.transport.write(&json.to_string()).await
    }

    /// Write one message to the CLI's stdin as given: `message` is serialised as it is, with
    /// nothing added or checked (a user message from a caller that builds its own).
    pub async fn send_raw(&self, message: &serde_json::Value) -> Result<()> {
        self.query.transport.write(&message.to_string()).await
    }

    /// Steer the running turn: `text` as one text block with `priority: "next"` and
    /// `shouldQuery: false`, so the CLI folds it into the turn under way, and a message that
    /// arrives after the turn ended waits for the next prompt instead of starting a turn.
    pub async fn steer(&self, text: impl Into<String>) -> Result<()> {
        self.send(UserInput::steering(text)).await
    }

    /// Write every message `input` yields, in order, and return how many were written.
    ///
    /// With `end_input`, stdin is closed once the input is exhausted, which lets the CLI
    /// finish and exit. When hooks, in-process MCP servers or a permission callback are
    /// configured, the CLI still needs stdin to ask for them, so stdin is closed only after
    /// a `result` has arrived for the last message written (or the CLI's output ended).
    pub async fn stream_input<S>(&self, input: S, end_input: bool) -> Result<usize>
    where
        S: Stream<Item = UserInput> + Send,
    {
        let mut results = self.query.subscribe_results();
        let mut baseline = *results.borrow_and_update();
        let mut written = 0usize;
        let mut input = std::pin::pin!(input);
        while let Some(message) = input.next().await {
            baseline = *results.borrow_and_update();
            self.send(message).await?;
            written += 1;
        }
        if end_input {
            if written > 0 && self.query.has_bidirectional_needs() && !self.query.is_finished() {
                let _ = results.wait_for(|count| *count > baseline).await;
            }
            self.query.transport.end_input().await?;
        }
        Ok(written)
    }

    /// Close the CLI's stdin. The CLI finishes what it is doing and exits; nothing more
    /// can be sent, including answers to hooks and permission prompts.
    pub async fn end_input(&self) -> Result<()> {
        self.query.transport.end_input().await
    }

    /// The state the CLI last reported in `session_state_changed` (`idle`, `running`,
    /// `requires_action`), or `None` if it has reported none.
    pub fn session_state(&self) -> Option<String> {
        self.query.session_state()
    }

    /// Whether the CLI's output has ended.
    pub fn is_finished(&self) -> bool {
        self.query.is_finished()
    }

    // ---- control requests -----------------------------------------------------------

    /// Send any control request (`{"subtype": ..., ...}`) and return the answer's payload.
    /// For requests this type has no method for.
    pub async fn control_request(&self, request: serde_json::Value) -> Result<serde_json::Value> {
        self.query.send_control_request(request).await
    }

    /// Send any control request and return the CLI's answer as it wrote it: the success
    /// payload unchanged, or the error text unchanged (see [`ControlAnswer`]). Waits as long
    /// as [`ClaudeClient::set_control_timeout`] says.
    pub async fn control_request_raw(&self, request: serde_json::Value) -> Result<ControlAnswer> {
        self.query
            .send_control_request_raw(request, self.query.control_timeout())
            .await
    }

    /// Write a control request now and return what waits for its answer
    /// ([`PendingControl::answer`]), so later writes keep their order behind it.
    pub async fn write_control_request(
        &self,
        request: serde_json::Value,
    ) -> Result<PendingControl> {
        self.query
            .write_control_request(request, self.query.control_timeout())
            .await
    }

    /// Interrupt the running turn.
    pub async fn interrupt(&self) -> Result<()> {
        self.query.interrupt().await
    }

    /// Interrupt the running turn and return the CLI's receipt of queued messages that will
    /// still run (`None` from CLIs that send no receipt). `cancel_queued` cancels them too.
    pub async fn interrupt_with_receipt(
        &self,
        cancel_queued: bool,
    ) -> Result<Option<InterruptReceipt>> {
        self.query.interrupt_with_receipt(cancel_queued).await
    }

    /// Change the permission mode.
    pub async fn set_permission_mode(&self, mode: PermissionMode) -> Result<()> {
        self.query.set_permission_mode(mode).await
    }

    /// Change the permission mode by its wire name (`default`, `acceptEdits`, `plan`,
    /// `bypassPermissions`, `dontAsk`, `auto`, ...).
    pub async fn set_permission_mode_str(&self, mode: &str) -> Result<()> {
        self.query.set_permission_mode_str(mode).await
    }

    /// Change the model for later responses (`None`: the default model).
    pub async fn set_model(&self, model: Option<&str>) -> Result<()> {
        self.query.set_model(model).await
    }

    /// Set or clear the thinking-token limit (see `QueryFull::set_max_thinking_tokens`):
    /// `thinking_display` `None` keeps the display mode, `Some(None)` clears it,
    /// `Some(Some(mode))` sets it.
    pub async fn set_max_thinking_tokens(
        &self,
        max_thinking_tokens: Option<u64>,
        thinking_display: Option<Option<&str>>,
    ) -> Result<()> {
        self.query
            .set_max_thinking_tokens(max_thinking_tokens, thinking_display)
            .await
    }

    /// The status of every configured MCP server (the TypeScript SDK's `mcpServerStatus`).
    pub async fn mcp_server_status(&self) -> Result<Vec<McpServerStatus>> {
        self.query.mcp_server_status().await
    }

    /// The models this session can use (the TypeScript SDK's `supportedModels`), from the
    /// `initialize` answer.
    pub fn supported_models(&self) -> Result<Vec<ModelInfo>> {
        self.query.supported_models()
    }

    /// Slash commands and skills (`supportedCommands`), from the `initialize` answer.
    pub fn supported_commands(&self) -> Result<Vec<serde_json::Value>> {
        self.query.supported_commands()
    }

    /// Subagents (`supportedAgents`), from the `initialize` answer.
    pub fn supported_agents(&self) -> Result<Vec<serde_json::Value>> {
        self.query.supported_agents()
    }

    /// The signed-in account (`accountInfo`), from the `initialize` answer.
    pub fn account_info(&self) -> Result<serde_json::Value> {
        self.query.account_info()
    }

    /// The whole `initialize` answer (`initializationResult`).
    pub fn initialization_result(&self) -> Option<serde_json::Value> {
        self.query.get_initialization_result()
    }

    /// Send `initialize` again and return the fresh answer (`reinitialize`).
    pub async fn reinitialize(&self) -> Result<serde_json::Value> {
        self.query.reinitialize().await
    }

    /// Context-window usage by category (`getContextUsage`); `detail` is `summary` or
    /// `full`.
    pub async fn get_context_usage(&self, detail: Option<&str>) -> Result<serde_json::Value> {
        self.query.get_context_usage(detail).await
    }

    /// Rewind (or preview rewinding) tracked files (`rewindFiles`).
    pub async fn rewind_files(
        &self,
        user_message_id: &str,
        dry_run: Option<bool>,
    ) -> Result<serde_json::Value> {
        self.query.rewind_files_with(user_message_id, dry_run).await
    }

    /// Reconnect an MCP server (`reconnectMcpServer`).
    pub async fn reconnect_mcp_server(&self, server_name: &str) -> Result<()> {
        self.query.reconnect_mcp_server(server_name).await
    }

    /// Enable or disable an MCP server (`toggleMcpServer`).
    pub async fn toggle_mcp_server(&self, server_name: &str, enabled: bool) -> Result<()> {
        self.query.toggle_mcp_server(server_name, enabled).await
    }

    /// Stop a background task (`stopTask`).
    pub async fn stop_task(&self, task_id: &str) -> Result<()> {
        self.query.stop_task(task_id).await
    }

    /// Background running foreground work (`backgroundTasks`).
    pub async fn background_tasks(&self, tool_use_id: Option<&str>) -> Result<bool> {
        self.query.background_tasks(tool_use_id).await
    }

    /// Merge settings into the flag-settings layer (`applyFlagSettings`).
    pub async fn apply_flag_settings(&self, settings: serde_json::Value) -> Result<()> {
        self.query.apply_flag_settings(settings).await
    }

    /// Cancel a queued user message by UUID (`cancelAsyncMessage`).
    pub async fn cancel_async_message(&self, message_uuid: &str) -> Result<bool> {
        self.query.cancel_async_message(message_uuid).await
    }

    /// Seed the CLI's record of a file read (`seedReadState`).
    pub async fn seed_read_state(&self, path: &str, mtime_ms: u64) -> Result<()> {
        self.query.seed_read_state(path, mtime_ms).await
    }
}

/// What the TypeScript SDK sends in `initialize` and this crate otherwise passes as flags, in
/// its order: `jsonSchema`, `systemPrompt` (or `appendSystemPrompt`), `agents`, `skills`,
/// `promptSuggestions` (CliDialect::TypeScript).
fn typescript_initialize_fields(
    options: &ClaudeAgentOptions,
) -> Result<serde_json::Map<String, serde_json::Value>> {
    use serde_json::Value;
    let mut fields = serde_json::Map::new();
    if let Some(schema) = crate::internal::transport::subprocess::json_schema(options) {
        fields.insert("jsonSchema".into(), schema.clone());
    }
    match &options.system_prompt {
        None => {
            fields.insert("systemPrompt".into(), json_list([String::new()]));
        }
        Some(SystemPrompt::Text(text)) => {
            fields.insert("systemPrompt".into(), json_list([text.clone()]));
        }
        Some(SystemPrompt::Preset(preset)) => {
            if let Some(append) = &preset.append {
                fields.insert("appendSystemPrompt".into(), Value::String(append.clone()));
            }
        }
    }
    if let Some(agents) = &options.agents {
        let agents = serde_json::to_value(agents)
            .map_err(|e| ClaudeError::InvalidConfig(format!("Failed to serialise agents: {e}")))?;
        fields.insert("agents".into(), agents);
    }
    if let Some(names) = options.skills.as_ref().and_then(|skills| skills.names()) {
        fields.insert("skills".into(), json_list(names.iter().cloned()));
    }
    if let Some(on) = options.prompt_suggestions {
        fields.insert("promptSuggestions".into(), Value::Bool(on));
    }
    Ok(fields)
}

fn json_list(items: impl IntoIterator<Item = String>) -> serde_json::Value {
    serde_json::Value::Array(items.into_iter().map(serde_json::Value::String).collect())
}

fn not_connected() -> ClaudeError {
    ClaudeError::InvalidConfig("Client not connected. Call connect() first.".to_string())
}

fn not_connected_stream() -> MessageStream {
    Box::pin(futures::stream::once(async { Err(not_connected()) }))
}

/// Parse raw messages from the reader into [`Message`]s. A message that does not parse is
/// reported and the stream goes on.
fn parsed_stream(rx: flume::Receiver<MessageItem>, until_result: bool) -> MessageStream {
    Box::pin(async_stream::stream! {
        while let Ok(item) = rx.recv_async().await {
            match item.and_then(MessageParser::parse) {
                Ok(message) => {
                    let is_result = matches!(message, Message::Result(_));
                    yield Ok(message);
                    if until_result && is_result {
                        break;
                    }
                }
                Err(e) => yield Err(e),
            }
        }
    })
}
