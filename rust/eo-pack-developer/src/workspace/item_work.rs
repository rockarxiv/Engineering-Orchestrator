//! What deleting items asks of the checkouts (`ipc/deleteItemCommand.ts`' `itemWorkDoors`, the
//! core's `items:delete` and `projects:delete`, S13a): the worktrees the doomed items hold, one
//! removed, and their reference checkouts released. The Jira issue's deletion is P4's.

use eo_core::core::store::{Outcome, Store};
use serde_json::{Value, json};

use super::branch_prefix::branch_prefix;
use super::dispatch_workspace::all_worktree_configs;
use super::reference_checkouts::release_reference_checkouts;
use super::worktrees::{RemoveOptions, WorktreeConfig, list_held_worktrees, remove_worktree};

/// A `WorktreeConfig` as it crosses the link.
fn config_json(config: &WorktreeConfig) -> Value {
    let mut fields = json!({ "repoPath": config.repo_path, "baseBranch": config.base_branch });
    if let Some(root) = &config.worktree_root {
        fields["worktreeRoot"] = json!(root);
    }
    fields
}

/// A `WorktreeConfig` as it came back over the link.
fn config_of(value: &Value) -> WorktreeConfig {
    let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
    WorktreeConfig {
        repo_path: text("repoPath"),
        base_branch: text("baseBranch"),
        worktree_root: value["worktreeRoot"].as_str().map(str::to_owned),
    }
}

/// `heldWorktreesFor(db, doomed, worktreeRoot)`: the checkouts the doomed items hold, in the
/// repositories they live in.
pub async fn held_worktrees(
    store: &Store,
    doomed: &[Value],
    worktree_root: Option<&str>,
) -> Outcome<Value> {
    let wanted: Vec<&str> = doomed
        .iter()
        .filter_map(|item| item["key"].as_str())
        .collect();
    let workspace_ids: Vec<&str> = doomed
        .iter()
        .filter_map(|item| item["workspaceId"].as_str())
        .collect();
    let mut found = Vec::new();
    let prefix = branch_prefix(store).await?;
    for (workspace, config) in all_worktree_configs(store, worktree_root)? {
        if !workspace["id"]
            .as_str()
            .is_some_and(|id| workspace_ids.contains(&id))
        {
            continue;
        }
        let Ok(held) = list_held_worktrees(&config, &prefix).await else {
            continue;
        };
        for entry in held {
            if wanted.contains(&entry.item_key.as_str()) {
                found.push(json!({
                    "key": entry.item_key,
                    "path": entry.path,
                    "config": config_json(&config),
                    "uncommittedChanges": entry.uncommitted_changes,
                }));
            }
        }
    }
    Ok(Value::Array(found))
}

/// `removeWorktree` as the door asks it: `{ removed: true }` or `{ removed: false, reason }`.
pub async fn remove_held_worktree(entry: &Value, force: bool) -> Value {
    let options = RemoveOptions {
        force,
        ..RemoveOptions::default()
    };
    let key = entry["key"].as_str().unwrap_or_default();
    match remove_worktree(&config_of(&entry["config"]), key, &options).await {
        Ok(()) => json!({ "removed": true }),
        Err(refused) => json!({ "removed": false, "reason": refused.reason }),
    }
}

/// One of the core's `items.<method>` calls, where the checkouts answer it.
pub async fn call(
    store: &Store,
    method: &str,
    args: &Value,
    worktree_root: Option<&str>,
) -> Option<Result<Value, String>> {
    Some(match method {
        "heldWorktrees" => {
            let doomed = args["doomed"].as_array().cloned().unwrap_or_default();
            held_worktrees(store, &doomed, worktree_root)
                .await
                .map_err(|thrown| thrown.0)
        }
        "removeWorktree" => Ok(remove_held_worktree(&args["entry"], args["force"] == true).await),
        "releaseReferenceCheckouts" => {
            let item = &args["item"];
            release_reference_checkouts(
                store,
                item["id"].as_str().unwrap_or_default(),
                item["key"].as_str().unwrap_or_default(),
            )
            .await
            .map(|_| Value::Null)
            .map_err(|thrown| thrown.0)
        }
        _ => return None,
    })
}
