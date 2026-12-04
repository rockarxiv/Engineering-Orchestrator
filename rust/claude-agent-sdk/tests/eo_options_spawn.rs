//! `spawnClaudeCodeProcess` and `abortController` through the public client. The spawner
//! returns an in-memory stand-in for the CLI (it answers the `initialize` control request and
//! records what it is sent), so no CLI is started and no model is called.

use claude_agent_sdk_rs::{
    CancellationToken, ClaudeAgentOptions, ClaudeClient, KillSignal, PermissionMode, ProcessExit,
    ProcessHandle, ProcessSpawner, SpawnOptions, SpawnedProcess,
};
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::watch;

/// What the stand-in saw.
#[derive(Default)]
struct Seen {
    spawns: Vec<SpawnOptions>,
    stdin: Vec<serde_json::Value>,
    kills: Vec<KillSignal>,
    stdin_closed: bool,
}

struct FakeHandle {
    seen: Arc<Mutex<Seen>>,
    exit: watch::Sender<Option<ProcessExit>>,
    honours_terminate: bool,
}

#[async_trait::async_trait]
impl ProcessHandle for FakeHandle {
    fn id(&self) -> Option<u32> {
        Some(4242)
    }

    fn kill(&mut self, signal: KillSignal) -> io::Result<()> {
        self.seen.lock().unwrap().kills.push(signal);
        if signal == KillSignal::Kill || self.honours_terminate {
            let signo = if signal == KillSignal::Kill { 9 } else { 15 };
            let _ = self.exit.send(Some(ProcessExit {
                code: None,
                signal: Some(signo),
            }));
        }
        Ok(())
    }

    async fn wait(&mut self) -> io::Result<ProcessExit> {
        let mut rx = self.exit.subscribe();
        let exit = rx
            .wait_for(Option::is_some)
            .await
            .map_err(|_| io::Error::other("gone"))?;
        Ok(exit.unwrap())
    }
}

/// A spawner whose process answers `initialize` and exits on stdin EOF when `exits_on_eof`.
fn fake_spawner(seen: Arc<Mutex<Seen>>, exits_on_eof: bool) -> Arc<dyn ProcessSpawner> {
    Arc::new(move |options: SpawnOptions| -> io::Result<SpawnedProcess> {
        seen.lock().unwrap().spawns.push(options);
        let (sdk_stdin, cli_stdin) = tokio::io::duplex(64 * 1024);
        let (mut cli_stdout, sdk_stdout) = tokio::io::duplex(64 * 1024);
        let (exit, _) = watch::channel(None);
        let exit_for_cli = exit.clone();
        let seen_for_cli = Arc::clone(&seen);
        tokio::spawn(async move {
            let mut lines = BufReader::new(cli_stdin).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: serde_json::Value = serde_json::from_str(&line).unwrap();
                if msg["type"] == "control_request" {
                    let reply = serde_json::json!({
                        "type": "control_response",
                        "response": {
                            "subtype": "success",
                            "request_id": msg["request_id"],
                            "response": {}
                        }
                    });
                    let _ = cli_stdout.write_all(format!("{reply}\n").as_bytes()).await;
                }
                seen_for_cli.lock().unwrap().stdin.push(msg);
            }
            seen_for_cli.lock().unwrap().stdin_closed = true;
            if exits_on_eof {
                let _ = exit_for_cli.send(Some(ProcessExit {
                    code: Some(0),
                    signal: None,
                }));
            }
        });
        Ok(SpawnedProcess {
            stdin: Box::new(sdk_stdin),
            stdout: Box::new(sdk_stdout),
            stderr: None,
            handle: Box::new(FakeHandle {
                seen: Arc::clone(&seen),
                exit,
                honours_terminate: true,
            }),
        })
    })
}

async fn eventually(what: &str, timeout: Duration, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < timeout, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn the_spawner_is_handed_the_command_args_cwd_and_env_and_its_stdio_is_used() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let cwd = std::env::temp_dir();
    let options = ClaudeAgentOptions::builder()
        .cli_path("/eo/runtime/claude")
        .cwd(cwd.clone())
        .env(HashMap::from([(
            "ANTHROPIC_API_KEY".to_string(),
            "k".to_string(),
        )]))
        .permission_mode(PermissionMode::BypassPermissions)
        .spawn_claude_code_process(fake_spawner(Arc::clone(&seen), true))
        .build();
    let expected = options.to_spawn_options().unwrap();

    let mut client = ClaudeClient::new(options);
    client.connect().await.unwrap();
    client.query("hello").await.unwrap();
    eventually("the prompt", Duration::from_secs(5), || {
        seen.lock()
            .unwrap()
            .stdin
            .iter()
            .any(|m| m["type"] == "user")
    })
    .await;
    client.disconnect().await.unwrap();

    let seen = seen.lock().unwrap();
    assert_eq!(seen.spawns, std::slice::from_ref(&expected));
    let spawn = &seen.spawns[0];
    assert_eq!(
        spawn.command,
        std::path::PathBuf::from("/eo/runtime/claude")
    );
    assert_eq!(spawn.cwd, Some(cwd));
    assert_eq!(
        spawn.flag_value("--permission-mode"),
        Some("bypassPermissions")
    );
    assert_eq!(spawn.env["ANTHROPIC_API_KEY"], "k");
    assert!(
        !spawn.env.contains_key("PATH"),
        "env replaces, never merges"
    );
    // The handshake and the prompt went through the spawner's stdin.
    assert_eq!(seen.stdin[0]["request"]["subtype"], "initialize");
    assert!(seen.stdin_closed);
    // It exited by itself after stdin EOF, so it was never signalled.
    assert!(seen.kills.is_empty(), "{:?}", seen.kills);
}

#[tokio::test]
async fn without_cli_path_the_spawner_gets_claude_and_no_local_lookup_happens() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let options = ClaudeAgentOptions::builder()
        // Not a directory here: a custom spawner may run the CLI elsewhere.
        .cwd("/nonexistent/remote/worktree")
        .spawn_claude_code_process(fake_spawner(Arc::clone(&seen), true))
        .build();
    let spawn = options.to_spawn_options().unwrap();
    assert_eq!(spawn.command, std::path::PathBuf::from("claude"));
    assert_eq!(
        spawn.cwd,
        Some(std::path::PathBuf::from("/nonexistent/remote/worktree"))
    );
}

#[tokio::test]
async fn a_spawner_error_fails_connect() {
    let options = ClaudeAgentOptions::builder()
        .cli_path("/eo/runtime/claude")
        .spawn_claude_code_process(Arc::new(|_: SpawnOptions| -> io::Result<SpawnedProcess> {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "no"))
        }))
        .build();
    let mut client = ClaudeClient::new(options);
    let err = client.connect().await.unwrap_err().to_string();
    assert!(err.contains("Failed to spawn"), "{err}");
}

#[tokio::test]
async fn cancelling_the_abort_token_closes_stdin_then_terminates_through_the_handle() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let token = CancellationToken::new();
    let options = ClaudeAgentOptions::builder()
        .cli_path("/eo/runtime/claude")
        .abort_controller(token.clone())
        // Ignores stdin EOF, so only the handle can end it.
        .spawn_claude_code_process(fake_spawner(Arc::clone(&seen), false))
        .build();
    let mut client = ClaudeClient::new(options);
    client.connect().await.unwrap();

    let cancelled_at = Instant::now();
    token.cancel();
    eventually("stdin EOF", Duration::from_secs(1), || {
        seen.lock().unwrap().stdin_closed
    })
    .await;
    assert!(seen.lock().unwrap().kills.is_empty(), "grace period first");
    eventually("Terminate", Duration::from_secs(4), || {
        !seen.lock().unwrap().kills.is_empty()
    })
    .await;
    assert!(cancelled_at.elapsed() >= Duration::from_millis(1900));
    assert_eq!(seen.lock().unwrap().kills, [KillSignal::Terminate]);
    // Writing after the abort fails rather than going nowhere.
    assert!(client.query("too late").await.is_err());
}

#[tokio::test]
async fn an_already_cancelled_token_spawns_nothing() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let token = CancellationToken::new();
    token.cancel();
    let options = ClaudeAgentOptions::builder()
        .cli_path("/eo/runtime/claude")
        .abort_controller(token)
        .spawn_claude_code_process(fake_spawner(Arc::clone(&seen), true))
        .build();
    let mut client = ClaudeClient::new(options);
    assert!(client.connect().await.is_err());
    assert!(seen.lock().unwrap().spawns.is_empty());
}
