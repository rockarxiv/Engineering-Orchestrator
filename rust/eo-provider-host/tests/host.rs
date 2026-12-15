//! The host over its own protocol (PROTOCOL.md): a turn on the parity seam, played back by this
//! test as Node would play a proof's stand-in for the SDK, and the one-shot answers.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

struct Host {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<Value>,
}

impl Host {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_eo-provider-host"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap_or_else(|e| panic!("the host did not start: {e}"));
        let stdin = child.stdin.take().unwrap_or_else(|| panic!("no stdin"));
        let stdout = child.stdout.take().unwrap_or_else(|| panic!("no stdout"));
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<Value>(&line) {
                    let _ = tx.send(value);
                }
            }
        });
        Self {
            child,
            stdin,
            lines,
        }
    }

    fn send(&mut self, line: Value) {
        writeln!(self.stdin, "{line}").unwrap_or_else(|e| panic!("could not write: {e}"));
    }

    /// The next line of kind `t`. A turn that is `over` is read past, as Node's reader reads
    /// past its last event (`finish`).
    fn next(&mut self, t: &str) -> Value {
        loop {
            let line = self
                .lines
                .recv_timeout(Duration::from_secs(20))
                .unwrap_or_else(|_| panic!("the host said no {t}"));
            if line["t"] == t {
                return line;
            }
            if line["t"] == "over" {
                self.send(json!({ "t": "finish", "turn": line["turn"] }));
            }
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn node() -> Value {
    json!({ "env": { "PATH": "/usr/bin:/bin" }, "execPath": "/usr/bin/node", "cwd": "/tmp", "home": "/tmp", "spawnPath": null, "eoBinary": null, "supervisor": null })
}

#[test]
fn a_turn_on_the_parity_seam_is_mapped_and_ends() {
    let mut host = Host::start();
    assert_eq!(host.next("ready")["backends"], json!(["claude", "codex"]));
    host.send(json!({ "t": "provider", "provider": "p1", "backend": "claude", "options": { "config": { "model": "claude-x" }, "enableCommentTool": false, "remoteQuery": true } }));
    host.send(json!({ "t": "start", "provider": "p1", "turn": "t1", "opts": { "instructions": "Be brief.", "context": "Do the thing.", "cwd": "/tmp/wt" }, "node": node(), "lease": null, "attached": null, "apiKey": null, "uuid": "u-1" }));

    host.send(json!({ "t": "read", "turn": "t1" }));
    let query = host.next("query");
    assert_eq!(query["options"]["model"], "claude-x");
    assert_eq!(query["options"]["systemPrompt"], "Be brief.");
    assert_eq!(query["options"]["permissionMode"], "bypassPermissions");
    assert_eq!(query["options"]["settingSources"], json!(["project"]));
    assert_eq!(
        query["options"]["env"]["CLAUDE_CODE_DISABLE_AUTO_MEMORY"],
        "1"
    );
    let id = query["query"].clone();
    let input = host.next("queryInput");
    assert_eq!(
        input["message"]["message"]["content"][0]["text"],
        "Do the thing."
    );
    assert_eq!(input["message"]["uuid"], "u-1");

    for message in [
        json!({ "type": "system", "subtype": "init", "session_id": "s-1", "model": "claude-x" }),
        json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Done." }] }, "session_id": "s-1" }),
        json!({ "type": "result", "subtype": "success", "result": "Done.", "total_cost_usd": 0.01, "num_turns": 1, "usage": { "input_tokens": 3, "output_tokens": 1 }, "session_id": "s-1" }),
    ] {
        host.send(json!({ "t": "queryMessage", "query": id, "message": message }));
    }
    host.send(json!({ "t": "queryEnd", "query": id }));

    let mut events = Vec::new();
    loop {
        let line = host
            .lines
            .recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| panic!("the turn never ended"));
        match line["t"].as_str() {
            Some("event") => events.push(line["event"].clone()),
            Some("over") => host.send(json!({ "t": "finish", "turn": line["turn"] })),
            Some("end") => {
                assert!(line.get("error").is_none(), "the turn failed: {line}");
                break;
            }
            _ => {}
        }
    }
    let kinds: Vec<&str> = events.iter().filter_map(|e| e["type"].as_str()).collect();
    assert_eq!(kinds, ["thread_started", "output", "usage", "result"]);
    assert_eq!(
        events[0],
        json!({ "type": "thread_started", "threadId": "s-1", "model": "claude-x" })
    );
    assert_eq!(events[3], json!({ "type": "result", "data": "Done." }));
}

#[test]
fn a_missing_session_is_said_as_one() {
    let mut host = Host::start();
    host.next("ready");
    host.send(json!({ "t": "provider", "provider": "p1", "backend": "claude", "options": { "remoteQuery": true } }));
    host.send(json!({ "t": "resume", "provider": "p1", "turn": "t1", "threadId": "gone", "message": "carry on", "fork": false, "opts": { "cwd": "/tmp/wt" }, "node": node(), "lease": null, "attached": null, "apiKey": null, "uuid": "u-1" }));
    host.send(json!({ "t": "read", "turn": "t1" }));
    let query = host.next("query");
    assert_eq!(query["options"]["resume"], "gone");
    host.send(json!({ "t": "queryEnd", "query": query["query"], "error": "Claude Code process exited with code 1. stderr: No conversation found with session ID: gone" }));
    let end = host.next("end");
    assert_eq!(
        end["error"],
        json!({ "kind": "thread_not_found", "threadId": "gone", "provider": "claude" })
    );
}

#[test]
fn a_lease_is_let_go_when_its_turn_ends() {
    let mut host = Host::start();
    host.next("ready");
    host.send(json!({ "t": "provider", "provider": "p1", "backend": "claude", "options": { "remoteQuery": true } }));
    host.send(json!({ "t": "start", "provider": "p1", "turn": "t1", "opts": { "instructions": "", "context": "x", "cwd": "/tmp/wt" }, "node": node(), "lease": { "id": "l1", "environment": { "EO_ADMIN_MCP_TOKEN": "secret" } }, "attached": null, "apiKey": null, "uuid": "u-1" }));
    host.send(json!({ "t": "read", "turn": "t1" }));
    let query = host.next("query");
    assert_eq!(query["options"]["env"]["EO_ADMIN_MCP_TOKEN"], "secret");
    host.send(json!({ "t": "queryEnd", "query": query["query"] }));
    assert_eq!(host.next("release")["lease"], "l1");
    host.next("end");
}

#[test]
fn the_one_shot_answers() {
    let directory =
        std::env::temp_dir().join(format!("eo-provider-host-test-{}", std::process::id()));
    let skill = directory.join("skills").join("house-style");
    std::fs::create_dir_all(&skill).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: \"house-style\"\ndescription: \"How we write.\"\n---\n\nWrite well.\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let ask = |mode: &str, input: Value| -> Value {
        let mut child = Command::new(env!("CARGO_BIN_EXE_eo-provider-host"))
            .arg(mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("{e}"));
        if let Some(mut stdin) = child.stdin.take() {
            writeln!(stdin, "{input}").unwrap_or_else(|e| panic!("{e}"));
        }
        let output = child.wait_with_output().unwrap_or_else(|e| panic!("{e}"));
        serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e}"))
    };
    let section = ask(
        "skills-section",
        json!({ "kind": "start", "toolDirectory": directory.to_string_lossy() }),
    );
    assert!(
        section
            .as_str()
            .is_some_and(|s| s.contains("- `eo-attachments:house-style` — How we write.")),
        "{section}"
    );
    let described = ask(
        "describe",
        json!({ "options": { "config": { "allowedTools": ["Read"] } }, "turn": { "cwd": "/tmp/wt", "toolDirectory": directory.to_string_lossy() }, "node": node() }),
    );
    assert_eq!(described["skills"], json!(["eo-attachments:house-style"]));
    assert_eq!(described["allowedTools"], json!(["Read"]));
    assert_eq!(described["instructionsSlot"], "systemPrompt");
    let _ = std::fs::remove_dir_all(&directory);
}
