//! What a checkout lends a turn of the index, and the sync where its work changes hands
//! (`agentServer.ts`'s `repositoryQueryServerFor`, EO-151, EO-177; `handover.ts`'s
//! `syncRepositoryIndexAtHandover`, EO-153), as the git kind's `lend` and `syncIndex` ask them.
//!
//! Answered here wherever no binary is on this machine: the feature off, a provider this build
//! does not have, an item with no repository (all three lend nothing and say nothing), and a
//! machine that cannot index, which lends no server and says why. Where the cache holds a binary
//! the call is `None`, for the caller to hand to Node's pack whole: the server's delivery and the
//! sync run it (rust/W8.md P3b).

use std::path::Path;

use eo_core::core::store::{Outcome, Store};
use serde_json::{Value, json};

use super::binary::Resolved;
use super::service::{QUERYABLE, Service, Target, runtime, without_trailing_stop};

/// The parts of the turn both answers read.
pub struct Turn<'a> {
    pub item: &'a Value,
    pub agent_name: &'a str,
    pub worktree_path: &'a str,
}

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

/// `repositoryQueryServerFor(intelligence, request)`, as `lend` answers it: `{ mcpServers,
/// notices }`, or `None` where a binary is cached and the delivery is Node's.
pub fn lend(store: &Store, root: &Path, turn: &Turn<'_>) -> Outcome<Option<Value>> {
    let nothing = || Ok(Some(json!({ "mcpServers": [], "notices": [] })));
    let Some(resolved) = runtime(store, root)? else {
        return nothing();
    };
    let Some(target) = target_of(turn) else {
        return nothing();
    };
    let Resolved::Absent { reason, .. } = resolved else {
        return Ok(None);
    };
    let service = Service {
        store,
        unavailable: &reason,
    };
    // Asked first, as the TypeScript asks it: it reconciles the row, and finds no server.
    service.agent_mcp_config(&target)?;
    // The machine cannot index, which wins outright: no rebuild is attempted.
    let blocked = service.unavailable_reason();
    let notice = format!(
        "Repository intelligence is unavailable to {} on this run: {}. The run goes ahead with the filesystem and git tools every agent has always had.",
        turn.agent_name,
        without_trailing_stop(&blocked)
    );
    Ok(Some(json!({ "mcpServers": [], "notices": [notice] })))
}

/// `syncRepositoryIndexAtHandover(intelligence, request)`: `{ notice }`, or `None` where a binary
/// is cached and the sync is Node's.
pub fn sync_index(store: &Store, root: &Path, turn: &Turn<'_>) -> Outcome<Option<Value>> {
    let nothing = || Ok(Some(json!({ "notice": null })));
    let Some(resolved) = runtime(store, root)? else {
        return nothing();
    };
    let Some(target) = target_of(turn) else {
        return nothing();
    };
    let Resolved::Absent { reason, .. } = resolved else {
        return Ok(None);
    };
    let service = Service {
        store,
        unavailable: &reason,
    };
    // A ready index the machine can no longer open is stale, and nothing stale is synced.
    if service.resolve_status(&target)? != QUERYABLE {
        return nothing();
    }
    // Unreachable with no binary: `resolveStatus` moves every ready row it probes here.
    Ok(None)
}
