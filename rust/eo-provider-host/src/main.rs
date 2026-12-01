//! `eo-provider-host`: EO's agent backends in Rust, served to the TypeScript supervisor as
//! `AgentProvider`s over stdio (PROTOCOL.md, rust/CORE.md W6).
//!
//! One long-lived process, a child of Node, holds every adapter instance, because what an
//! adapter keeps across turns — the warm process, a turn's process tree — is the process's.
//!
//! Two one-shot modes answer what the TypeScript interface asks synchronously, where a request
//! over the link cannot: `eo-provider-host describe` (`describeSession`) and
//! `eo-provider-host skills-section` (the `onSkillsSection` a start or a resume reports before it
//! returns). Each reads one JSON object on stdin and writes one on stdout.

mod attachments;
mod claude;
mod codex;
mod host;
mod link;
mod node;
mod paths;
mod quiet;
mod text;

use std::io::Read;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};

fn main() {
    let mode = std::env::args().nth(1);
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("eo-provider-host: could not start: {error}");
            std::process::exit(1);
        }
    };
    let code = match mode.as_deref() {
        None => runtime.block_on(serve()),
        Some(one_shot @ ("describe" | "skills-section" | "codex-skills" | "codex-describe")) => {
            runtime.block_on(async { once(one_shot) })
        }
        Some(other) => {
            eprintln!("eo-provider-host: no mode {other:?}");
            2
        }
    };
    drop(runtime);
    std::process::exit(code);
}

/// The long-lived host: lines in, lines out, until Node closes stdin.
async fn serve() -> i32 {
    let link = link::Link::stdout();
    let host = host::Host::new(std::sync::Arc::clone(&link));
    link.send(json!({ "t": "ready", "backends": ["claude", "codex"] }));
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        match lines.next_line().await {
            Ok(Some(line)) if line.trim().is_empty() => {}
            Ok(Some(line)) => match serde_json::from_str::<Value>(&line) {
                Ok(value) if value.is_object() => host.handle(value),
                _ => eprintln!(
                    "eo-provider-host: ignored a line that is not a JSON object: {}",
                    line.chars().take(200).collect::<String>()
                ),
            },
            Ok(None) | Err(_) => break,
        }
    }
    // Node has gone. What it was running is not ended here, as Node's own going ended nothing
    // by itself: a Node that quits ends its runs and lets its warm processes go before it does,
    // and its exit backstop ends this process's tree, CLIs and all (`processTree.ts`); a Node
    // that is killed leaves its agents' CLIs behind, as it always has, for the next launch's
    // reconciliation.
    host.close();
    0
}

/// A one-shot answer.
fn once(mode: &str) -> i32 {
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return 1;
    }
    let request: Value = serde_json::from_str(&input).unwrap_or(Value::Null);
    let answer = match mode {
        "describe" => {
            let link = link::Link::over(tokio::sync::mpsc::unbounded_channel().0);
            let options = request.get("options").cloned().unwrap_or(Value::Null);
            let provider = claude::ClaudeProvider::new("describe", link, None, &options);
            let turn = request
                .get("turn")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            provider.describe(&turn, &node::NodeContext::read(request.get("node")))
        }
        // A Codex turn's skills, written into its worktree as `start`, `resume` and `fork` write
        // them, synchronously, because `onSkillsSection` is said before those return.
        "codex-skills" => {
            let attached = request
                .get("attachedSkills")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let opts = request.get("opts").cloned().unwrap_or(Value::Null);
            let scope = opts.get("skillScope").filter(|s| !s.is_null());
            let cwd = opts.get("cwd").and_then(Value::as_str);
            let mut given = match request.get("kind").and_then(Value::as_str) {
                Some("start") => codex::skills::for_start(cwd.unwrap_or(""), &attached, scope),
                _ => codex::skills::for_resume(
                    cwd,
                    &attached,
                    scope,
                    opts.get("skillsBefore")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice),
                ),
            };
            if request.get("kind").and_then(Value::as_str) == Some("fork")
                && let Some(except) = opts.get("refuseCallsExcept").filter(|v| !v.is_null())
                && !except.as_array().is_some_and(|a| {
                    a.iter()
                        .any(|t| t.as_str() == Some(codex::events::SKILL_READ_TOOL))
                })
            {
                given.section = String::new();
            }
            given.to_json()
        }
        "codex-describe" => {
            let link = link::Link::over(tokio::sync::mpsc::unbounded_channel().0);
            let options = request.get("options").cloned().unwrap_or(Value::Null);
            let provider = codex::provider::CodexProvider::new("describe", link, &options);
            let turn = request
                .get("turn")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            provider.describe(
                &turn,
                request.get("hasAdmin").and_then(Value::as_bool) == Some(true),
            )
        }
        _ => {
            let directory = request
                .get("toolDirectory")
                .and_then(Value::as_str)
                .filter(|d| !d.is_empty());
            match request.get("kind").and_then(Value::as_str) {
                Some("start") => json!(
                    directory
                        .map(attachments::skills_prompt_section)
                        .unwrap_or_default()
                ),
                _ => {
                    let before = request
                        .get("skillsBefore")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice);
                    json!(attachments::offered_skills(directory, before).1)
                }
            }
        }
    };
    println!("{answer}");
    0
}
