//! The client, the control protocol, streaming input and steering, against a scripted CLI.
//!
//! `ScriptedCli` is a `Transport` whose other end the test drives: every line the SDK writes
//! to "stdin" arrives on a channel the test reads, and the test writes the CLI's "stdout".
//! So each test plays the CLI's side of the protocol exactly (echoing request ids, answering
//! or not answering, sending its own control requests). No `claude` binary is involved.

#![cfg(feature = "testing")]

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use claude_agent_sdk_rs::testing::{
    AssistantMessageBuilder, ResultMessageBuilder, SystemMessageBuilder, Transport,
};
use claude_agent_sdk_rs::{
    ClaudeAgentOptions, ClaudeClient, ClaudeError, HookCallback, HookEvent, HookInput,
    HookJsonOutput, HookMatcher, McpServerConfig, McpServers, Message, MessagePriority,
    PermissionMode, PermissionResult, PermissionResultAllow, PermissionResultDeny, StreamingQuery,
    ToolPermissionContext, ToolResult, UserInput, create_sdk_mcp_server, tool,
};
use futures::StreamExt;
use futures::future::BoxFuture;
use futures::stream::Stream;
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc};

// =============================================================================
// The scripted CLI
// =============================================================================

type Line = claude_agent_sdk_rs::Result<Value>;

struct ScriptedCli {
    stdin_tx: mpsc::UnboundedSender<Value>,
    stdout_rx: Mutex<mpsc::UnboundedReceiver<Option<Line>>>,
    stdin_closed: AtomicBool,
}

#[async_trait]
impl Transport for ScriptedCli {
    async fn connect(&self) -> claude_agent_sdk_rs::Result<()> {
        Ok(())
    }

    async fn write(&self, data: &str) -> claude_agent_sdk_rs::Result<()> {
        if self.stdin_closed.load(Ordering::SeqCst) {
            return Err(ClaudeError::Transport("stdin closed".into()));
        }
        let value: Value = serde_json::from_str(data).expect("the SDK writes one JSON object");
        let _ = self.stdin_tx.send(value);
        Ok(())
    }

    fn read_messages(&self) -> Pin<Box<dyn Stream<Item = Line> + Send + '_>> {
        Box::pin(async_stream::stream! {
            let mut rx = self.stdout_rx.lock().await;
            while let Some(Some(line)) = rx.recv().await {
                yield line;
            }
        })
    }

    async fn close(&self) -> claude_agent_sdk_rs::Result<()> {
        self.stdin_closed.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn is_ready(&self) -> bool {
        true
    }

    async fn end_input(&self) -> claude_agent_sdk_rs::Result<()> {
        if !self.stdin_closed.swap(true, Ordering::SeqCst) {
            let _ = self.stdin_tx.send(json!({"__stdin_closed": true}));
        }
        Ok(())
    }
}

/// The test's end: what the SDK wrote, and a pen for the CLI's output.
struct Cli {
    stdin_rx: Mutex<mpsc::UnboundedReceiver<Value>>,
    stdout_tx: mpsc::UnboundedSender<Option<Line>>,
}

const WAIT: Duration = Duration::from_secs(5);

impl Cli {
    fn pair() -> (Arc<ScriptedCli>, Cli) {
        let (stdin_tx, stdin_rx) = mpsc::unbounded_channel();
        let (stdout_tx, stdout_rx) = mpsc::unbounded_channel();
        (
            Arc::new(ScriptedCli {
                stdin_tx,
                stdout_rx: Mutex::new(stdout_rx),
                stdin_closed: AtomicBool::new(false),
            }),
            Cli {
                stdin_rx: Mutex::new(stdin_rx),
                stdout_tx,
            },
        )
    }

    /// The next line the SDK wrote.
    async fn read(&self) -> Value {
        tokio::time::timeout(WAIT, self.stdin_rx.lock().await.recv())
            .await
            .expect("the SDK wrote nothing in time")
            .expect("stdin channel closed")
    }

    /// Nothing is written within `wait`.
    async fn read_nothing(&self, wait: Duration) {
        if let Ok(Some(line)) = tokio::time::timeout(wait, self.stdin_rx.lock().await.recv()).await
        {
            panic!("expected no write, got {line}");
        }
    }

    /// The next line must be a control request of `subtype`; returns (id, request).
    async fn control_request(&self, subtype: &str) -> (String, Value) {
        let line = self.read().await;
        assert_eq!(
            line["type"], "control_request",
            "not a control request: {line}"
        );
        assert_eq!(line["request"]["subtype"], subtype, "wrong request: {line}");
        let id = line["request_id"].as_str().expect("request_id").to_string();
        (id, line["request"].clone())
    }

    fn send(&self, line: Value) {
        self.stdout_tx.send(Some(Ok(line))).expect("reader gone");
    }

    fn send_error(&self, error: ClaudeError) {
        self.stdout_tx.send(Some(Err(error))).expect("reader gone");
    }

    fn succeed(&self, request_id: &str, payload: Value) {
        self.send(json!({
            "type": "control_response",
            "response": {"subtype": "success", "request_id": request_id, "response": payload},
        }));
    }

    fn fail(&self, request_id: &str, error: &str) {
        self.send(json!({
            "type": "control_response",
            "response": {"subtype": "error", "request_id": request_id, "error": error},
        }));
    }

    /// The CLI asks the SDK something; returns the request id it used.
    fn ask(&self, request_id: &str, request: Value) {
        self.send(json!({"type": "control_request", "request_id": request_id, "request": request}));
    }

    /// The SDK's answer to the CLI's request `request_id`.
    async fn answer(&self, request_id: &str) -> Value {
        let line = self.read().await;
        assert_eq!(line["type"], "control_response", "not an answer: {line}");
        assert_eq!(
            line["response"]["request_id"], request_id,
            "wrong answer: {line}"
        );
        line["response"].clone()
    }

    /// The CLI's output ends (the process exited).
    fn exit(&self) {
        let _ = self.stdout_tx.send(None);
    }
}

fn init_answer() -> Value {
    json!({
        "commands": [{"name": "review", "description": "Review a PR", "argumentHint": ""}],
        "agents": [{"name": "Explore", "description": "Explores"}],
        "output_style": "default",
        "available_output_styles": ["default"],
        "models": [
            {"value": "default", "displayName": "Default", "description": "Recommended"},
            {"value": "opus", "displayName": "Opus", "description": "Most capable",
             "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"]}
        ],
        "account": {"email": "someone@example.com", "subscriptionType": "max"},
    })
}

/// Connect a client over a scripted CLI, answering `initialize` with `init_answer()`.
/// Returns the client, the CLI's end, and the `initialize` request as the SDK sent it.
async fn connect(
    client_setup: impl FnOnce(&mut ClaudeClient),
    options: ClaudeAgentOptions,
) -> (ClaudeClient, Cli, Value) {
    let (transport, cli) = Cli::pair();
    let mut client = ClaudeClient::with_transport(transport, options);
    client_setup(&mut client);
    let connecting = tokio::spawn(async move {
        client.connect_with_transport_and_initialize().await?;
        Ok::<_, ClaudeError>(client)
    });
    let (id, request) = cli.control_request("initialize").await;
    cli.succeed(&id, init_answer());
    let client = connecting.await.unwrap().expect("connect failed");
    (client, cli, request)
}

async fn plain() -> (ClaudeClient, Cli) {
    let (client, cli, _) = connect(|_| {}, ClaudeAgentOptions::default()).await;
    (client, cli)
}

fn hook(
    f: impl Fn(HookInput, Option<String>) -> HookJsonOutput + Send + Sync + 'static,
) -> HookCallback {
    let f = Arc::new(f);
    Arc::new(move |input, tool_use_id, _ctx| {
        let f = Arc::clone(&f);
        Box::pin(async move { f(input, tool_use_id) }) as BoxFuture<'static, HookJsonOutput>
    })
}

fn pre_tool_use_input(tool: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "session_id": "s-1",
        "transcript_path": "/t.jsonl",
        "cwd": "/repo",
        "permission_mode": "bypassPermissions",
        "tool_name": tool,
        "tool_input": {"pattern": "fn main"},
        "tool_use_id": "toolu_01",
    })
}

// =============================================================================
// initialize
// =============================================================================

#[tokio::test]
async fn initialize_registers_hooks_sdk_servers_and_extra_fields() {
    let mut hooks = HashMap::new();
    hooks.insert(
        HookEvent::PreToolUse,
        vec![HookMatcher {
            matcher: Some("Grep|Glob".into()),
            hooks: vec![
                hook(|_, _| HookJsonOutput::empty()),
                hook(|_, _| HookJsonOutput::empty()),
            ],
            timeout: Some(30.0),
        }],
    );
    hooks.insert(
        HookEvent::SessionStart,
        vec![HookMatcher {
            matcher: None,
            hooks: vec![hook(|_, _| HookJsonOutput::empty())],
            timeout: None,
        }],
    );
    let server = create_sdk_mcp_server("eo", "1.0.0", vec![]);
    let options = ClaudeAgentOptions::builder()
        .hooks(hooks)
        .mcp_servers(McpServers::Dict(HashMap::from([(
            "eo".to_string(),
            McpServerConfig::Sdk(server),
        )])))
        .build();

    let (mut client, _cli, request) = connect(
        |c| {
            c.set_initialize_field("promptSuggestions", json!(true));
            c.set_initialize_field("subtype", json!("not-allowed-to-override"));
        },
        options,
    )
    .await;

    assert_eq!(request["subtype"], "initialize");
    let pre = &request["hooks"]["PreToolUse"][0];
    assert_eq!(pre["matcher"], "Grep|Glob");
    assert_eq!(pre["timeout"], 30.0);
    assert_eq!(pre["hookCallbackIds"].as_array().unwrap().len(), 2);
    let session = &request["hooks"]["SessionStart"][0];
    assert_eq!(session["matcher"], Value::Null);
    assert_eq!(session["hookCallbackIds"].as_array().unwrap().len(), 1);
    // Every callback id is distinct.
    let mut ids: Vec<&str> = pre["hookCallbackIds"]
        .as_array()
        .unwrap()
        .iter()
        .chain(session["hookCallbackIds"].as_array().unwrap())
        .map(|v| v.as_str().unwrap())
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 3);
    // SDK servers reach the CLI through `--mcp-config` (the transport), not `initialize`.
    assert!(request.get("sdkMcpServers").is_none());
    assert_eq!(request["promptSuggestions"], true);

    // The answer's payload is what get_server_info and the typed readers see.
    let info = client.get_server_info().unwrap();
    assert_eq!(info["output_style"], "default");
    let sender = client.sender().unwrap();
    let models = client.supported_models().unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[1].value, "opus");
    assert_eq!(models[1].supports_effort, Some(true));
    assert_eq!(sender.supported_commands().unwrap()[0]["name"], "review");
    assert_eq!(sender.supported_agents().unwrap()[0]["name"], "Explore");
    assert_eq!(sender.account_info().unwrap()["subscriptionType"], "max");
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn initialize_without_hooks_sends_null_hooks() {
    let (mut client, _cli, request) = connect(|_| {}, ClaudeAgentOptions::default()).await;
    assert_eq!(request, json!({"subtype": "initialize", "hooks": null}));
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn initialize_error_fails_connect() {
    let (transport, cli) = Cli::pair();
    let mut client = ClaudeClient::with_transport(transport, ClaudeAgentOptions::default());
    let connecting =
        tokio::spawn(async move { client.connect_with_transport_and_initialize().await });
    let (id, _) = cli.control_request("initialize").await;
    cli.fail(&id, "not logged in");
    let err = connecting.await.unwrap().unwrap_err().to_string();
    assert!(err.contains("not logged in"), "{err}");
    assert!(err.contains("initialize"), "{err}");
}

#[tokio::test]
async fn reinitialize_resends_the_same_request_and_refreshes_the_answer() {
    let mut hooks = HashMap::new();
    hooks.insert(
        HookEvent::PreToolUse,
        vec![HookMatcher {
            matcher: None,
            hooks: vec![hook(|_, _| HookJsonOutput::empty())],
            timeout: None,
        }],
    );
    let (mut client, cli, first) =
        connect(|_| {}, ClaudeAgentOptions::builder().hooks(hooks).build()).await;
    let sender = client.sender().unwrap();
    let call = tokio::spawn({
        let sender = sender.clone();
        async move { sender.reinitialize().await }
    });
    let (id, again) = cli.control_request("initialize").await;
    assert_eq!(again, first, "the same callback ids, not new ones");
    let mut fresh = init_answer();
    fresh["output_style"] = json!("explanatory");
    cli.succeed(&id, fresh);
    assert_eq!(call.await.unwrap().unwrap()["output_style"], "explanatory");
    assert_eq!(
        sender.initialization_result().unwrap()["output_style"],
        "explanatory"
    );
    client.disconnect().await.unwrap();
}

// =============================================================================
// Concurrent send and receive, steering
// =============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn steering_mid_stream_while_another_task_reads() {
    let (mut client, cli) = plain().await;
    let (sender, mut stream) = client.split().unwrap();

    // The reader runs on its own task and reports each message as it arrives.
    let (seen_tx, mut seen_rx) = mpsc::unbounded_channel::<Message>();
    let reader = tokio::spawn(async move {
        let mut count = 0;
        while let Some(message) = stream.next().await {
            let message = message.expect("parse");
            let done = matches!(message, Message::Result(_));
            let _ = seen_tx.send(message);
            count += 1;
            if done {
                break;
            }
        }
        count
    });

    sender
        .send(UserInput::text("refactor the parser"))
        .await
        .unwrap();
    let prompt = cli.read().await;
    assert_eq!(prompt["message"]["content"], "refactor the parser");
    assert!(prompt.get("priority").is_none());

    cli.send(SystemMessageBuilder::new().session_id("s-1").build_json());
    cli.send(
        AssistantMessageBuilder::new()
            .text("Reading the parser")
            .build_json(),
    );
    // The reader is mid-turn: it has seen messages and not the result.
    assert!(matches!(seen_rx.recv().await, Some(Message::System(_))));
    assert!(matches!(seen_rx.recv().await, Some(Message::Assistant(_))));

    // Steer from yet another task while the reader is parked on the stream.
    let steerer = sender.clone();
    tokio::spawn(async move { steerer.steer("keep the public API unchanged").await })
        .await
        .unwrap()
        .unwrap();
    let steer = cli.read().await;
    assert_eq!(
        steer,
        json!({
            "type": "user",
            "message": {"role": "user", "content": [{"type": "text", "text": "keep the public API unchanged"}]},
            "parent_tool_use_id": null,
            "session_id": "default",
            "priority": "next",
            "shouldQuery": false,
        })
    );

    // And the borrowing API can send too while the stream is out.
    client.query("one more thing").await.unwrap();
    assert_eq!(cli.read().await["message"]["content"], "one more thing");

    cli.send(AssistantMessageBuilder::new().text("Done").build_json());
    cli.send(ResultMessageBuilder::new().build_json());
    assert_eq!(reader.await.unwrap(), 4);
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn priorities_and_should_query_serialise_as_the_cli_reads_them() {
    let (mut client, cli) = plain().await;
    let sender = client.sender().unwrap();
    for (priority, wire) in [
        (MessagePriority::Now, "now"),
        (MessagePriority::Next, "next"),
        (MessagePriority::Later, "later"),
    ] {
        sender
            .send(
                UserInput::text("x")
                    .with_priority(priority)
                    .with_should_query(true),
            )
            .await
            .unwrap();
        let line = cli.read().await;
        assert_eq!(line["priority"], wire);
        assert_eq!(line["shouldQuery"], true);
    }
    sender
        .send(
            UserInput::text("y")
                .with_uuid("u-7")
                .client_composed()
                .with_session_id(""),
        )
        .await
        .unwrap();
    let line = cli.read().await;
    assert_eq!(line["uuid"], "u-7");
    assert_eq!(line["client_composed"], true);
    assert_eq!(line["session_id"], "");
    client.disconnect().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_concurrent_senders_write_whole_lines() {
    let (mut client, cli) = plain().await;
    let sender = client.sender().unwrap();
    let mut tasks = Vec::new();
    for i in 0..32 {
        let sender = sender.clone();
        tasks.push(tokio::spawn(async move {
            sender.steer(format!("note {i}")).await
        }));
    }
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    let mut seen = Vec::new();
    for _ in 0..32 {
        let line = cli.read().await;
        seen.push(
            line["message"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 32);
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn keep_alive_is_dropped_and_read_errors_do_not_end_the_stream() {
    let (mut client, cli) = plain().await;
    let mut stream = client.message_stream();
    cli.send(json!({"type": "keep_alive"}));
    cli.send_error(ClaudeError::Transport("a line that was not JSON".into()));
    cli.send(ResultMessageBuilder::new().build_json());
    let first = stream.next().await.unwrap();
    assert!(first.unwrap_err().to_string().contains("not JSON"));
    assert!(matches!(stream.next().await, Some(Ok(Message::Result(_)))));
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn host_only_session_state_frames_are_consumed_and_recorded() {
    let (mut client, cli) = plain().await;
    let sender = client.sender().unwrap();
    let mut stream = client.message_stream();
    assert_eq!(sender.session_state(), None);
    cli.send(
        json!({"type": "system", "subtype": "session_state_changed", "state": "running",
        "sdk_host_only": true, "session_id": "s", "uuid": "u1"}),
    );
    cli.send(
        json!({"type": "system", "subtype": "session_state_changed", "state": "idle",
        "sdk_host_only": true, "session_id": "s", "uuid": "u2"}),
    );
    cli.send(ResultMessageBuilder::new().build_json());
    // The host-only frames never reach the caller; the result is the first message.
    assert!(matches!(stream.next().await, Some(Ok(Message::Result(_)))));
    assert_eq!(sender.session_state().as_deref(), Some("idle"));

    // A frame the caller asked for (not host-only) still comes through.
    cli.send(
        json!({"type": "system", "subtype": "session_state_changed", "state": "running",
        "session_id": "s", "uuid": "u3"}),
    );
    cli.send(ResultMessageBuilder::new().build_json());
    let first = stream.next().await.unwrap();
    assert!(
        !matches!(first, Ok(Message::Result(_))),
        "the unmarked frame must pass through"
    );
    assert!(matches!(stream.next().await, Some(Ok(Message::Result(_)))));
    assert_eq!(sender.session_state().as_deref(), Some("running"));
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn the_stream_ends_when_the_cli_output_ends() {
    let (mut client, cli) = plain().await;
    let mut stream = client.message_stream();
    cli.send(AssistantMessageBuilder::new().text("bye").build_json());
    cli.exit();
    assert!(matches!(
        stream.next().await,
        Some(Ok(Message::Assistant(_)))
    ));
    assert!(
        tokio::time::timeout(WAIT, stream.next())
            .await
            .unwrap()
            .is_none(),
        "the stream must end, not hang"
    );
    assert!(client.sender().unwrap().is_finished());
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn response_stream_stops_after_one_result() {
    let (mut client, cli) = plain().await;
    cli.send(AssistantMessageBuilder::new().text("a").build_json());
    cli.send(ResultMessageBuilder::new().build_json());
    cli.send(
        AssistantMessageBuilder::new()
            .text("next turn")
            .build_json(),
    );
    let turn: Vec<_> = client.response_stream().collect().await;
    assert_eq!(turn.len(), 2);
    let next = client.message_stream().next().await.unwrap().unwrap();
    assert!(matches!(next, Message::Assistant(_)));
    client.disconnect().await.unwrap();
}

// =============================================================================
// interrupt
// =============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupt_mid_stream_returns_the_receipt() {
    let (mut client, cli) = plain().await;
    let (sender, mut stream) = client.split().unwrap();
    let reader = tokio::spawn(async move {
        let mut kinds = Vec::new();
        while let Some(Ok(message)) = stream.next().await {
            let done = matches!(message, Message::Result(_));
            kinds.push(done);
            if done {
                break;
            }
        }
        kinds
    });
    cli.send(AssistantMessageBuilder::new().text("working").build_json());

    let interrupting = tokio::spawn({
        let sender = sender.clone();
        async move { sender.interrupt_with_receipt(false).await }
    });
    let (id, request) = cli.control_request("interrupt").await;
    assert_eq!(request, json!({"subtype": "interrupt"}));
    cli.succeed(&id, json!({"still_queued": ["u-1", "u-2"]}));
    let receipt = interrupting.await.unwrap().unwrap().expect("a receipt");
    assert_eq!(receipt.still_queued, vec!["u-1", "u-2"]);
    assert_eq!(receipt.cancelled, None);

    cli.send(
        ResultMessageBuilder::new()
            .subtype("error_during_execution")
            .error()
            .build_json(),
    );
    assert_eq!(reader.await.unwrap(), vec![false, true]);
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn interrupt_cancel_queued_and_old_cli_without_receipt() {
    let (client, cli) = plain().await;
    let sender = client.sender().unwrap();

    let call = tokio::spawn({
        let sender = sender.clone();
        async move { sender.interrupt_with_receipt(true).await }
    });
    let (id, request) = cli.control_request("interrupt").await;
    assert_eq!(
        request,
        json!({"subtype": "interrupt", "cancel_queued": true})
    );
    cli.succeed(&id, json!({"still_queued": [], "cancelled": ["u-3"]}));
    let receipt = call.await.unwrap().unwrap().unwrap();
    assert_eq!(receipt.cancelled, Some(vec!["u-3".to_string()]));

    // An older CLI answers with an empty success: no receipt, and the plain call is fine.
    let call = tokio::spawn({
        let sender = sender.clone();
        async move { sender.interrupt_with_receipt(false).await }
    });
    let (id, _) = cli.control_request("interrupt").await;
    cli.succeed(&id, json!({}));
    assert_eq!(call.await.unwrap().unwrap(), None);

    let call = tokio::spawn(async move { client.interrupt().await.map(|_| client) });
    let (id, _) = cli.control_request("interrupt").await;
    cli.send(
        json!({"type": "control_response", "response": {"subtype": "success", "request_id": id}}),
    );
    let mut client = call.await.unwrap().unwrap();
    client.disconnect().await.unwrap();
}

// =============================================================================
// Every control request, its wire shape and its answer
// =============================================================================

#[tokio::test]
async fn each_control_request_has_the_cli_shape_and_reads_its_answer() {
    let (mut client, cli) = plain().await;
    let s = client.sender().unwrap();

    macro_rules! exchange {
        ($call:expr, $expected:expr, $answer:expr) => {{
            let s = s.clone();
            let call = tokio::spawn(async move {
                let s = s;
                $call(s).await
            });
            let expected: Value = $expected;
            let (id, request) = cli
                .control_request(expected["subtype"].as_str().unwrap())
                .await;
            assert_eq!(request, expected);
            cli.succeed(&id, $answer);
            call.await.unwrap().expect("control request failed")
        }};
    }

    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.set_model(Some("opus")).await },
        json!({"subtype": "set_model", "model": "opus"}),
        json!({})
    );
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.set_model(None).await },
        json!({"subtype": "set_model", "model": null}),
        json!({})
    );
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move {
            s.set_permission_mode(PermissionMode::BypassPermissions)
                .await
        },
        json!({"subtype": "set_permission_mode", "mode": "bypassPermissions"}),
        json!({})
    );
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move {
            s.set_permission_mode(PermissionMode::AcceptEdits).await
        },
        json!({"subtype": "set_permission_mode", "mode": "acceptEdits"}),
        json!({})
    );
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.set_permission_mode_str("dontAsk").await },
        json!({"subtype": "set_permission_mode", "mode": "dontAsk"}),
        json!({})
    );
    let status = exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.mcp_server_status().await },
        json!({"subtype": "mcp_status"}),
        json!({"mcpServers": [
            {"name": "eo", "status": "connected", "serverInfo": {"name": "eo", "version": "2.0.0"}},
            {"name": "github", "status": "needs-auth", "scope": "user"},
            {"name": "broken", "status": "failed", "error": "spawn ENOENT"}
        ]})
    );
    assert_eq!(status.len(), 3);
    assert_eq!(status[0].server_info.as_ref().unwrap().version, "2.0.0");
    assert_eq!(status[1].status, "needs-auth");
    assert_eq!(status[1].extra["scope"], "user");
    assert_eq!(status[2].error.as_deref(), Some("spawn ENOENT"));
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move {
            s.set_max_thinking_tokens(Some(8000), Some(Some("summarized")))
                .await
        },
        json!({"subtype": "set_max_thinking_tokens", "max_thinking_tokens": 8000, "thinking_display": "summarized"}),
        json!({})
    );
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move {
            s.set_max_thinking_tokens(None, None).await
        },
        json!({"subtype": "set_max_thinking_tokens", "max_thinking_tokens": null}),
        json!({})
    );
    let usage = exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.get_context_usage(Some("summary")).await },
        json!({"subtype": "get_context_usage", "detail": "summary"}),
        json!({"totalTokens": 1234})
    );
    assert_eq!(usage["totalTokens"], 1234);
    let rewind = exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.rewind_files("u-9", Some(true)).await },
        json!({"subtype": "rewind_files", "user_message_id": "u-9", "dry_run": true}),
        json!({"canRewind": true, "filesChanged": ["a.rs"]})
    );
    assert_eq!(rewind["canRewind"], true);
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.reconnect_mcp_server("eo").await },
        json!({"subtype": "mcp_reconnect", "serverName": "eo"}),
        json!({})
    );
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.toggle_mcp_server("eo", false).await },
        json!({"subtype": "mcp_toggle", "serverName": "eo", "enabled": false}),
        json!({})
    );
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.stop_task("task-1").await },
        json!({"subtype": "stop_task", "task_id": "task-1"}),
        json!({})
    );
    let backgrounded = exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.background_tasks(Some("toolu_2")).await },
        json!({"subtype": "background_tasks", "tool_use_id": "toolu_2"}),
        json!({"backgrounded": false})
    );
    assert!(!backgrounded);
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move {
            s.apply_flag_settings(json!({"effortLevel": "high"})).await
        },
        json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": "high"}}),
        json!({})
    );
    let cancelled = exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move { s.cancel_async_message("u-4").await },
        json!({"subtype": "cancel_async_message", "message_uuid": "u-4"}),
        json!({"cancelled": true})
    );
    assert!(cancelled);
    exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move {
            s.seed_read_state("/repo/a.rs", 1_700_000_000_000).await
        },
        json!({"subtype": "seed_read_state", "path": "/repo/a.rs", "mtime": 1_700_000_000_000u64}),
        json!({})
    );
    let raw = exchange!(
        |s: claude_agent_sdk_rs::ClaudeSender| async move {
            s.control_request(json!({"subtype": "reload_skills"})).await
        },
        json!({"subtype": "reload_skills"}),
        json!({"skills": []})
    );
    assert_eq!(raw, json!({"skills": []}));

    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn the_original_client_methods_send_the_same_requests() {
    let (client, cli) = plain().await;
    let client = Arc::new(client);
    let c = Arc::clone(&client);
    let call = tokio::spawn(async move { c.set_model(Some("sonnet")).await });
    let (id, request) = cli.control_request("set_model").await;
    assert_eq!(request["model"], "sonnet");
    cli.succeed(&id, json!({}));
    call.await.unwrap().unwrap();

    let c = Arc::clone(&client);
    let call = tokio::spawn(async move { c.set_permission_mode(PermissionMode::Plan).await });
    let (id, request) = cli.control_request("set_permission_mode").await;
    assert_eq!(request["mode"], "plan");
    cli.succeed(&id, json!({}));
    call.await.unwrap().unwrap();

    let c = Arc::clone(&client);
    let call = tokio::spawn(async move { c.mcp_server_status().await });
    let (id, _) = cli.control_request("mcp_status").await;
    cli.succeed(&id, json!({"mcpServers": []}));
    assert!(call.await.unwrap().unwrap().is_empty());

    let c = Arc::clone(&client);
    let call = tokio::spawn(async move { c.rewind_files("u-1").await });
    let (id, request) = cli.control_request("rewind_files").await;
    assert_eq!(
        request,
        json!({"subtype": "rewind_files", "user_message_id": "u-1"})
    );
    cli.succeed(&id, json!({}));
    call.await.unwrap().unwrap();

    let mut client = Arc::into_inner(client).unwrap();
    client.disconnect().await.unwrap();
}

// =============================================================================
// Correlation, errors, timeouts
// =============================================================================

#[tokio::test]
async fn answers_out_of_order_reach_the_request_they_answer() {
    let (mut client, cli) = plain().await;
    let s = client.sender().unwrap();
    let first = tokio::spawn({
        let s = s.clone();
        async move { s.get_context_usage(None).await }
    });
    let (first_id, _) = cli.control_request("get_context_usage").await;
    let second = tokio::spawn({
        let s = s.clone();
        async move { s.control_request(json!({"subtype": "get_settings"})).await }
    });
    let (second_id, _) = cli.control_request("get_settings").await;
    assert_ne!(first_id, second_id);

    cli.succeed(&second_id, json!({"which": "second"}));
    cli.succeed("req_unknown", json!({"which": "nobody"}));
    cli.succeed(&first_id, json!({"which": "first"}));
    assert_eq!(first.await.unwrap().unwrap()["which"], "first");
    assert_eq!(second.await.unwrap().unwrap()["which"], "second");
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn an_error_answer_is_an_error() {
    let (mut client, cli) = plain().await;
    let s = client.sender().unwrap();
    let call = tokio::spawn(async move { s.set_model(Some("nope")).await });
    let (id, _) = cli.control_request("set_model").await;
    cli.fail(&id, "Unknown model: nope");
    let err = call.await.unwrap().unwrap_err();
    assert!(matches!(err, ClaudeError::ControlProtocol(_)));
    let text = err.to_string();
    assert!(
        text.contains("Unknown model: nope") && text.contains("set_model"),
        "{text}"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn an_unanswered_request_times_out_and_a_late_answer_is_ignored() {
    let (mut client, cli, _) = connect(
        |c| c.set_control_timeout(Duration::from_millis(150)),
        ClaudeAgentOptions::default(),
    )
    .await;
    let s = client.sender().unwrap();
    let started = std::time::Instant::now();
    let call = tokio::spawn({
        let s = s.clone();
        async move { s.interrupt().await }
    });
    let (id, _) = cli.control_request("interrupt").await;
    let err = call.await.unwrap().unwrap_err().to_string();
    assert!(
        err.contains("timeout") && err.contains("interrupt"),
        "{err}"
    );
    assert!(started.elapsed() < Duration::from_secs(2));

    // The late answer finds nobody waiting; the session carries on.
    cli.succeed(&id, json!({}));
    let call = tokio::spawn(async move { s.set_model(None).await });
    let (id, _) = cli.control_request("set_model").await;
    cli.succeed(&id, json!({}));
    call.await.unwrap().unwrap();
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn a_request_pending_when_the_cli_exits_fails_at_once() {
    let (mut client, cli) = plain().await;
    let s = client.sender().unwrap();
    let call = tokio::spawn({
        let s = s.clone();
        async move { s.mcp_server_status().await }
    });
    cli.control_request("mcp_status").await;
    cli.exit();
    let err = tokio::time::timeout(Duration::from_secs(2), call)
        .await
        .expect("must not wait for the 60s timeout")
        .unwrap()
        .unwrap_err()
        .to_string();
    assert!(err.contains("ended before it answered"), "{err}");

    // And a request sent afterwards fails without being sent.
    let err = s.set_model(None).await.unwrap_err().to_string();
    assert!(err.contains("ended before it answered"), "{err}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn not_connected_is_an_error_everywhere() {
    let client = ClaudeClient::new(ClaudeAgentOptions::default());
    assert!(client.sender().is_err());
    assert!(client.steer("x").await.is_err());
    assert!(client.supported_models().is_err());
    assert!(client.message_stream().next().await.unwrap().is_err());
}

// =============================================================================
// Hooks
// =============================================================================

async fn connect_with_hook(
    event: HookEvent,
    matcher: Option<&str>,
    callback: HookCallback,
) -> (ClaudeClient, Cli, String) {
    let mut hooks = HashMap::new();
    hooks.insert(
        event,
        vec![HookMatcher {
            matcher: matcher.map(String::from),
            hooks: vec![callback],
            timeout: None,
        }],
    );
    let (client, cli, request) =
        connect(|_| {}, ClaudeAgentOptions::builder().hooks(hooks).build()).await;
    let id = request["hooks"][event.as_str()][0]["hookCallbackIds"][0]
        .as_str()
        .unwrap()
        .to_string();
    (client, cli, id)
}

#[tokio::test]
async fn pre_tool_use_hook_answers_with_additional_context() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_in_hook = Arc::clone(&seen);
    let callback = hook(move |input, tool_use_id| {
        let HookInput::PreToolUse(pre) = input else {
            return HookJsonOutput::empty();
        };
        seen_in_hook.lock().unwrap().push((
            pre.tool_name.clone(),
            pre.tool_use_id.clone(),
            tool_use_id,
        ));
        HookJsonOutput::pre_tool_use_context(format!(
            "Prefer mcp__repo__search over {}",
            pre.tool_name
        ))
    });
    let (mut client, cli, callback_id) =
        connect_with_hook(HookEvent::PreToolUse, Some("Grep"), callback).await;

    cli.ask(
        "cli-1",
        json!({
            "subtype": "hook_callback",
            "callback_id": callback_id,
            "input": pre_tool_use_input("Grep"),
            "tool_use_id": "toolu_01",
        }),
    );
    let answer = cli.answer("cli-1").await;
    assert_eq!(
        answer,
        json!({
            "subtype": "success",
            "request_id": "cli-1",
            "response": {"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "additionalContext": "Prefer mcp__repo__search over Grep"
            }}
        })
    );
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        &[(
            "Grep".to_string(),
            Some("toolu_01".to_string()),
            Some("toolu_01".to_string())
        )]
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn hook_outputs_serialise_exactly() {
    let callback = hook(|input, _| match input {
        HookInput::PreToolUse(pre) if pre.tool_name == "Bash" => {
            HookJsonOutput::pre_tool_use_deny("EO refused this call")
        }
        HookInput::PreToolUse(_) => HookJsonOutput::empty(),
        _ => HookJsonOutput::Raw(json!({"continue": false, "stopReason": "raw"})),
    });
    let (mut client, cli, id) = connect_with_hook(HookEvent::PreToolUse, None, callback).await;

    cli.ask(
        "a",
        json!({"subtype": "hook_callback", "callback_id": id, "input": pre_tool_use_input("Bash")}),
    );
    assert_eq!(
        cli.answer("a").await["response"],
        json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "EO refused this call"
        }})
    );
    cli.ask(
        "b",
        json!({"subtype": "hook_callback", "callback_id": id, "input": pre_tool_use_input("Read")}),
    );
    assert_eq!(cli.answer("b").await["response"], json!({}));
    cli.ask("c", json!({"subtype": "hook_callback", "callback_id": id, "input": {"hook_event_name": "Stop"}}));
    assert_eq!(
        cli.answer("c").await["response"],
        json!({"continue": false, "stopReason": "raw"})
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn a_hook_for_an_event_without_a_type_gets_the_whole_input() {
    let got = Arc::new(std::sync::Mutex::new(None));
    let got_in_hook = Arc::clone(&got);
    let callback = hook(move |input, _| {
        *got_in_hook.lock().unwrap() = Some((input.hook_event_name().to_string(), input));
        HookJsonOutput::empty()
    });
    let (mut client, cli, id) = connect_with_hook(HookEvent::CwdChanged, None, callback).await;
    let input = json!({"hook_event_name": "CwdChanged", "session_id": "s", "old_cwd": "/a", "new_cwd": "/b"});
    cli.ask(
        "x",
        json!({"subtype": "hook_callback", "callback_id": id, "input": input}),
    );
    assert_eq!(cli.answer("x").await["subtype"], "success");
    let (name, received) = got.lock().unwrap().take().unwrap();
    assert_eq!(name, "CwdChanged");
    assert!(matches!(received, HookInput::Other(ref v) if v == &input));
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn every_cli_request_is_answered_even_when_it_cannot_be_served() {
    let (mut client, cli, _id) = connect_with_hook(
        HookEvent::PreToolUse,
        None,
        hook(|_, _| HookJsonOutput::empty()),
    )
    .await;

    cli.ask(
        "1",
        json!({"subtype": "hook_callback", "callback_id": "hook_999", "input": {}}),
    );
    let answer = cli.answer("1").await;
    assert_eq!(answer["subtype"], "error");
    assert!(answer["error"].as_str().unwrap().contains("hook_999"));

    cli.ask(
        "2",
        json!({"subtype": "request_user_dialog", "dialog_kind": "x"}),
    );
    let answer = cli.answer("2").await;
    assert_eq!(answer["subtype"], "error");
    assert!(
        answer["error"]
            .as_str()
            .unwrap()
            .contains("request_user_dialog")
    );

    cli.ask(
        "3",
        json!({"subtype": "can_use_tool", "tool_name": "Bash", "input": {}}),
    );
    let answer = cli.answer("3").await;
    assert_eq!(answer["subtype"], "error");
    assert!(answer["error"].as_str().unwrap().contains("canUseTool"));

    cli.ask("4", json!({"no_subtype": true}));
    assert_eq!(cli.answer("4").await["subtype"], "error");
    client.disconnect().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_hook_does_not_stall_the_stream_and_can_be_cancelled() {
    let slow: HookCallback = Arc::new(|_, _, _| {
        Box::pin(async {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            HookJsonOutput::empty()
        }) as BoxFuture<'static, HookJsonOutput>
    });
    let (mut client, cli, id) = connect_with_hook(HookEvent::PreToolUse, None, slow).await;
    let mut stream = client.message_stream();

    cli.ask(
        "slow-1",
        json!({"subtype": "hook_callback", "callback_id": id, "input": pre_tool_use_input("Grep")}),
    );
    // Messages keep flowing while the hook runs.
    cli.send(
        AssistantMessageBuilder::new()
            .text("still streaming")
            .build_json(),
    );
    let next = tokio::time::timeout(WAIT, stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(next, Message::Assistant(_)));

    // The CLI gives up on the hook: no answer is written for it.
    cli.send(json!({"type": "control_cancel_request", "request_id": "slow-1"}));
    cli.read_nothing(Duration::from_millis(300)).await;

    // Control requests still work afterwards.
    let s = client.sender().unwrap();
    let call = tokio::spawn(async move { s.stop_task("t").await });
    let (rid, _) = cli.control_request("stop_task").await;
    cli.succeed(&rid, json!({}));
    call.await.unwrap().unwrap();
    client.disconnect().await.unwrap();
}

// =============================================================================
// Permission prompts (can_use_tool)
// =============================================================================

#[tokio::test]
async fn can_use_tool_allow_and_deny_answer_in_the_cli_shape() {
    let contexts = Arc::new(std::sync::Mutex::new(Vec::<ToolPermissionContext>::new()));
    let recorded = Arc::clone(&contexts);
    let callback: claude_agent_sdk_rs::CanUseToolCallback = Arc::new(move |tool, input, ctx| {
        recorded.lock().unwrap().push(ctx);
        Box::pin(async move {
            match tool.as_str() {
                "Read" => PermissionResult::Allow(PermissionResultAllow::default()),
                "Edit" => PermissionResult::Allow(PermissionResultAllow {
                    updated_input: Some(json!({"path": "/safe", "was": input})),
                    updated_permissions: None,
                }),
                _ => PermissionResult::Deny(PermissionResultDeny {
                    message: "not here".into(),
                    interrupt: true,
                }),
            }
        }) as BoxFuture<'static, PermissionResult>
    });
    let (mut client, cli, _) = connect(
        |_| {},
        ClaudeAgentOptions::builder().can_use_tool(callback).build(),
    )
    .await;

    cli.ask("p1", json!({
        "subtype": "can_use_tool", "tool_name": "Read", "input": {"path": "/x"},
        "tool_use_id": "toolu_9", "blocked_path": "/x", "decision_reason": "outside cwd",
        "permission_suggestions": [{"type": "addDirectories", "directories": ["/x"], "destination": "session"}]
    }));
    assert_eq!(
        cli.answer("p1").await["response"],
        json!({"behavior": "allow", "updatedInput": {"path": "/x"}})
    );
    cli.ask(
        "p2",
        json!({"subtype": "can_use_tool", "tool_name": "Edit", "input": {"path": "/y"}}),
    );
    assert_eq!(
        cli.answer("p2").await["response"],
        json!({"behavior": "allow", "updatedInput": {"path": "/safe", "was": {"path": "/y"}}})
    );
    cli.ask(
        "p3",
        json!({"subtype": "can_use_tool", "tool_name": "Bash", "input": {}}),
    );
    assert_eq!(
        cli.answer("p3").await["response"],
        json!({"behavior": "deny", "message": "not here", "interrupt": true})
    );

    let first = contexts.lock().unwrap()[0].clone();
    assert_eq!(first.tool_use_id.as_deref(), Some("toolu_9"));
    assert_eq!(first.blocked_path.as_deref(), Some("/x"));
    assert_eq!(first.decision_reason.as_deref(), Some("outside cwd"));
    assert_eq!(first.suggestions.len(), 1);
    assert_eq!(first.raw_request["tool_name"], "Read");
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn can_use_tool_refuses_a_permission_prompt_tool_alongside_it() {
    let callback: claude_agent_sdk_rs::CanUseToolCallback = Arc::new(|_, _, _| {
        Box::pin(async { PermissionResult::Allow(PermissionResultAllow::default()) })
            as BoxFuture<'static, PermissionResult>
    });
    let mut client = ClaudeClient::new(
        ClaudeAgentOptions::builder()
            .can_use_tool(callback)
            .permission_prompt_tool_name("mcp__eo__approve".to_string())
            .build(),
    );
    let err = client.connect().await.unwrap_err();
    assert!(matches!(err, ClaudeError::InvalidConfig(_)), "{err}");
}

// =============================================================================
// In-process MCP servers (mcp_message)
// =============================================================================

#[tokio::test]
async fn mcp_messages_reach_the_in_process_server() {
    let echo = tool!(
        "echo",
        "Echo the input",
        json!({"type": "object", "properties": {"text": {"type": "string"}}}),
        |args: Value| async move {
            Ok(ToolResult {
                content: vec![claude_agent_sdk_rs::McpToolResultContent::Text {
                    text: args["text"].as_str().unwrap_or_default().to_string(),
                }],
                is_error: false,
            })
        }
    );
    let server = create_sdk_mcp_server("eo", "1.0.0", vec![echo]);
    let options = ClaudeAgentOptions::builder()
        .mcp_servers(McpServers::Dict(HashMap::from([(
            "eo".to_string(),
            McpServerConfig::Sdk(server),
        )])))
        .build();
    let (mut client, cli, _) = connect(|_| {}, options).await;

    cli.ask(
        "m1",
        json!({"subtype": "mcp_message", "server_name": "eo",
        "message": {"jsonrpc": "2.0", "id": 1, "method": "tools/list"}}),
    );
    let answer = cli.answer("m1").await;
    assert_eq!(
        answer["response"]["mcp_response"]["result"]["tools"][0]["name"],
        "echo"
    );

    cli.ask(
        "m2",
        json!({"subtype": "mcp_message", "server_name": "eo",
        "message": {"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                    "params": {"name": "echo", "arguments": {"text": "hello"}}}}),
    );
    let answer = cli.answer("m2").await;
    assert_eq!(
        answer["response"]["mcp_response"]["result"]["content"][0]["text"],
        "hello"
    );

    cli.ask(
        "m3",
        json!({"subtype": "mcp_message", "server_name": "eo",
        "message": {"jsonrpc": "2.0", "method": "notifications/initialized"}}),
    );
    assert_eq!(
        cli.answer("m3").await["response"]["mcp_response"],
        json!({"jsonrpc": "2.0", "result": {}})
    );

    cli.ask(
        "m4",
        json!({"subtype": "mcp_message", "server_name": "missing",
        "message": {"jsonrpc": "2.0", "id": 4, "method": "tools/list"}}),
    );
    let answer = cli.answer("m4").await;
    assert_eq!(answer["subtype"], "success");
    assert_eq!(answer["response"]["mcp_response"]["error"]["code"], -32601);
    assert_eq!(answer["response"]["mcp_response"]["id"], 4);

    cli.ask(
        "m5",
        json!({"subtype": "mcp_message", "server_name": "eo",
        "message": {"jsonrpc": "2.0", "id": 5, "method": "resources/list"}}),
    );
    let answer = cli.answer("m5").await;
    assert_eq!(answer["response"]["mcp_response"]["error"]["code"], -32603);
    client.disconnect().await.unwrap();
}

// =============================================================================
// Streaming input (a prompt that is a stream of user messages)
// =============================================================================

#[tokio::test]
async fn streaming_input_without_callbacks_closes_stdin_once_written() {
    let (client, cli) = plain().await;
    let input = futures::stream::iter(vec![UserInput::text("one"), UserInput::text("two")]);
    let mut query = StreamingQuery::from_client(client, input).unwrap();

    assert_eq!(cli.read().await["message"]["content"], "one");
    assert_eq!(cli.read().await["message"]["content"], "two");
    assert_eq!(cli.read().await, json!({"__stdin_closed": true}));

    cli.send(ResultMessageBuilder::new().build_json());
    cli.exit();
    let messages: Vec<_> = (&mut query).collect().await;
    assert_eq!(messages.len(), 1);
    assert!(query.input_finished());
    query.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streaming_input_with_hooks_keeps_stdin_open_until_the_result() {
    let mut hooks = HashMap::new();
    hooks.insert(
        HookEvent::PreToolUse,
        vec![HookMatcher {
            matcher: None,
            hooks: vec![hook(|_, _| HookJsonOutput::pre_tool_use_context("ctx"))],
            timeout: None,
        }],
    );
    let (client, cli, init) =
        connect(|_| {}, ClaudeAgentOptions::builder().hooks(hooks).build()).await;
    let id = init["hooks"]["PreToolUse"][0]["hookCallbackIds"][0]
        .as_str()
        .unwrap()
        .to_string();

    let (tx, rx) = mpsc::unbounded_channel::<UserInput>();
    let input =
        futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|m| (m, rx)) });
    let mut query = StreamingQuery::from_client(client, input).unwrap();

    tx.send(UserInput::text("go")).unwrap();
    assert_eq!(cli.read().await["message"]["content"], "go");
    // Steering through the query's sender while its input is still open.
    query.sender().steer("faster").await.unwrap();
    assert_eq!(cli.read().await["priority"], "next");
    drop(tx); // the input ends

    // The hook still needs stdin: it is answered, and stdin stays open.
    cli.ask(
        "h1",
        json!({"subtype": "hook_callback", "callback_id": id, "input": pre_tool_use_input("Grep")}),
    );
    assert_eq!(cli.answer("h1").await["subtype"], "success");
    cli.read_nothing(Duration::from_millis(200)).await;

    // Only the result releases it.
    cli.send(ResultMessageBuilder::new().build_json());
    assert_eq!(cli.read().await, json!({"__stdin_closed": true}));
    assert!(matches!(query.next().await, Some(Ok(Message::Result(_)))));
    cli.exit();
    assert!(query.next().await.is_none());
    query.close().await.unwrap();
}

#[tokio::test]
async fn stream_input_can_leave_stdin_open() {
    let (mut client, cli) = plain().await;
    let sender = client.sender().unwrap();
    let written = sender
        .stream_input(futures::stream::iter(vec![UserInput::steering("a")]), false)
        .await
        .unwrap();
    assert_eq!(written, 1);
    assert_eq!(cli.read().await["shouldQuery"], false);
    cli.read_nothing(Duration::from_millis(100)).await;
    sender.end_input().await.unwrap();
    assert_eq!(cli.read().await, json!({"__stdin_closed": true}));
    client.disconnect().await.unwrap();
}
