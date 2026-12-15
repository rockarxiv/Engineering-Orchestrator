//! `CliDialect::TypeScript`, raw hooks, raw messages and raw control answers (EO-CHANGES.md,
//! "The TypeScript dialect and the raw surface").
//!
//! The command lines below are what the TypeScript SDK 0.3.329 passed a recording fake CLI for
//! the same options (`rust/eo-claude-bridge` compares the two for every options object EO's
//! suite builds). The control-protocol tests play the CLI's side over a scripted transport, as
//! `eo_control_protocol.rs` does; no `claude` binary is involved.

#![cfg(feature = "testing")]

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use claude_agent_sdk_rs::testing::Transport;
use claude_agent_sdk_rs::{
    ClaudeAgentOptions, ClaudeClient, ClaudeError, CliDialect, ControlAnswer, Effort, McpServers,
    PermissionMode, RawHookCallback, RawHookMatcher, SandboxSettings, SdkPluginConfig,
    SettingSource, Skills, SystemPrompt, SystemPromptPreset, ThinkingConfig, ThinkingDisplay,
    merge_sandbox_typescript,
};
use futures::StreamExt;
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, mpsc};

fn ts() -> ClaudeAgentOptions {
    ClaudeAgentOptions {
        cli_dialect: CliDialect::TypeScript,
        cli_path: Some("/opt/claude".into()),
        skip_version_check: true,
        ..Default::default()
    }
}

fn args(options: ClaudeAgentOptions) -> Vec<String> {
    options.to_spawn_options().unwrap().args
}

fn object(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

// =============================================================================
// The command line
// =============================================================================

#[test]
fn every_option_in_the_typescript_order_and_spelling() {
    let mut options = ts();
    options.permission_mode = Some(PermissionMode::BypassPermissions);
    options.allow_dangerously_skip_permissions = true;
    options.include_partial_messages = true;
    options.skills = Some(Skills::List(vec!["s1".into()]));
    options.setting_sources = Some(vec![SettingSource::Project, SettingSource::User]);
    options.strict_mcp_config = true;
    options.settings = Some(r#"{"enabledPlugins":{"a":false}}"#.into());
    options.system_prompt = Some(SystemPrompt::Text("You are X.".into()));
    options.output_format = Some(json!({"type": "json_schema", "schema": {"type": "object"}}));
    options.resume = Some("thr-1".into());
    options.fork_session = true;
    options.model = Some("m".into());
    options.thinking = Some(ThinkingConfig::Enabled {
        budget_tokens: Some(7),
        display: Some(ThinkingDisplay::Omitted),
    });
    options.prompt_suggestions = Some(true);
    options.effort = Some(Effort::High);
    options.max_budget_usd = Some(0.5);
    options.tools = Some(["Read"].into());
    options.persist_session = false;
    options.allowed_tools = vec!["Read".into(), "Bash".into()];
    options.mcp_servers = McpServers::Json(object(json!({"eo": {"command": "/opt/x"}})));
    options.plugins = vec![
        SdkPluginConfig::Local {
            path: "/p".into(),
            skip_mcp_discovery: true,
        },
        SdkPluginConfig::Local {
            path: "/q".into(),
            skip_mcp_discovery: false,
        },
    ];
    options.extra_args = HashMap::from([("mcp-config".to_string(), Some("/p/.mcp.json".into()))]);
    options.sandbox = Some(SandboxSettings {
        enabled: Some(true),
        ..Default::default()
    });
    options.max_turns = Some(4);
    assert_eq!(
        args(options),
        [
            "--output-format",
            "stream-json",
            "--verbose",
            "--input-format",
            "stream-json",
            "--max-thinking-tokens=7",
            "--thinking-display=omitted",
            "--effort=high",
            "--max-turns=4",
            "--max-budget-usd=0.5",
            "--model=m",
            r#"--json-schema={"type":"object"}"#,
            "--resume=thr-1",
            "--allowedTools=Read,Bash,Skill(s1)",
            "--tools=Read",
            "--mcp-config",
            r#"{"mcpServers":{"eo":{"command":"/opt/x"}}}"#,
            "--setting-sources=project,user",
            "--strict-mcp-config",
            "--permission-mode=bypassPermissions",
            "--allow-dangerously-skip-permissions",
            "--include-partial-messages",
            "--plugin-dir-no-mcp=/p",
            "--plugin-dir=/q",
            "--fork-session",
            "--no-session-persistence",
            "--mcp-config",
            "/p/.mcp.json",
            "--settings",
            r#"{"enabledPlugins":{"a":false},"sandbox":{"enabled":true,"failIfUnavailable":true}}"#,
        ]
    );
}

#[test]
fn the_rest_of_the_typescript_flags() {
    let mut options = ts();
    options.thinking = Some(ThinkingConfig::adaptive_summarized());
    options.max_thinking_tokens = Some(5);
    options.betas = vec![claude_agent_sdk_rs::SdkBeta::Context1M];
    options.permission_prompt_tool_name = Some("mcp__x__y".into());
    options.continue_conversation = true;
    options.disallowed_tools = vec!["D".into()];
    options.tools = Some(Vec::<String>::new().into());
    options.fallback_model = Some("f".into());
    options.add_dirs = vec!["/d1".into(), "/d2".into()];
    options.setting_sources = Some(vec![]);
    options.extra_args = HashMap::from([("x".to_string(), None)]);
    assert_eq!(
        &args(options)[5..],
        [
            "--thinking=adaptive",
            "--thinking-display=summarized",
            "--betas=context-1m-2025-08-07",
            "--permission-prompt-tool=mcp__x__y",
            "--continue",
            "--disallowedTools=D",
            "--tools=",
            "--setting-sources=",
            "--fallback-model=f",
            "--add-dir=/d1",
            "--add-dir=/d2",
            "--x",
        ]
    );
}

#[test]
fn nothing_the_typescript_sdk_sends_in_initialize_is_a_flag() {
    let mut options = ts();
    options.system_prompt = Some(SystemPrompt::Preset(SystemPromptPreset::with_append(
        "claude_code",
        "More.",
    )));
    options.prompt_suggestions = Some(false);
    options.agents = Some(HashMap::new());
    assert_eq!(args(options).len(), 5);
    assert_eq!(args(ts()).len(), 5, "no --system-prompt \"\" either");
}

#[test]
fn disabled_thinking_and_an_empty_json_mcp_object() {
    let mut options = ts();
    options.thinking = Some(ThinkingConfig::Disabled);
    options.mcp_servers = McpServers::Json(Map::new());
    assert_eq!(&args(options)[5..], ["--thinking=disabled"]);
}

#[test]
fn a_json_server_is_passed_as_written_and_sdk_servers_are_refused() {
    let mut options = ts();
    options.mcp_servers = McpServers::Json(object(json!({"a": {"url": "u"}})));
    assert!(args(options).contains(&r#"{"mcpServers":{"a":{"url":"u"}}}"#.to_string()));
    let mut options = ts();
    options.mcp_servers = McpServers::Json(object(json!({"a": {"type": "sdk", "name": "a"}})));
    assert!(options.to_spawn_options().is_err());
    // The Python dialect passes it the same way.
    let mut options = ts();
    options.cli_dialect = CliDialect::Python;
    options.mcp_servers = McpServers::Json(object(json!({"a": {"url": "u"}})));
    assert!(args(options).contains(&r#"{"mcpServers":{"a":{"url":"u"}}}"#.to_string()));
}

#[test]
fn the_environment_asks_for_session_state_unless_it_says_otherwise() {
    let mut options = ts();
    options.env = Some(HashMap::from([("PATH".to_string(), "/bin".to_string())]));
    let env = options.to_spawn_options().unwrap().env;
    assert_eq!(env["CLAUDE_CODE_SDK_READS_SESSION_STATE"], "1");
    assert_eq!(
        env["CLAUDE_CODE_ENTRYPOINT"], "sdk-rs",
        "the dialect does not change it"
    );
    let mut options = ts();
    options.env = Some(HashMap::from([(
        "CLAUDE_CODE_SDK_READS_SESSION_STATE".to_string(),
        "0".to_string(),
    )]));
    assert_eq!(
        options.to_spawn_options().unwrap().env["CLAUDE_CODE_SDK_READS_SESSION_STATE"],
        "0"
    );
    let mut python = ts();
    python.cli_dialect = CliDialect::Python;
    python.env = Some(HashMap::new());
    assert!(
        !python
            .to_spawn_options()
            .unwrap()
            .env
            .contains_key("CLAUDE_CODE_SDK_READS_SESSION_STATE")
    );
}

#[test]
fn sandbox_merging_follows_the_typescript_sdk() {
    let merged = |settings: Option<&str>, sandbox: Value| -> Value {
        serde_json::from_str(&merge_sandbox_typescript(settings, &object(sandbox)).unwrap())
            .unwrap()
    };
    assert_eq!(
        merged(None, json!({"enabled": true})),
        json!({"sandbox": {"enabled": true, "failIfUnavailable": true}})
    );
    assert_eq!(
        merged(None, json!({"enabled": false})),
        json!({"sandbox": {"enabled": false}})
    );
    assert_eq!(
        merged(None, json!({"enabled": true, "failIfUnavailable": false})),
        json!({"sandbox": {"enabled": true, "failIfUnavailable": false}})
    );
    assert_eq!(
        merged(
            Some(r#" {"sandbox": {"x": 1}, "b": 2} "#),
            json!({"enabled": true})
        ),
        json!({"sandbox": {"x": 1, "enabled": true, "failIfUnavailable": true}, "b": 2})
    );
    assert_eq!(
        merged(Some(r#"{"sandbox": "x"}"#), json!({})),
        json!({"sandbox": {}})
    );
    for path in ["/x/settings.json", "[1]"] {
        let error = merge_sandbox_typescript(Some(path), &object(json!({"enabled": true})))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("Cannot use both a settings file path and the sandbox option."),
            "{error}"
        );
    }
}

// =============================================================================
// The control protocol, over a scripted CLI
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
        let _ = self.stdin_tx.send(serde_json::from_str(data).unwrap());
        Ok(())
    }

    fn read_messages(&self) -> Pin<Box<dyn futures::Stream<Item = Line> + Send + '_>> {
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
        self.stdin_closed.store(true, Ordering::SeqCst);
        Ok(())
    }
}

struct Cli {
    stdin_rx: Mutex<mpsc::UnboundedReceiver<Value>>,
    stdout_tx: mpsc::UnboundedSender<Option<Line>>,
}

impl Cli {
    async fn read(&self) -> Value {
        tokio::time::timeout(Duration::from_secs(5), self.stdin_rx.lock().await.recv())
            .await
            .expect("the SDK wrote nothing in time")
            .expect("stdin channel closed")
    }

    fn send(&self, line: Value) {
        self.stdout_tx.send(Some(Ok(line))).expect("reader gone");
    }
}

/// Connect over a scripted CLI and answer `initialize`; returns the request as sent.
async fn connect(options: ClaudeAgentOptions) -> (ClaudeClient, Cli, Value) {
    let (stdin_tx, stdin_rx) = mpsc::unbounded_channel();
    let (stdout_tx, stdout_rx) = mpsc::unbounded_channel();
    let transport = Arc::new(ScriptedCli {
        stdin_tx,
        stdout_rx: Mutex::new(stdout_rx),
        stdin_closed: AtomicBool::new(false),
    });
    let cli = Cli {
        stdin_rx: Mutex::new(stdin_rx),
        stdout_tx,
    };
    let mut client = ClaudeClient::with_transport(transport, options);
    let connecting = tokio::spawn(async move {
        client.connect_with_transport_and_initialize().await?;
        Ok::<_, ClaudeError>(client)
    });
    let line = cli.read().await;
    let keys: Vec<&str> = line
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert!(keys.contains(&"request_id") && line["type"] == "control_request");
    let id = line["request_id"].as_str().unwrap().to_string();
    cli.send(json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": {"models": []}}}));
    let client = connecting.await.unwrap().expect("connect failed");
    (client, cli, line["request"].clone())
}

#[tokio::test]
async fn initialize_carries_what_the_typescript_sdk_puts_there() {
    let mut options = ts();
    options.output_format = Some(json!({"type": "json_schema", "schema": {"type": "object"}}));
    options.system_prompt = Some(SystemPrompt::Text("You are X.".into()));
    options.skills = Some(Skills::List(vec!["a".into()]));
    options.prompt_suggestions = Some(true);
    let (mut client, _cli, request) = connect(options).await;
    assert_eq!(
        request,
        json!({
            "subtype": "initialize",
            "jsonSchema": {"type": "object"},
            "systemPrompt": ["You are X."],
            "skills": ["a"],
            "promptSuggestions": true,
        })
    );
    assert!(request.get("hooks").is_none(), "no hooks, no key");
    client.disconnect().await.unwrap();

    let (mut client, _cli, request) = connect(ts()).await;
    assert_eq!(
        request,
        json!({"subtype": "initialize", "systemPrompt": [""]})
    );
    client.disconnect().await.unwrap();

    let mut options = ts();
    options.system_prompt = Some(SystemPrompt::Preset(SystemPromptPreset::with_append(
        "claude_code",
        "More.",
    )));
    options.skills = Some(Skills::All);
    let (mut client, _cli, request) = connect(options).await;
    assert_eq!(
        request,
        json!({"subtype": "initialize", "appendSystemPrompt": "More."})
    );
    client.disconnect().await.unwrap();

    // The Python dialect is as it was.
    let mut options = ts();
    options.cli_dialect = CliDialect::Python;
    let (mut client, _cli, request) = connect(options).await;
    assert_eq!(request, json!({"subtype": "initialize", "hooks": null}));
    client.disconnect().await.unwrap();
}

fn raw(
    answer: impl Fn(Value, Option<String>) -> Result<Value, String> + Send + Sync + 'static,
) -> RawHookCallback {
    let answer = Arc::new(answer);
    Arc::new(move |input, tool_use_id| {
        let answer = Arc::clone(&answer);
        Box::pin(async move { answer(input, tool_use_id) })
    })
}

#[tokio::test]
async fn raw_hooks_register_in_order_and_answer_as_written() {
    let mut options = ts();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    options.raw_hooks = Some(vec![
        (
            "PostToolUse".into(),
            vec![RawHookMatcher {
                matcher: Some("X".into()),
                hooks: vec![raw(|_, _| Ok(json!({"k": "a"})))],
                timeout: None,
            }],
        ),
        (
            "PreToolUse".into(),
            vec![
                RawHookMatcher {
                    matcher: None,
                    hooks: vec![raw(move |input, id| {
                        record.lock().unwrap().push((input, id));
                        Ok(
                            json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": "ctx"}, "z": 1, "a": 2}),
                        )
                    })],
                    timeout: Some(30.into()),
                },
                RawHookMatcher {
                    matcher: Some("Bash".into()),
                    hooks: vec![raw(|_, _| Err("hook failed".into()))],
                    timeout: None,
                },
            ],
        ),
        ("Stop".into(), vec![]),
    ]);
    let (mut client, cli, request) = connect(options).await;
    assert_eq!(
        request["hooks"],
        json!({
            "PostToolUse": [{"matcher": "X", "hookCallbackIds": ["hook_0"]}],
            "PreToolUse": [
                {"hookCallbackIds": ["hook_1"], "timeout": 30},
                {"matcher": "Bash", "hookCallbackIds": ["hook_2"]},
            ],
        })
    );

    let input =
        json!({"hook_event_name": "PreToolUse", "tool_name": "Grep", "unknown_field": [1, "x"]});
    cli.send(json!({"type": "control_request", "request_id": "cli_0", "request": {"subtype": "hook_callback", "callback_id": "hook_1", "input": input, "tool_use_id": "toolu_1"}}));
    assert_eq!(
        cli.read().await,
        json!({"type": "control_response", "response": {"subtype": "success", "request_id": "cli_0", "response": {"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": "ctx"}, "z": 1, "a": 2}}})
    );
    assert_eq!(
        seen.lock().unwrap().clone(),
        [(input, Some("toolu_1".to_string()))]
    );

    cli.send(json!({"type": "control_request", "request_id": "cli_1", "request": {"subtype": "hook_callback", "callback_id": "hook_2", "input": {}}}));
    assert_eq!(
        cli.read().await,
        json!({"type": "control_response", "response": {"subtype": "error", "request_id": "cli_1", "error": "hook failed"}})
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn an_empty_raw_hooks_list_is_an_empty_hooks_object() {
    let mut options = ts();
    options.raw_hooks = Some(vec![("PreToolUse".into(), vec![])]);
    let (mut client, _cli, request) = connect(options).await;
    assert_eq!(request["hooks"], json!({}));
    client.disconnect().await.unwrap();
}

#[tokio::test]
async fn raw_messages_raw_sends_and_raw_control_answers() {
    let (mut client, cli, _) = connect(ts()).await;
    let sender = client.sender().unwrap();
    let mut stream = client.raw_message_stream();

    let steer = json!({"type": "user", "session_id": "", "message": {"role": "user", "content": [{"type": "text", "text": "x"}]}, "parent_tool_use_id": null, "priority": "next", "shouldQuery": false});
    sender.send_raw(&steer).await.unwrap();
    assert_eq!(cli.read().await, steer);

    let odd = json!({"type": "a_kind_no_sdk_knows", "n": 0.25, "list": [1, "two", null]});
    cli.send(odd.clone());
    cli.send(json!({"type": "keep_alive"}));
    cli.send(json!({"type": "system", "subtype": "session_state_changed", "state": "idle", "sdk_host_only": true}));
    cli.send(json!({"type": "result", "subtype": "success"}));
    assert_eq!(stream.next().await.unwrap().unwrap(), odd);
    assert_eq!(
        stream.next().await.unwrap().unwrap(),
        json!({"type": "result", "subtype": "success"})
    );

    // Written now, answered later; the answer as the CLI wrote it.
    let first = sender
        .write_control_request(json!({"subtype": "interrupt"}))
        .await
        .unwrap();
    let second = sender
        .write_control_request(json!({"subtype": "get_usage", "skip_behaviors": true}))
        .await
        .unwrap();
    let a = cli.read().await;
    let b = cli.read().await;
    assert_eq!(a["request"]["subtype"], "interrupt");
    assert_eq!(b["request"]["subtype"], "get_usage");
    cli.send(json!({"type": "control_response", "response": {"subtype": "error", "request_id": b["request_id"], "error": "no usage here"}}));
    cli.send(json!({"type": "control_response", "response": {"subtype": "success", "request_id": a["request_id"]}}));
    assert_eq!(
        second.answer().await.unwrap(),
        ControlAnswer::Error("no usage here".into())
    );
    assert_eq!(first.answer().await.unwrap(), ControlAnswer::Success(None));

    let asking = tokio::spawn({
        let sender = sender.clone();
        async move {
            sender
                .control_request_raw(json!({"subtype": "mcp_status"}))
                .await
        }
    });
    let c = cli.read().await;
    cli.send(json!({"type": "control_response", "response": {"subtype": "success", "request_id": c["request_id"], "response": [1]}}));
    assert_eq!(
        asking.await.unwrap().unwrap(),
        ControlAnswer::Success(Some(json!([1])))
    );
    client.disconnect().await.unwrap();
}
