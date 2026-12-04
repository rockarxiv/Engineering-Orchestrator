//! The pack's `worktrees:list` and `worktrees:release` (`ipc/worktreeCommands.ts`, D-04, G-03),
//! answered on the core's actor under `pack-developer`: the contract's request schemas as zod
//! parses them, the handlers, and the `IpcResult` envelope.

use eo_core::core::store::{Outcome, Store};
use eo_core::ported::{expected, object, ok, refused};
use serde_json::{Value, json};

use super::branch_prefix::branch_prefix;
use super::dispatch_workspace::{all_worktree_configs, release_worktree};
use super::state::{active_runs, config_text, get_item, items_including_archived};
use super::worktrees::{RemoveOptions, list_held_worktrees};

/// The channels.
pub const CHANNELS: [&str; 2] = ["worktrees:list", "worktrees:release"];

/// `activeItemKeys(db)`.
fn active_item_keys(store: &Store) -> Outcome<Vec<String>> {
    let mut keys = Vec::new();
    for run in active_runs(store)? {
        if let Some(id) = run["itemId"].as_str()
            && let Some(item) = get_item(store, id)?
            && let Some(key) = item["key"].as_str()
        {
            keys.push(key.to_owned());
        }
    }
    Ok(keys)
}

/// `listWorktreesCommand(db, input)`.
pub async fn list_worktrees(
    store: &Store,
    repository_id: Option<&str>,
    worktree_root: Option<&str>,
) -> Outcome<Value> {
    let repositories: Vec<_> = all_worktree_configs(store, worktree_root)?
        .into_iter()
        .filter(|(workspace, _)| {
            repository_id.is_none_or(|wanted| workspace["id"].as_str() == Some(wanted))
        })
        .collect();
    if repositories.is_empty() {
        return Ok(json!({
            "worktrees": [],
            "problem": "No repository is configured yet, so there are no worktrees.",
        }));
    }
    let active = active_item_keys(store)?;
    let mut state_by_key: Vec<(String, Value)> = Vec::new();
    for item in items_including_archived(store)? {
        let key = item["key"].as_str().unwrap_or_default().to_owned();
        match state_by_key.iter_mut().find(|(held, _)| *held == key) {
            Some((_, state)) => *state = item["stepId"].clone(),
            None => state_by_key.push((key, item["stepId"].clone())),
        }
    }
    let mut worktrees = Vec::new();
    let mut problems = Vec::new();
    let prefix = branch_prefix(store).await?;
    for (workspace, config) in repositories {
        let held = match list_held_worktrees(&config, &prefix).await {
            Ok(held) => held,
            Err(refusal) => {
                problems.push(refusal.reason);
                continue;
            }
        };
        for entry in held {
            let state = state_by_key
                .iter()
                .find(|(key, _)| *key == entry.item_key)
                .map_or(Value::Null, |(_, state)| state.clone());
            worktrees.push(json!({
                "itemKey": entry.item_key,
                "path": entry.path,
                "branch": entry.branch,
                "sizeBytes": entry.size_bytes,
                "uncommittedChanges": entry.uncommitted_changes,
                "itemState": state,
                "inUse": active.contains(&entry.item_key),
                "repositoryId": workspace["id"],
                "repositoryName": config_text(&workspace, "name"),
            }));
        }
    }
    Ok(json!({
        "worktrees": worktrees,
        "problem": if problems.is_empty() { Value::Null } else { json!(problems.join("\n\n")) },
    }))
}

/// `releaseWorktreeCommand(db, input)`, and the `config:changed` its handler pushes on a release.
pub async fn release(
    store: &Store,
    item_key: &str,
    repository_id: Option<&str>,
    force: bool,
    worktree_root: Option<&str>,
) -> Outcome<Value> {
    let item = items_including_archived(store)?
        .into_iter()
        .find(|candidate| candidate["key"] == item_key);
    let wanted = item
        .as_ref()
        .and_then(|item| item["workspaceId"].as_str().map(str::to_owned))
        .or_else(|| repository_id.map(str::to_owned));
    let config = all_worktree_configs(store, worktree_root)?
        .into_iter()
        .find(|(workspace, _)| workspace["id"].as_str() == wanted.as_deref())
        .map(|(_, config)| config);
    let Some(config) = config else {
        return Ok(json!({
            "released": false,
            "reason": format!("Could not work out which repository {item_key} belongs to."),
        }));
    };
    if active_item_keys(store)?.iter().any(|key| key == item_key) {
        return Ok(json!({
            "released": false,
            "reason": format!("{item_key} has a run in progress — cancel it first, or wait for it to finish."),
        }));
    }
    let options = RemoveOptions {
        force,
        ..RemoveOptions::default()
    };
    Ok(
        match release_worktree(store, &config, item_key, options).await? {
            Ok(()) => {
                store.push("config:changed", json!({}));
                json!({ "released": true, "reason": null })
            }
            Err(refused) => json!({ "released": false, "reason": refused.reason }),
        },
    )
}

/// `worktrees:list`'s request: `{ repositoryId: z.string().nullable() }`.
fn list_input(payload: Option<&Value>) -> Result<Option<String>, Vec<String>> {
    let fields = object(payload)?;
    match fields.get("repositoryId") {
        Some(Value::Null) => Ok(None),
        Some(Value::String(id)) => Ok(Some(id.clone())),
        other => Err(vec![expected("string", other)]),
    }
}

/// `worktrees:release`'s request.
fn release_input(payload: Option<&Value>) -> Result<(String, Option<String>, bool), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let key = match fields.get("itemKey") {
        Some(Value::String(key)) if key.is_empty() => {
            issues.push("Too small: expected string to have >=1 characters".to_owned());
            None
        }
        Some(Value::String(key)) => Some(key.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let repository = match fields.get("repositoryId") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(id)) => Some(Some(id.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let force = match fields.get("force") {
        None => Some(false),
        Some(Value::Bool(force)) => Some(*force),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    };
    match (key, repository, force) {
        (Some(key), Some(repository), Some(force)) if issues.is_empty() => {
            Ok((key, repository, force))
        }
        _ => Err(issues),
    }
}

/// `channel`'s answer to `payload` in the `IpcResult` envelope, or `None` for a channel that is
/// not the pack's.
pub async fn answer(
    store: &Store,
    channel: &str,
    payload: Option<&Value>,
    worktree_root: Option<&str>,
) -> Option<Value> {
    let answered = match channel {
        "worktrees:list" => match list_input(payload) {
            Err(issues) => return Some(refused(channel, issues)),
            Ok(repository) => list_worktrees(store, repository.as_deref(), worktree_root).await,
        },
        "worktrees:release" => match release_input(payload) {
            Err(issues) => return Some(refused(channel, issues)),
            Ok((key, repository, force)) => {
                release(store, &key, repository.as_deref(), force, worktree_root).await
            }
        },
        _ => return None,
    };
    Some(match answered {
        Ok(data) => ok(data),
        Err(thrown) => {
            eprintln!("[eo-core] {channel} could not be answered: {}", thrown.0);
            json!({ "ok": false, "error": { "message": "Internal error" } })
        }
    })
}
