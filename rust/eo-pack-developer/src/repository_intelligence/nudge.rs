//! `broadSearch.ts`'s `repositorySearchNudge` (EO-165, EO-173): what to say about a tool call
//! that is a broad search of the checkout, or nothing (rust/W8.md P3b).
//!
//! Classification is the gated port's (`broadSearchIn`,
//! `desktop-packs-developer-repositoryintelligence-rs`), a function of the call alone. What is
//! here is the part that waits: the index is asked whether it holds what the search is after,
//! with a deadline, because what is waiting on the answer is a tool call an agent made. Every
//! way that question can fail — an index that is not there, one that will not answer, one that
//! answers with something else — comes back as silence.
//!
//! **It never blocks.** The nudge is context handed back beside a call that goes on to run.
//!
//! **This file names no implementation.** It is handed tool names (`answers`, from the provider
//! that supplied the server) and the backend whose spelling qualifies them (EO-198), which the
//! core spells (`eo_core::core::providers::seams::qualify`): `mcp__repo__x` or `repo/x`.
//!
//! **Where the way of asking is kept.** A lent server's `knows` is a function the link cannot
//! carry, so it crosses as a flag and the function is kept here, by the server it was lent with
//! ([`bind`]), as `shell/coreLoop.ts` keeps it in `knowsOf`. Bound to its checkout, so one
//! server's index is never asked about another's search; a later lend of the same server
//! replaces it.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use desktop_packs_developer_repositoryintelligence_rs::port::broad_search_in;
use eo_core::core::providers::seams::qualify;
use serde_json::{Value, json};

use super::binary::Resolved;
use super::codewiki::{Provider, Question};
use super::service::Target;

/// `LOOKUP_DEADLINE_MS`: how long this waits for the index before giving up on it. An outer
/// bound and not a budget: the implementation has its own, tighter.
const LOOKUP_DEADLINE_MS: u64 = 3_000;
/// `ANY_FILE`: the pattern that means "any file at all", for a walk that named nothing.
const ANY_FILE: &str = "*";

/// A lent server's way of asking its index: the binary that answers, and the checkout it is
/// pointed at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Knows {
    pub binary: PathBuf,
    pub target: Target,
}

thread_local! {
    /// `knowsOf`: by `[name, command, args, env]`, compared as values. The pack answers on the
    /// core's one thread, so one table per thread is the one table.
    static KNOWS: RefCell<Vec<(Value, Knows)>> = const { RefCell::new(Vec::new()) };
}

/// `serverKey(server)`: what a repository server is known by on the link.
fn server_key(server: &Value) -> Value {
    json!([
        server["name"],
        server["command"],
        server["args"],
        server["env"]
    ])
}

/// Keeps `server`'s way of asking, as it was lent.
pub fn bind(server: &Value, binary: &Path, target: &Target) {
    let key = server_key(server);
    let knows = Knows {
        binary: binary.to_path_buf(),
        target: target.clone(),
    };
    KNOWS.with(|table| {
        let mut table = table.borrow_mut();
        match table.iter_mut().find(|(held, _)| *held == key) {
            Some(entry) => entry.1 = knows,
            None => table.push((key, knows)),
        }
    });
}

/// The way of asking `server` was lent with, or none.
pub fn bound(server: &Value) -> Option<Knows> {
    let key = server_key(server);
    KNOWS.with(|table| {
        table
            .borrow()
            .iter()
            .find(|(held, _)| *held == key)
            .map(|(_, knows)| knows.clone())
    })
}

/// `questionOf(search)`: what to ask the index about this search. A tree walk has no needle:
/// what the index is asked is whether it holds any of the tree.
fn question_of(search: &Value) -> Question {
    let needle = search["needle"].as_str();
    if search["kind"] == "symbol" {
        Question::Symbol(needle.unwrap_or_default().to_owned())
    } else {
        Question::File(needle.unwrap_or(ANY_FILE).to_owned())
    }
}

/// `insideNamedScope(within, path)`: whether what the index answered with is somewhere the
/// agent asked about. True whenever the search named nowhere in particular.
fn inside_named_scope(within: &[&str], path: &str) -> bool {
    if within.is_empty() {
        return true;
    }
    let normalised = path.strip_prefix("./").unwrap_or(path);
    within.iter().any(|named| {
        normalised == *named
            || normalised
                .strip_prefix(named)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// `worthSuggesting(search, hits)`: a loose match is not a match, and one answer in a part of
/// the tree nobody asked about is not an answer.
fn worth_suggesting(search: &Value, hits: &[(String, String)]) -> bool {
    let needle = search["needle"].as_str();
    let symbol = search["kind"] == "symbol";
    let held: Vec<&(String, String)> = hits
        .iter()
        .filter(|(name, _)| !symbol || Some(name.as_str()) == needle)
        .collect();
    let within: Vec<&str> = search["within"]
        .as_array()
        .map(|named| named.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    match held.as_slice() {
        [] => false,
        [only] => inside_named_scope(&within, &only.1),
        _ => true,
    }
}

/// `nudgeFor(search, answers, qualify)`: what to say back, in the index's own tool names. It
/// names a call, and what that call returns.
pub fn nudge_for(search: &Value, answers: &Value, qualify: &dyn Fn(&str) -> String) -> String {
    let closing = "Your command was not blocked and has run.";
    let name = |key: &str| qualify(answers[key].as_str().unwrap_or_default());
    let needle = match &search["needle"] {
        Value::String(needle) => needle.clone(),
        other => other.to_string(),
    };
    match search["kind"].as_str().unwrap_or_default() {
        "symbol" => {
            let reach: Vec<String> = answers["reach"]
                .as_array()
                .map(|tools| {
                    tools
                        .iter()
                        .map(|tool| qualify(tool.as_str().unwrap_or_default()))
                        .collect()
                })
                .unwrap_or_default();
            let callers = if reach.is_empty() {
                String::new()
            } else {
                format!(
                    " {} then answer what calls it and what changing it would reach, which no search of the text can.",
                    reach.join(" and ")
                )
            };
            format!(
                "That searched the whole checkout for `{needle}`. This repository has an index: `{}` for `{needle}` returns where it is declared — file, line, signature and doc — in one call, and `{}` answers a question in prose when you do not have a name yet.{callers} {closing}",
                name("symbol"),
                name("area")
            )
        }
        "file" => format!(
            "That walked the whole checkout looking for `{needle}`. This repository has an index: `{}` answers which files exist and where, and `{}` returns the files and symbols for an area from a question in prose. {closing}",
            name("files"),
            name("area")
        ),
        _ => format!(
            "That walked the whole checkout to see what is in it. This repository has an index: `{}` returns the file tree it holds, and `{}` returns the symbols, files and callers for one area in a single call. {closing}",
            name("files"),
            name("area")
        ),
    }
}

/// `whatItHolds(knows, question)`: what the index says, or nothing at all. Every way of failing
/// lands on the same answer.
async fn what_it_holds(knows: &Knows, question: &Question) -> Vec<(String, String)> {
    let now = || 0;
    let provider = Provider {
        executable: Resolved::Cached(knows.binary.clone()),
        signal: None,
        now: &now,
    };
    tokio::time::timeout(
        Duration::from_millis(LOOKUP_DEADLINE_MS),
        provider.ask_index(&knows.target, question),
    )
    .await
    .unwrap_or_default()
}

/// `repositorySearchNudge(request)`, as `search.nudge` asks it (`{ server, tool, input, root,
/// spelling }`): `{ kind, needle, nudge }`, or null. Null wherever the server carries no
/// vocabulary or no way of asking was kept for it, wherever the call is not a broad search, and
/// wherever the index does not hold what the search is after.
pub async fn search_nudge(knows: Option<Knows>, args: &Value) -> Result<Value, String> {
    let server = &args["server"];
    let answers = &server["answers"];
    let Some(knows) = knows.filter(|_| answers.is_object()) else {
        return Ok(Value::Null);
    };
    let root = match &args["root"] {
        Value::String(root) => root.clone(),
        other => eo_js::Js::of(other).to_js_string(),
    };
    let candidate = json!({ "tool": args["tool"], "input": args["input"] });
    let search = broad_search_in(candidate, Some(root))?;
    if search.is_null() {
        return Ok(Value::Null);
    }
    let hits = what_it_holds(&knows, &question_of(&search)).await;
    if !worth_suggesting(&search, &hits) {
        return Ok(Value::Null);
    }
    let name = server["name"].as_str().unwrap_or_default();
    let spelling = args["spelling"].as_str().unwrap_or_default();
    let said = nudge_for(&search, answers, &|tool| qualify(name, spelling, tool));
    Ok(json!({ "kind": search["kind"], "needle": search["needle"], "nudge": said }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answers() -> Value {
        super::super::codewiki::answers()
    }

    #[test]
    fn a_symbol_counts_only_under_its_exact_name_and_one_hit_only_where_asked() {
        let search = json!({ "kind": "symbol", "needle": "quota", "within": ["apps"] });
        let hit = |name: &str, path: &str| (name.to_owned(), path.to_owned());
        assert!(!worth_suggesting(
            &search,
            &[hit("QuotaEvent", "apps/a.ts")]
        ));
        assert!(worth_suggesting(&search, &[hit("quota", "apps/a.ts")]));
        assert!(worth_suggesting(&search, &[hit("quota", "./apps/a.ts")]));
        assert!(!worth_suggesting(&search, &[hit("quota", "appsx/a.ts")]));
        assert!(worth_suggesting(
            &search,
            &[hit("quota", "packages/a.ts"), hit("quota", "tools/b.ts")]
        ));
        let anywhere = json!({ "kind": "layout", "needle": null, "within": [] });
        assert!(worth_suggesting(&anywhere, &[hit("a.ts", "a.ts")]));
        assert!(!worth_suggesting(&anywhere, &[]));
    }

    #[test]
    fn each_backend_is_named_its_own_spelling_of_the_tools() {
        let search = json!({ "kind": "layout", "needle": null, "within": [] });
        let claude = nudge_for(&search, &answers(), &|tool| qualify("repo", "claude", tool));
        let codex = nudge_for(&search, &answers(), &|tool| qualify("repo", "codex", tool));
        assert!(claude.contains("`mcp__repo__codewiki_files`"));
        assert!(codex.contains("`repo/codewiki_files`"));
        assert!(!codex.contains("mcp__"));
    }

    #[test]
    fn a_server_is_known_by_what_it_was_lent_with() {
        let server = json!({ "name": "repo", "command": "/c", "args": ["a"], "env": { "A": "1" }, "knows": true });
        let target = Target {
            workspace_id: "w".to_owned(),
            item_id: None,
            workspace_path: "/work".to_owned(),
        };
        assert_eq!(bound(&server), None);
        bind(&server, Path::new("/c"), &target);
        assert_eq!(bound(&server).map(|knows| knows.target), Some(target));
        let other = json!({ "name": "repo", "command": "/c", "args": ["b"], "env": { "A": "1" } });
        assert_eq!(bound(&other), None);
    }
}
