//! What the recordings do not reach: Node's path arithmetic at its edges, `localeCompare` on
//! the paths a tool directory sorts, a host that goes away or never starts, and invariant 11's
//! source half — nothing here widens an agent's tool surface.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use super::client::{Launch, ProviderHostClient, Seams};
// Only the test that starts `sh` as the host turns them, and it is Unix's.
#[cfg(unix)]
use super::client::{ClaudeOptions, TurnError, TurnOptions};
use super::paths::{dirname, extname, join, locale_compare, normalize, resolve};
use super::seams::Unwired;
use crate::core::clock::SystemClock;
use crate::core::ids::Uuidv7;

#[test]
fn paths_are_joined_and_resolved_as_node_does() {
    assert_eq!(normalize("/a/./b/../c//d/"), "/a/c/d");
    assert_eq!(normalize("a/../../b"), "../b");
    assert_eq!(normalize(""), ".");
    assert_eq!(join(&["/root", "item", "agent"]), "/root/item/agent");
    assert_eq!(join(&["/root", "", "skills"]), "/root/skills");
    assert_eq!(join(&["", ""]), ".");
    assert_eq!(resolve("/work", "./bin"), "/work/bin");
    assert_eq!(resolve("/work", "/usr/bin"), "/usr/bin");
    assert_eq!(resolve("/work", "."), "/work");
    assert_eq!(dirname("/a/b/c.md"), "/a/b");
    assert_eq!(dirname("/c.md"), "/");
    assert_eq!(dirname("c.md"), ".");
    assert_eq!(extname("tool.cmd"), ".cmd");
    assert_eq!(extname(".profile"), "");
    assert_eq!(extname("dir.d/tool"), "");
}

#[test]
fn a_tool_directory_sorts_as_locale_compare_does() {
    let mut paths = vec![
        "skills/zeta/SKILL.md",
        ".mcp.json",
        "skills/Alpha/SKILL.md",
        ".claude-plugin/plugin.json",
        "skills/alpha/ref.md",
    ];
    paths.sort_by(|a, b| locale_compare(a, b));
    assert_eq!(
        paths,
        [
            ".claude-plugin/plugin.json",
            ".mcp.json",
            "skills/alpha/ref.md",
            "skills/Alpha/SKILL.md",
            "skills/zeta/SKILL.md",
        ]
    );
}

fn seams() -> Seams {
    Seams {
        node: Rc::new(Unwired),
        fence: Rc::new(Unwired),
        ids: Arc::new(Uuidv7),
        clock: Arc::new(SystemClock),
        date_parse: Rc::new(|_: &str| None),
    }
}

/// A context nobody reads: the hosts below never ask for one.
struct Quiet;

impl super::seams::NodeContext for Quiet {
    fn node(&self) -> Value {
        json!({})
    }
}

#[cfg(unix)]
#[test]
fn a_host_that_exits_fails_its_open_turns_closed_and_is_started_again() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    tokio::task::LocalSet::new().block_on(&runtime, async {
        let mut launch = Launch::binary("sh");
        launch.args = vec!["-c".into(), "read line; exit 3".into()];
        let client = ProviderHostClient::new(
            launch,
            Seams {
                node: Rc::new(Quiet),
                ..seams()
            },
        );
        let claude = client.register_claude(ClaudeOptions::default());
        let turn = claude
            .start(&TurnOptions::of(json!({ "cwd": "/tmp" })))
            .expect("a turn");
        let ended = turn.next_event().await;
        assert_eq!(
            ended,
            Some(Err(TurnError::TurnNotEnded {
                provider: "claude".into(),
                pids: Vec::new(),
                detail: Some("The provider host exited (code 3).".into()),
            }))
        );
        assert!(!client.running());
        // The next line starts it again.
        let again = claude.start(&TurnOptions::default()).expect("a turn");
        again.open();
        assert!(client.running());
    });
}

#[test]
fn a_host_that_cannot_start_refuses_what_it_is_asked() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    tokio::task::LocalSet::new().block_on(&runtime, async {
        let client = ProviderHostClient::new(
            Launch::binary("/nonexistent/eo-provider-host"),
            Seams {
                node: Rc::new(Quiet),
                ..seams()
            },
        );
        let refused = client
            .ask("codexModels", serde_json::Map::new())
            .await
            .expect_err("no host");
        assert!(
            refused.starts_with("The provider host could not start: "),
            "{refused}"
        );
    });
}

#[test]
fn nothing_here_widens_an_agents_tool_surface() {
    // Invariant 11: the admin grant is read, never written; no file here names `allowedTools`
    // but to say so, and only admin_delivery.rs asks `adminToolsEnabled`.
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/core/providers");
    for entry in std::fs::read_dir(&here).expect("the module") {
        let path = entry.expect("an entry").path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        if name == "tests.rs" || !name.ends_with(".rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("a source");
        for line in source.lines() {
            let code = line.split("//").next().unwrap_or_default();
            assert!(
                !code.contains("allowedTools") && !code.contains("allowed_tools"),
                "{name} reaches for an agent's tool list: {line}"
            );
        }
        if name != "admin_delivery.rs" {
            assert!(
                !source.contains("admin_tools_enabled("),
                "{name} decides the admin grant itself"
            );
        }
    }
}
