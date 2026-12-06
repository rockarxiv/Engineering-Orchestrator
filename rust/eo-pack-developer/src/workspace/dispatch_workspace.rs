//! `workspace/dispatchWorkspace.ts`: the git kind's `prepare` in either of its modes (G-01,
//! EO-296), and the releases — one item's checkout when it settles (G-03), the stale ones at
//! start and on resume (E-04, EO-177), and the index records of checkouts that are gone (EO-174).
//!
//! Where a new branch is cut from (the stack target, `stack_target`) and the restack of a branch
//! already cut (`restack`) are P1b's, called here; the restack only where the item's own record
//! says there is anything to restack.

use eo_core::core::store::{Outcome, Store};
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Value, json};

use super::GIT_WORKTREE_KIND;
use super::branch_prefix::branch_prefix;
use super::git;
use super::restack::restack_on_dependency;
use super::stack_target::resolve_start_point;
use super::state::{
    config_text, enqueue_jira, get_git_workspace, get_item, get_item_by_key, git_state_of,
    git_text, jira_state_of, list_git_workspaces, resolved_mode, step_for_item,
    step_picked_workspace, update_git, workspace_for,
};
use super::work_name::work_name_for;
use super::worktrees::{
    self, BranchNaming, RemovalRefusal, RemovalRefused, RemoveOptions, RunOptions,
    StartPointResolver, WorktreeConfig, exclude_eo_directories, list_stale_worktrees,
    worktree_path_for,
};

/// `INTERPRET_ACTION`.
const INTERPRET_ACTION: &str = "interpret";

/// `configFor(workspace, worktreeRoot)`.
pub fn config_for(workspace: &Value, worktree_root: Option<&str>) -> WorktreeConfig {
    WorktreeConfig {
        repo_path: config_text(workspace, "repoPath"),
        base_branch: config_text(workspace, "baseBranch"),
        worktree_root: worktree_root.map(str::to_owned),
    }
}

/// `worktreeConfigFor(db, workspaceId, worktreeRoot)`.
pub fn worktree_config_for(
    store: &Store,
    workspace_id: Option<&str>,
    worktree_root: Option<&str>,
) -> Outcome<Option<WorktreeConfig>> {
    let Some(id) = workspace_id else {
        return Ok(None);
    };
    Ok(get_git_workspace(store, id)?.map(|workspace| config_for(&workspace, worktree_root)))
}

/// `allWorktreeConfigs(db, worktreeRoot)`.
pub fn all_worktree_configs(
    store: &Store,
    worktree_root: Option<&str>,
) -> Outcome<Vec<(Value, WorktreeConfig)>> {
    Ok(list_git_workspaces(store)?
        .into_iter()
        .map(|workspace| {
            let config = config_for(&workspace, worktree_root);
            (workspace, config)
        })
        .collect())
}

/// `prepared(workspaceId, cwd)`.
fn prepared(workspace_id: Value, cwd: &str) -> Value {
    json!({ "ok": true, "workspace": { "cwd": cwd, "kind": GIT_WORKTREE_KIND, "workspaceId": workspace_id } })
}

fn refusal(reason: String) -> Value {
    json!({ "ok": false, "reason": reason })
}

/// The git kind's `prepare(item, action)` (`createWorktreeWorkspace`): `{ ok: true, workspace }`
/// or `{ ok: false, reason, options? }`.
pub async fn prepare(
    store: &Store,
    worktree_root: Option<&str>,
    item: &Value,
    action: &str,
    signal: Option<&AbortSignal>,
) -> Result<Value, String> {
    prepare_reporting(store, worktree_root, item, action, signal, None).await
}

/// The same, with `request.onProgress`: what a builtin step that prepares its own checkout
/// reports as it goes (`prepareWorkspace(item, action, { onProgress: report })`, rust/W8.md P3b).
pub async fn prepare_reporting(
    store: &Store,
    worktree_root: Option<&str>,
    item: &Value,
    action: &str,
    signal: Option<&AbortSignal>,
    progress: Option<&dyn Fn(&str)>,
) -> Result<Value, String> {
    let key = item["key"].as_str().unwrap_or_default();
    let item_type = item["type"].as_str().unwrap_or_default();
    let options = RunOptions { signal, progress };
    let mode = if action == INTERPRET_ACTION {
        "read".to_owned()
    } else {
        resolved_mode(store, item).map_err(|thrown| thrown.0)?
    };

    if mode == "read" {
        let picked = step_picked_workspace(store, item).map_err(|thrown| thrown.0)?;
        let readable = workspace_for(store, item)
            .map_err(|thrown| thrown.0)?
            .filter(|workspace| workspace["kind"] == GIT_WORKTREE_KIND);
        let Some(readable) = readable else {
            return Ok(refusal(format!(
                "{key} has no repository to read. Attach one to its project before running {action}."
            )));
        };
        let repo_path = config_text(&readable, "repoPath");
        exclude_eo_directories(&repo_path, options).await;
        let id = picked.map_or_else(
            || item["workspaceId"].clone(),
            |picked| picked["id"].clone(),
        );
        return Ok(prepared(id, &repo_path));
    }

    let picked = step_picked_workspace(store, item)
        .map_err(|thrown| thrown.0)?
        .filter(|workspace| workspace["kind"] == GIT_WORKTREE_KIND);
    let own_id = item["workspaceId"].as_str();
    if picked.is_none() && own_id.is_none() {
        return Ok(refusal(format!(
            "{key} is a {item_type} with no repository assigned. Assign it to a repository before running {action}."
        )));
    }
    let workspace = match picked {
        Some(picked) => Some(picked),
        None => match own_id {
            Some(id) => get_git_workspace(store, id).map_err(|thrown| thrown.0)?,
            None => None,
        },
    };
    let Some(workspace) = workspace else {
        return Ok(refusal(format!(
            "{key} is a {item_type} whose repository no longer exists in EO. Assign it to a repository before running {action}."
        )));
    };
    let workspace_id = workspace["id"].as_str().unwrap_or_default().to_owned();
    let config = config_for(&workspace, worktree_root);

    let state = git_state_of(item);
    let recorded = git_text(&state, "branch");
    let named_branch = state["namedBranch"] == true;
    let attached_at = git_text(&state, "attachedAt");
    let naming = match &recorded {
        None => BranchNaming {
            name: Some(work_name_for(store, item).map_err(|thrown| thrown.0)?),
            prefix: Some(branch_prefix(store).await.map_err(|thrown| thrown.0)?),
            ..BranchNaming::default()
        },
        Some(branch) => BranchNaming {
            branch: Some(branch.clone()),
            named_remote: named_branch.then(|| config_text(&workspace, "forgeRemote")),
            ..BranchNaming::default()
        },
    };

    // Where a new branch is cut from: the stack target, which says where the cut was made when it
    // stacks on a dependency (EO-780).
    let stacked_on = std::cell::RefCell::new(Value::Null);
    let item_id = item["id"].as_str().unwrap_or_default().to_owned();
    let start_point: StartPointResolver<'_> = Box::new(|| {
        let stacked_on = &stacked_on;
        let workspace = &workspace;
        Box::pin(async move {
            let (value, cut) =
                resolve_start_point(store, workspace, item, signal, options.progress).await?;
            if let Some(cut) = cut {
                *stacked_on.borrow_mut() = cut;
            }
            Ok(value)
        })
    });
    let worktree =
        match worktrees::ensure_worktree(&config, key, Some(start_point), &naming, options).await {
            Ok(worktree) => worktree,
            Err(refused) => {
                let mut answer = refusal(refused.reason);
                if let Some(options) = refused.options {
                    answer["options"] = json!(options);
                }
                return Ok(answer);
            }
        };
    let stacked_on = stacked_on.into_inner();
    if !stacked_on.is_null() {
        update_git(store, &item_id, &[("stackedOn", stacked_on)]).map_err(|thrown| thrown.0)?;
    } else if !named_branch {
        // Restacked onto its dependency's new tip (EO-780), where its record says it stacks.
        let current = get_item(store, &item_id)
            .map_err(|thrown| thrown.0)?
            .unwrap_or_else(|| item.clone());
        let now = git_state_of(&current);
        let restacks =
            !now["stackedOn"].is_null() && !now["branch"].is_null() && now["namedBranch"] != true;
        if restacks
            && let Err(reason) = restack_on_dependency(
                store,
                &workspace,
                item,
                &worktree.path,
                signal,
                options.progress,
            )
            .await
        {
            return Ok(refusal(reason));
        }
    }

    if named_branch && attached_at.is_none() {
        let tip = git::run(&["rev-parse", "--verify", "HEAD^{commit}"], &worktree.path).await;
        match tip {
            Ok(tip) if !tip.is_empty() => {
                update_git(store, &item_id, &[("attachedAt", json!(tip))])
                    .map_err(|thrown| thrown.0)?;
                if let Some(progress) = options.progress {
                    progress(&format!(
                        "\"{}\" is a branch named on this ticket, so only commits after {} count as this ticket's work.",
                        worktree.branch,
                        tip.chars().take(12).collect::<String>()
                    ));
                }
            }
            other => {
                let why = match other {
                    Ok(_) => "git printed nothing".to_owned(),
                    Err(error) => error,
                };
                return Ok(refusal(format!(
                    "Checked out \"{}\" for {key}, but could not read which commit it is on, so EO cannot tell its own commits from the ones already there: {why}. Reply to retry.",
                    worktree.branch
                )));
            }
        }
    }

    if recorded.as_deref() != Some(worktree.branch.as_str())
        || (named_branch && attached_at.is_none())
    {
        if recorded.as_deref() != Some(worktree.branch.as_str()) {
            update_git(store, &item_id, &[("branch", json!(worktree.branch))])
                .map_err(|thrown| thrown.0)?;
        }
        if let (Some(jira_key), true) = jira_state_of(item) {
            if let Some(progress) = options.progress {
                progress(&format!("Told {jira_key} which branch the work is on."));
            }
            enqueue_jira(
                store,
                &item_id,
                &workspace_id,
                "branch",
                &json!({ "branch": worktree.branch }),
            )
            .map_err(|thrown| thrown.0)?;
        }
    }
    Ok(prepared(json!(workspace_id), &worktree.path))
}

/// `releaseWorktree(db, config, itemKey, options)`: the checkout removed with the branch the item
/// actually has, and its index records forgotten once it is gone (EO-174).
pub async fn release_worktree(
    store: &Store,
    config: &WorktreeConfig,
    item_key: &str,
    options: RemoveOptions,
) -> Outcome<Result<(), RemovalRefused>> {
    let item = get_item_by_key(store, item_key)?;
    let mut options = options;
    if let Some(item) = &item {
        let state = git_state_of(item);
        if let Some(branch) = git_text(&state, "branch").filter(|branch| !branch.is_empty()) {
            options.branch = Some(branch);
            options.named_branch = state["namedBranch"] == true;
        }
    }
    let removed = worktrees::remove_worktree(config, item_key, &options).await;
    if removed.is_ok()
        && let Some(id) = item.as_ref().and_then(|item| item["id"].as_str())
    {
        delete_repository_indexes_for_item(store, id)?;
    }
    Ok(removed)
}

/// `deleteRepositoryIndexesForItem(db, itemId)`: how many there were.
fn delete_repository_indexes_for_item(store: &Store, item_id: &str) -> Outcome<usize> {
    store.write(|connection| {
        let doomed: i64 = connection.query_row(
            "SELECT count(*) FROM repository_indexes WHERE repository_indexes.item_id = ?1",
            [item_id],
            |row| row.get(0),
        )?;
        if doomed > 0 {
            connection.execute(
                "DELETE FROM repository_indexes WHERE repository_indexes.item_id = ?1",
                [item_id],
            )?;
        }
        Ok(usize::try_from(doomed).unwrap_or_default())
    })
}

/// `forgetIndexesForReleasedWorktrees(db, worktreeRoot)`: the keys whose index records went with
/// a checkout that is no longer on disk.
pub fn forget_indexes_for_released_worktrees(
    store: &Store,
    worktree_root: Option<&str>,
) -> Outcome<Vec<String>> {
    let roots: std::collections::HashSet<String> = all_worktree_configs(store, worktree_root)?
        .iter()
        .filter_map(|(workspace, _)| workspace["id"].as_str().map(str::to_owned))
        .collect();
    let rows: Vec<(String, Option<String>)> = store.read(|connection| {
        let mut statement = connection.prepare(
            "SELECT workspace_id, item_id FROM repository_indexes ORDER BY repository_indexes.id ASC",
        )?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    })?;
    let root = worktree_root
        .map(str::to_owned)
        .unwrap_or_else(worktrees::default_worktree_root);
    let mut forgotten = Vec::new();
    for (workspace_id, item_id) in rows {
        let Some(item_id) = item_id else {
            continue;
        };
        let Some(item) = get_item(store, &item_id)? else {
            continue;
        };
        if !roots.contains(&workspace_id) {
            continue;
        }
        let key = item["key"].as_str().unwrap_or_default();
        if std::path::Path::new(&worktree_path_for(key, &root)).exists() {
            continue;
        }
        if delete_repository_indexes_for_item(store, &item_id)? > 0 {
            forgotten.push(key.to_owned());
        }
    }
    Ok(forgotten)
}

/// `releaseWorktreeFor(db, item, worktreeRoot)`: `Some(Ok)` released, `Some(Err(reason))` kept,
/// `None` where there was nothing to release.
pub async fn release_worktree_for(
    store: &Store,
    item: &Value,
    worktree_root: Option<&str>,
) -> Outcome<Option<Result<(), String>>> {
    let Some(config) = worktree_config_for(store, item["workspaceId"].as_str(), worktree_root)?
    else {
        return Ok(None);
    };
    let key = item["key"].as_str().unwrap_or_default();
    let removed = release_worktree(store, &config, key, RemoveOptions::default()).await?;
    Ok(Some(removed.map_err(|refused| refused.reason)))
}

/// `stillOnItsWay(db, itemKey)`: an item on a step that is not terminal (EO-177); a step EO
/// cannot resolve counts as still going.
pub fn still_on_its_way(store: &Store, item_key: &str) -> Outcome<bool> {
    let Some(item) = get_item_by_key(store, item_key)? else {
        return Ok(false);
    };
    if item["stepId"].is_null() {
        return Ok(false);
    }
    Ok(match step_for_item(store, &item)? {
        None => true,
        Some(step) => step["isTerminal"] != true,
    })
}

/// `WorktreeCleanupSummary`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CleanupSummary {
    pub removed: Vec<String>,
    pub kept_with_changes: Vec<String>,
    pub removal_failed: Vec<(String, String)>,
}

/// `releaseStaleWorktrees(db, hasActiveRun, worktreeRoot)`: never forces, never a live item's.
pub async fn release_stale_worktrees(
    store: &Store,
    has_active_run: &dyn Fn(&str) -> bool,
    worktree_root: Option<&str>,
) -> Outcome<CleanupSummary> {
    let mut summary = CleanupSummary::default();
    let prefix = branch_prefix(store).await?;
    for (_, config) in all_worktree_configs(store, worktree_root)? {
        let Ok(stale) = list_stale_worktrees(&config, has_active_run, &prefix).await else {
            continue;
        };
        for entry in stale {
            if still_on_its_way(store, &entry.item_key)? {
                continue;
            }
            match release_worktree(store, &config, &entry.item_key, RemoveOptions::default())
                .await?
            {
                Ok(()) => summary.removed.push(entry.item_key),
                Err(RemovalRefused {
                    refusal: RemovalRefusal::UncommittedChanges,
                    ..
                }) => summary.kept_with_changes.push(entry.item_key),
                Err(RemovalRefused { reason, .. }) => {
                    summary.removal_failed.push((entry.item_key, reason));
                }
            }
        }
    }
    Ok(summary)
}
