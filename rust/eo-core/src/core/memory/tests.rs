//! What W7c's memory and trials ports must never do, held by reading their sources (as
//! `core/store/tests.rs` holds the store's).

use std::path::Path;

fn sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/core");
    let mut out = Vec::new();
    for folder in ["memory", "trials"] {
        let Ok(entries) = std::fs::read_dir(root.join(folder)) else {
            panic!("no src/core/{folder}");
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|extension| extension == "rs")
                && !path.ends_with("tests.rs")
            {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                out.push((path.display().to_string(), text));
            }
        }
    }
    assert!(out.len() > 10, "found {} sources", out.len());
    out
}

/// Invariants 1 and 3: neither moves an item nor writes `run_events` — they hold no SQL of their
/// own. What they write goes through W7a's store (`postComment`) or a repository; they read a run's
/// events through the store's `listRunEvents`. Memory opens no write of its own either. Since W8
/// C8b the trials do: approving a design makes the trial, its pipeline and its test items in one
/// transaction, as `trials/design.ts` does, so `store.write` there wraps repository functions only.
#[test]
fn memory_and_the_trials_write_no_sql_of_their_own() {
    for (path, text) in sources() {
        for word in [
            "INSERT ",
            "UPDATE ",
            "DELETE ",
            "REPLACE ",
            ".execute(",
            ".prepare",
        ] {
            assert!(!text.contains(word), "{path} holds `{word}`");
        }
        if path.contains("/memory/") {
            assert!(
                !text.contains("store.write("),
                "{path} holds `store.write(`"
            );
        }
    }
}

/// Invariant 11: a learning review and a consolidation may give the reviewed agent a skill, which
/// is not its tool surface; nothing here attaches an MCP server or a CLI tool, or names
/// `allowedTools`.
#[test]
fn nothing_here_widens_an_agent_s_tool_surface() {
    for (path, text) in sources() {
        assert!(!text.contains("allowedTools"), "{path} names allowedTools");
        for (at, _) in text.match_indices("\"setAgentAttachment\"") {
            let call = &text[at..text.len().min(at + 200)];
            assert!(
                call.contains("\"kind\": \"skill\""),
                "{path}: an attachment that is not a skill: {call}"
            );
        }
    }
}
