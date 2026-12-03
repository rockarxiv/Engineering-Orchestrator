//! `workspace/restack.ts` (EO-780, rust/W8.md P1b): a stacked item's branch kept on its
//! dependency's. Before a dispatch works in the item's worktree, the dependency's tip is compared
//! with the commit the branch was cut from; where it has moved, the item's own commits are carried
//! across with `git rebase --onto <tip> <recorded>`, and once the dependency has merged, onto the
//! remote base branch, the record cleared. A conflict is taken back and refused, naming the files.

use eo_core::core::store::Store;
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Value, json};

use super::git::{self, RebaseOptions, is_ancestor, rebase_onto_base};
use super::merge_state::{MergeState, MergeStateInput, resolve_merge_state};
use super::remote_ref::{RemoteRefResolution, resolve_remote_ref};
use super::stack_target::{base_ref_for, utf16_prefix};
use super::state::{config_text, get_item, git_state_of, update_git};
use super::work_name::item_branch_name;

fn thrown(thrown: eo_core::core::store::Thrown) -> String {
    thrown.0
}

/// `short(commit)`.
fn short(commit: &str) -> String {
    utf16_prefix(commit, 12)
}

/// `restackOnDependency(db, workspace, item, { worktreePath, signal, onProgress })`: `Ok` where
/// there was nothing to do or it was done, the refusal otherwise.
pub async fn restack_on_dependency(
    store: &Store,
    workspace: &Value,
    item: &Value,
    worktree_path: &str,
    signal: Option<&AbortSignal>,
    progress: Option<&dyn Fn(&str)>,
) -> Result<(), String> {
    let say = |text: &str| {
        if let Some(progress) = progress {
            progress(text);
        }
    };
    let item_id = item["id"].as_str().unwrap_or_default().to_owned();
    let current = get_item(store, &item_id)
        .map_err(thrown)?
        .unwrap_or_else(|| item.clone());
    let state = git_state_of(&current);
    let (Some(stacked_on), Some(branch)) = (
        state
            .get("stackedOn")
            .filter(|value| !value.is_null())
            .cloned(),
        state["branch"].as_str().map(str::to_owned),
    ) else {
        return Ok(());
    };
    if state["namedBranch"] == true {
        return Ok(());
    }
    let recorded = stacked_on["commit"].as_str().unwrap_or_default().to_owned();
    let repo_path = config_text(workspace, "repoPath");
    let remote = config_text(workspace, "forgeRemote");
    let base_branch = config_text(workspace, "baseBranch");

    let Some(dependency) =
        get_item(store, stacked_on["itemId"].as_str().unwrap_or_default()).map_err(thrown)?
    else {
        say(&format!(
            "\"{branch}\" was cut from a ticket that no longer exists, so there is nothing to restack it on; it is left as it is."
        ));
        return Ok(());
    };
    let dependency_key = dependency["key"].as_str().unwrap_or_default().to_owned();
    let dependency_branch = item_branch_name(store, &dependency).await.map_err(thrown)?;
    let merge_state = resolve_merge_state(&MergeStateInput {
        repo_path: &repo_path,
        branch: &dependency_branch,
        base_branch: &base_branch,
        remote: &remote,
        forge_kind: workspace["config"]["forgeKind"].as_str(),
        signal,
    })
    .await;
    if signal.is_some_and(AbortSignal::aborted) {
        return Err(format!("Restacking \"{branch}\" was cancelled."));
    }
    if merge_state == MergeState::Closed {
        say(&format!(
            "{dependency_key}'s pull request was closed without merging, so \"{branch}\" is left on {} for now.",
            short(&recorded)
        ));
        return Ok(());
    }

    let (target, target_name) = if merge_state == MergeState::Merged {
        let base = base_ref_for(&json!({ "kind": "base" }), workspace, signal).await?;
        let Some(commit) = commit_of(&repo_path, &base).await else {
            return Err(format!(
                "{dependency_key} has merged, and EO could not read which commit `{base}` is on to restack \"{branch}\" onto it. Reply to retry."
            ));
        };
        (commit, base)
    } else {
        let Some((reference, commit)) =
            dependency_tip(&repo_path, &remote, &dependency_branch, signal).await
        else {
            say(&format!(
                "{dependency_key}'s branch \"{dependency_branch}\" is not in this repository or on {remote}, so \"{branch}\" is left on {}.",
                short(&recorded)
            ));
            return Ok(());
        };
        if commit == recorded {
            return Ok(());
        }
        (commit, reference)
    };

    let dependency_id = dependency["id"].clone();
    if !is_ancestor(&repo_path, &recorded, &branch).await {
        if is_ancestor(&repo_path, &target, &branch).await {
            let stacked = if merge_state == MergeState::Merged {
                Value::Null
            } else {
                json!({ "itemId": dependency_id, "commit": target })
            };
            update_git(store, &item_id, &[("stackedOn", stacked)]).map_err(thrown)?;
            say(&format!(
                "\"{branch}\" is already on {target_name}, so there was nothing to restack."
            ));
            return Ok(());
        }
        say(&format!(
            "\"{branch}\" no longer has {}, the commit of {dependency_key}'s branch it was cut from, so EO cannot tell its commits from {dependency_key}'s and left it as it is.",
            short(&recorded)
        ));
        return Ok(());
    }

    let why = if merge_state == MergeState::Merged {
        format!("{dependency_key} has merged")
    } else {
        format!(
            "{dependency_key}'s branch \"{dependency_branch}\" has moved from {} to {}",
            short(&recorded),
            short(&target)
        )
    };
    say(&format!(
        "{why}, so \"{branch}\" is being restacked onto {target_name}."
    ));

    let rebased = rebase_onto_base(
        &repo_path,
        &branch,
        &target,
        RebaseOptions {
            worktree_path: Some(worktree_path),
            from: Some(&recorded),
            signal,
        },
    )
    .await;
    if let Err(refused) = rebased {
        let files = if refused.conflicts.is_empty() {
            String::new()
        } else {
            format!(
                " It stopped on a conflict in {}.",
                refused
                    .conflicts
                    .iter()
                    .map(|file| format!("`{file}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let key = item["key"].as_str().unwrap_or_default();
        return Err(format!(
            "{key} is built on {dependency_key}, and {why}. EO tried to carry {key}'s own commits across with `git rebase --onto {target} {recorded}` and could not.{files} The rebase was taken back, so \"{branch}\" and its worktree are as they were.\n\n{}\n\nResolve it by hand in {} — that same rebase, then `git rebase --continue` — or change {dependency_key}'s branch, then reply to retry.",
            refused.error,
            git::code_span(worktree_path)
        ));
    }

    if merge_state == MergeState::Merged {
        update_git(
            store,
            &item_id,
            &[("stackedOn", Value::Null), ("restacked", json!(true))],
        )
        .map_err(thrown)?;
        say(&format!(
            "Restacked \"{branch}\" onto {target_name}; it is no longer stacked on {dependency_key}."
        ));
    } else {
        update_git(
            store,
            &item_id,
            &[
                (
                    "stackedOn",
                    json!({ "itemId": dependency_id, "commit": target }),
                ),
                ("restacked", json!(true)),
            ],
        )
        .map_err(thrown)?;
        say(&format!("Restacked \"{branch}\" onto {}.", short(&target)));
    }
    Ok(())
}

/// `dependencyTip(repoPath, remote, branch)`: the remote-tracking ref after a fetch, else the local
/// branch, with the commit each is at.
pub async fn dependency_tip(
    repo_path: &str,
    remote: &str,
    branch: &str,
    signal: Option<&AbortSignal>,
) -> Option<(String, String)> {
    if let RemoteRefResolution::Remote { reference, .. } =
        resolve_remote_ref(repo_path, remote, branch, signal).await
        && let Some(commit) = commit_of(repo_path, &reference).await
    {
        return Some((reference, commit));
    }
    let local = commit_of(repo_path, &format!("refs/heads/{branch}")).await?;
    Some((branch.to_owned(), local))
}

/// `commitOf(repoPath, ref)`.
async fn commit_of(repo_path: &str, reference: &str) -> Option<String> {
    git::run(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
        repo_path,
    )
    .await
    .ok()
    .filter(|commit| !commit.is_empty())
}

/// `restackFor(db, workspace, item, worktreePath, signal)`'s answer, as `kinds.restack` carried it.
pub async fn restack_answer(
    store: &Store,
    workspace: &Value,
    item: &Value,
    worktree_path: &str,
    signal: Option<&AbortSignal>,
) -> Value {
    match restack_on_dependency(store, workspace, item, worktree_path, signal, None).await {
        Ok(()) => json!({ "ok": true }),
        Err(reason) => json!({ "ok": false, "reason": reason }),
    }
}
