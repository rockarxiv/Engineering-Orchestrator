//! What a checkout lends a turn of the index, and the sync where its work changes hands
//! (`agentServer.ts`'s `repositoryQueryServerFor`, EO-151, EO-177; `handover.ts`'s
//! `syncRepositoryIndexAtHandover`, EO-153), as the git kind's `lend` and `syncIndex` ask them.
//!
//! **Never throws for an outcome and never refuses a dispatch.** Every way this answers "no" is
//! ordinary: the feature off, an item with no repository, a machine with no binary, a build that
//! failed, an index mid-rebuild. The agent is dispatched with the filesystem and git tools it
//! has always had, and a sentence is produced only where somebody switched this on and is not
//! getting it (invariant 8).
//!
//! **It repairs before it explains (EO-177).** Where the machine can index and there is a
//! checkout to index, an index that stopped being queryable is rebuilt and the server asked for
//! again, rather than a notice posted about a state EO could have fixed.
//!
//! **The server is wrapped so that EO owns when it ends** (`supervised`). Where this launch chose
//! `eo-mcp-supervisor` (`node.supervisor.binary`), the pack names that binary itself, with the
//! provider's own argv after it (rust/W8.md N1): no Node anywhere in the launch. Otherwise it is
//! the provider's command line behind `superviseStdioServer.mjs`, in the shape the TypeScript
//! writes it — the Node that runs module hosts, the script, the provider's own argv, and
//! `ELECTRON_RUN_AS_NODE` — which both adapters' `agentMcpLaunch` swap for the binary wherever one
//! was chosen. Either way an agent is handed the same launch, byte for byte (invariant 11): the
//! environment keeps `ELECTRON_RUN_AS_NODE`, which the binary does not read, because the swapped
//! launch keeps it too.

use std::path::Path;

use eo_core::core::store::{Outcome, Store};
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Map, Value, json};

use super::binary::Resolved;
use super::codewiki::Provider;
use super::nudge;
use super::service::{Indexer, QUERYABLE, Target, runtime, sayable, without_trailing_stop};

/// The parts of the turn both answers read.
pub struct Turn<'a> {
    pub item: &'a Value,
    pub agent_name: &'a str,
    pub worktree_path: &'a str,
}

/// `superviseWith`, and the `process.execPath` it is run by: the wrapper that keeps a delivered
/// server from outliving the backend that started it (EO-151).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supervise {
    /// `process.execPath`: the Node the core launches module hosts with (`node.execPath`).
    pub exec_path: String,
    /// `resources.mcpServerSupervisor`.
    pub script: String,
    /// `eo-mcp-supervisor`, where this launch chose it (`node.supervisor.binary`): then named
    /// directly, and neither `exec_path` nor `script` is in the launch.
    pub binary: Option<String>,
}

/// What a lend or a handover's sync works with.
pub struct Delivery<'a> {
    pub store: &'a Store,
    /// The cache the binary is fetched into.
    pub root: &'a Path,
    /// Absent to hand the provider's command line over untouched.
    pub supervise: Option<&'a Supervise>,
    /// Aborted when the run this is for has been stopped (EO-149).
    pub signal: Option<AbortSignal>,
    /// The clock a build's duration is read off.
    pub now: &'a dyn Fn() -> i64,
}

/// `UNREADABLE_REASON` (`handover.ts`).
const UNREADABLE_REASON: &str = "the indexer did not say why";

/// The target an item's checkout is, or none for an item with no repository (a feature, which
/// has no checkout to describe).
fn target_of(turn: &Turn<'_>) -> Option<Target> {
    let workspace_id = turn.item["workspaceId"].as_str()?;
    Some(Target {
        workspace_id: workspace_id.to_owned(),
        item_id: turn.item["id"].as_str().map(str::to_owned),
        workspace_path: turn.worktree_path.to_owned(),
    })
}

/// `supervised(server, supervisor)`: the provider's command line, wrapped so that EO owns when
/// it ends. The vocabulary and the way of asking are carried through, not rebuilt: the wrapper
/// changes how the server is started and nothing about what it answers.
pub fn supervised(server: Value, supervise: Option<&Supervise>) -> Value {
    let Some(supervise) = supervise else {
        return server;
    };
    let mut args = match &supervise.binary {
        Some(_) => vec![server["command"].clone()],
        None => vec![json!(supervise.script), server["command"].clone()],
    };
    args.extend(server["args"].as_array().cloned().unwrap_or_default());
    let mut env = server["env"].as_object().cloned().unwrap_or_default();
    env.insert("ELECTRON_RUN_AS_NODE".into(), json!("1"));
    let mut wrapped = Map::new();
    wrapped.insert("name".into(), server["name"].clone());
    wrapped.insert(
        "command".into(),
        json!(supervise.binary.as_ref().unwrap_or(&supervise.exec_path)),
    );
    wrapped.insert("args".into(), Value::Array(args));
    wrapped.insert("env".into(), Value::Object(env));
    if server["answers"].is_object() {
        wrapped.insert("answers".into(), server["answers"].clone());
    }
    if server["knows"] == true {
        wrapped.insert("knows".into(), json!(true));
    }
    Value::Object(wrapped)
}

/// `whyNot(index)`: what a person is told when the index is not there, and EO could not put one
/// there. One sentence per state, read after the repair has had its go.
fn why_not(index: Option<&Value>) -> String {
    let Some(index) = index else {
        return "EO has no index recorded for this ticket's worktree — either one was never built, or the record of one was forgotten when its checkout was released".to_owned();
    };
    let message = index["errorMessage"].as_str();
    match index["status"].as_str().unwrap_or_default() {
        "failed" => match message {
            None => "the last attempt to index this ticket's worktree did not produce one, and EO recorded no reason".to_owned(),
            Some(message) => sayable(
                message,
                "the last attempt to index this ticket's worktree did not produce one, and what went wrong was not a sentence EO could repeat",
            ),
        },
        "not_indexed" => "this ticket's worktree has not been indexed yet".to_owned(),
        "indexing" => "this ticket's worktree is still being indexed".to_owned(),
        "updating" => "this ticket's index is being brought up to date".to_owned(),
        "stale" => match message {
            None => "this ticket's index was built by a version of the indexer that is no longer on this machine, so it has to be rebuilt before it can be queried".to_owned(),
            Some(message) => sayable(
                message,
                "this ticket's index could not be brought up to date and no longer describes the checkout, so it has to be rebuilt before it can be queried",
            ),
        },
        // `ready` and still no server: the row says there is an index and the provider cannot
        // open one.
        _ => "EO has an index recorded for this ticket's worktree but could not reach it on this machine".to_owned(),
    }
}

impl Delivery<'_> {
    /// `intelligence({ db, signal })`'s service, or none where the feature is off or the
    /// configured provider is not one this build has.
    fn indexer(&self) -> Outcome<Option<Indexer<'_>>> {
        Ok(runtime(self.store, self.root)?.map(|executable| Indexer {
            store: self.store,
            provider: Provider {
                executable,
                signal: self.signal.clone(),
                now: self.now,
            },
        }))
    }

    /// `rebuiltFor(service, target, worktreePath)`: this item's index built again and the
    /// server asked for a second time, or none where there was nothing here to try (EO-177).
    /// A rebuild, never an update; never of a checkout that is not on disk; never over a build
    /// already running. The rebuild's own outcome is not read (invariant 5).
    async fn rebuilt_for(&self, service: &Indexer<'_>, target: &Target) -> Outcome<Option<Value>> {
        if !Path::new(&target.workspace_path).exists() {
            return Ok(None);
        }
        let recorded = service.describe(target)?;
        if matches!(
            recorded.as_ref().and_then(|row| row["status"].as_str()),
            Some("indexing" | "updating")
        ) {
            return Ok(None);
        }
        let _ = service.rebuild(target).await?;
        service.agent_mcp_config(target).await
    }

    /// One server, lent: wrapped, and its way of asking the index bound to this checkout for
    /// the nudge (EO-173).
    fn lent(&self, service: &Indexer<'_>, target: &Target, server: Value) -> Value {
        let server = supervised(server, self.supervise);
        if let Resolved::Cached(binary) = &service.provider.executable {
            nudge::bind(&server, binary, target);
        }
        json!({ "mcpServers": [server], "notices": [] })
    }

    /// `repositoryQueryServerFor(intelligence, request)`, as `lend` answers it: `{ mcpServers,
    /// notices }`.
    pub async fn lend(&self, turn: &Turn<'_>) -> Outcome<Value> {
        let nothing = || Ok(json!({ "mcpServers": [], "notices": [] }));
        // The gate first, and before anything else is touched.
        let Some(service) = self.indexer()? else {
            return nothing();
        };
        let Some(target) = target_of(turn) else {
            return nothing();
        };
        if let Some(server) = service.agent_mcp_config(&target).await? {
            return Ok(self.lent(&service, &target, server));
        }
        // Can this machine index anything at all? Asked first, and it wins outright.
        let blocked = service.unavailable_reason(&target).await;
        // And if the machine can index, index.
        if blocked.is_none()
            && let Some(rebuilt) = self.rebuilt_for(&service, &target).await?
        {
            return Ok(self.lent(&service, &target, rebuilt));
        }
        // Read after the reconciliation and after the repair, either of which may have moved it.
        let why = match blocked {
            Some(blocked) => blocked,
            None => why_not(service.describe(&target)?.as_ref()),
        };
        let notice = format!(
            "Repository intelligence is unavailable to {} on this run: {}. The run goes ahead with the filesystem and git tools every agent has always had.",
            turn.agent_name,
            without_trailing_stop(&why)
        );
        Ok(json!({ "mcpServers": [], "notices": [notice] }))
    }

    /// `syncRepositoryIndexAtHandover(intelligence, request)`: `{ notice }`. Only a queryable
    /// index has anything to bring up to date, and a sync that worked says nothing.
    pub async fn sync_index(&self, turn: &Turn<'_>) -> Outcome<Value> {
        let nothing = || Ok(json!({ "notice": null }));
        let Some(service) = self.indexer()? else {
            return nothing();
        };
        let Some(target) = target_of(turn) else {
            return nothing();
        };
        if service.resolve_status(&target).await? != QUERYABLE {
            return nothing();
        }
        let Err(reason) = service.sync(&target).await? else {
            return nothing();
        };
        let why = sayable(&reason, UNREADABLE_REASON);
        let notice = format!(
            "EO could not bring this ticket's repository index up to date after {} finished: {}. The index is marked stale rather than handed on describing code that has since changed, so the next run goes ahead with the filesystem and git tools every agent has always had. Rebuilding it is the way back.",
            turn.agent_name,
            without_trailing_stop(&why)
        );
        Ok(json!({ "notice": notice }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrapped_server_keeps_its_vocabulary_and_its_argv_after_the_script() {
        let server = json!({
            "name": "repo",
            "command": "/cache/codewiki",
            "args": ["serve", "--mcp"],
            "env": {},
            "answers": { "symbol": "s" },
            "knows": true,
        });
        assert_eq!(supervised(server.clone(), None), server);
        let mut supervise = Supervise {
            exec_path: "/usr/bin/node".to_owned(),
            script: "/app/mcp/superviseStdioServer.mjs".to_owned(),
            binary: None,
        };
        assert_eq!(
            serde_json::to_string(&supervised(server.clone(), Some(&supervise)))
                .unwrap_or_default(),
            r#"{"name":"repo","command":"/usr/bin/node","args":["/app/mcp/superviseStdioServer.mjs","/cache/codewiki","serve","--mcp"],"env":{"ELECTRON_RUN_AS_NODE":"1"},"answers":{"symbol":"s"},"knows":true}"#
        );
        // With the binary chosen, it is named itself: what `agentMcpLaunch` would have swapped
        // the line above for, so the agent is handed the same launch.
        supervise.binary = Some("/app/mcp-supervisor/eo-mcp-supervisor".to_owned());
        assert_eq!(
            serde_json::to_string(&supervised(server, Some(&supervise))).unwrap_or_default(),
            r#"{"name":"repo","command":"/app/mcp-supervisor/eo-mcp-supervisor","args":["/cache/codewiki","serve","--mcp"],"env":{"ELECTRON_RUN_AS_NODE":"1"},"answers":{"symbol":"s"},"knows":true}"#
        );
    }
}
