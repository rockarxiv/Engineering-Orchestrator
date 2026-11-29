//! The vendored SDK end to end, as EO's Claude adapter uses it: a real child process started by
//! the crate's own spawner, speaking the CLI's stream-json protocol (`tests/support/fake_claude.py`,
//! which replays `fixtures/eo/` and never calls a model). One test covers what the per-area suites
//! cover separately — options to argv, the `initialize` handshake, concurrent send and receive,
//! steering with `priority: "next"` / `shouldQuery: false`, every message kind EO reads (and one
//! no SDK knows), and the end of the turn.

use claude_agent_sdk_rs::{ClaudeAgentOptions, ClaudeClient, Effort, Message, PermissionMode};
use futures::StreamExt;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_through_a_real_child_process() {
    let log = std::env::temp_dir().join(format!("eo-fake-claude-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let mut env = HashMap::new();
    env.insert(
        "PATH".to_string(),
        std::env::var("PATH").unwrap_or_default(),
    );
    env.insert(
        "FAKE_CLAUDE_FIXTURES".to_string(),
        root().join("fixtures/eo").display().to_string(),
    );
    env.insert("FAKE_CLAUDE_LOG".to_string(), log.display().to_string());

    let options = ClaudeAgentOptions {
        cli_path: Some(root().join("tests/support/fake_claude.py")),
        env: Some(env),
        permission_mode: Some(PermissionMode::BypassPermissions),
        allow_dangerously_skip_permissions: true,
        include_partial_messages: true,
        effort: Some(Effort::High),
        strict_mcp_config: true,
        ..Default::default()
    };

    let mut client = ClaudeClient::new(options);
    tokio::time::timeout(Duration::from_secs(20), client.connect())
        .await
        .expect("connect in time")
        .expect("connect");
    let (sender, mut stream) = client.split().expect("split");
    sender
        .send("Start the item".to_string())
        .await
        .expect("send the prompt");

    let mut kinds = Vec::new();
    let turn = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(message) = stream.next().await {
            let message = message.expect("every message parses");
            match &message {
                // The steer is sent while the reader is still mid-turn.
                Message::RateLimitEvent(event) => {
                    assert_eq!(event.rate_limit_info.utilization, Some(0.85));
                    sender
                        .steer("Keep the public API unchanged")
                        .await
                        .expect("steer");
                    kinds.push("rate_limit_event");
                }
                Message::System(system) => kinds.push(if system.subtype() == "init" {
                    "system/init"
                } else {
                    "system"
                }),
                Message::StreamEvent(_) => kinds.push("stream_event"),
                Message::Unknown(raw) => {
                    assert!(raw.get("type").is_some(), "an unknown kind arrives whole");
                    kinds.push("unknown");
                }
                Message::Result(result) => {
                    assert!(!result.is_error);
                    kinds.push("result");
                    break;
                }
                _ => kinds.push("other"),
            }
        }
    })
    .await;
    assert!(turn.is_ok(), "the turn ended; saw {kinds:?}");
    assert_eq!(
        kinds,
        [
            "system/init",
            "stream_event",
            "rate_limit_event",
            "unknown",
            "result"
        ]
    );
    client.disconnect().await.expect("disconnect");

    let lines: Vec<serde_json::Value> = std::fs::read_to_string(&log)
        .expect("the fake CLI wrote its log")
        .lines()
        .map(|line| serde_json::from_str(line).expect("json"))
        .collect();
    let argv: Vec<String> = serde_json::from_value(lines[0]["argv"].clone()).expect("argv");
    for flag in [
        "--output-format",
        "stream-json",
        "--input-format",
        "--verbose",
        "--include-partial-messages",
        "--strict-mcp-config",
        "--allow-dangerously-skip-permissions",
    ] {
        assert!(argv.iter().any(|a| a == flag), "argv has {flag}: {argv:?}");
    }
    assert!(
        argv.windows(2)
            .any(|w| w[0] == "--effort" && w[1] == "high")
            || argv.iter().any(|a| a == "--effort=high"),
        "argv has the effort: {argv:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l["request"]["subtype"] == "initialize"),
        "the handshake ran"
    );
    let steer = lines
        .iter()
        .filter(|l| l["type"] == "user")
        .nth(1)
        .expect("the steer reached the CLI");
    assert_eq!(steer["priority"], "next");
    assert_eq!(steer["shouldQuery"], false);
    let _ = std::fs::remove_file(&log);
}
