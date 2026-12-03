//! Where an item's branch is cut from and rebased onto (rust/W8.md P1b): `stackTarget.ts`
//! (`resolveItemStackTarget`, `branchFor`, `baseRefFor`), `stackAnswer.ts`
//! (`resolveStackTargetWithAnswer`, `recordedStackAnswer`) and `dispatchWorkspace.ts`'
//! `resolveStartPoint`, which `prepare` cuts a new branch from (`kinds.startPoint` until now).
//!
//! The dependencies are gathered from the store, each one's merge state asked of the forge or of
//! git (`merge_state`), and the decision is the gated port's (`stack_decision`). A person's answer
//! to a tie is read back out of the thread (invariant 4), and a branch it names must exist
//! (invariant 5).

use eo_core::core::store::Store;
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Value, json};

use super::git;
use super::merge_state::{MergeStateInput, resolve_merge_state};
use super::remote_ref::{RemoteRefResolution, resolve_remote_ref};
use super::stack_decision::{
    dependency_closure, names_item, read_stack_answer, resolve_stack_target, stacks_on,
};
use super::state::{config_text, get_item, git_state_of, git_text};
use super::work_name::item_branch_name;
use super::worktrees::Refusal;

fn thrown(thrown: eo_core::core::store::Thrown) -> String {
    thrown.0
}

/// One `item_deps` row: `(item, depends on, wait)`, an unknown rule read as `finished`.
fn edges(store: &Store, item_id: Option<&str>) -> Result<Vec<(String, String, String)>, String> {
    store
        .read(|connection| {
            let sql = match item_id {
                Some(_) => "SELECT item_id, depends_on_id, wait FROM item_deps WHERE item_deps.item_id = ?1",
                None => "SELECT item_id, depends_on_id, wait FROM item_deps",
            };
            let mut statement = connection.prepare(sql)?;
            let read = |row: &rusqlite::Row<'_>| {
                let wait: Option<String> = row.get(2)?;
                let wait = wait
                    .filter(|wait| ["finished", "reached", "none"].contains(&wait.as_str()))
                    .unwrap_or_else(|| "finished".to_owned());
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, wait))
            };
            let rows = match item_id {
                Some(id) => statement.query_map([id], read)?.collect::<rusqlite::Result<Vec<_>>>()?,
                None => statement.query_map([], read)?.collect::<rusqlite::Result<Vec<_>>>()?,
            };
            Ok(rows)
        })
        .map_err(thrown)
}

/// `resolveItemStackTarget(db, workspace, item, run, refExists, options)`: a `StackTargetDecision`.
pub async fn resolve_item_stack_target(
    store: &Store,
    workspace: &Value,
    item: &Value,
    signal: Option<&AbortSignal>,
) -> Result<Value, String> {
    let state = git_state_of(item);
    if !state["baseBranch"].is_null() || state["namedBranch"] == true {
        return resolve_stack_target(item, &[], None);
    }
    let dependencies = gather_stack_dependencies(store, workspace, item, signal).await?;
    resolve_stack_target_with_answer(
        store,
        item,
        &dependencies,
        &config_text(workspace, "repoPath"),
    )
    .await
}

/// `gatherStackDependencies(db, workspace, item, run, options)`: the in-scope direct dependencies,
/// each with its branch, merge state, closure and rule.
async fn gather_stack_dependencies(
    store: &Store,
    workspace: &Value,
    item: &Value,
    signal: Option<&AbortSignal>,
) -> Result<Vec<Value>, String> {
    let all: Vec<(String, String)> = edges(store, None)?
        .into_iter()
        .map(|(from, to, _)| (from, to))
        .collect();
    let item_id = item["id"].as_str().unwrap_or_default();
    let repo_path = config_text(workspace, "repoPath");
    let base_branch = config_text(workspace, "baseBranch");
    let remote = config_text(workspace, "forgeRemote");
    let forge_kind = workspace["config"]["forgeKind"].as_str();
    let mut dependencies = Vec::new();
    for (_, depends_on, wait) in edges(store, Some(item_id))? {
        let Some(dependency) = get_item(store, &depends_on).map_err(thrown)? else {
            continue;
        };
        if !stacks_on(item, &dependency, &wait)? || dependency["workspaceId"] != item["workspaceId"]
        {
            continue;
        }
        let branch = item_branch_name(store, &dependency).await.map_err(thrown)?;
        let merge_state = resolve_merge_state(&MergeStateInput {
            repo_path: &repo_path,
            branch: &branch,
            base_branch: &base_branch,
            remote: &remote,
            forge_kind,
            signal,
        })
        .await;
        let closure = dependency_closure(&all, dependency["id"].as_str().unwrap_or_default());
        dependencies.push(json!({
            "item": dependency,
            "branch": branch,
            "mergeState": merge_state.word(),
            "dependsOn": closure,
            "wait": wait,
        }));
    }
    Ok(dependencies)
}

/// `resolveStackTargetWithAnswer(db, item, dependencies, repoPath)`: the decision, with what a
/// person already said about it where it is the question EO asked.
pub async fn resolve_stack_target_with_answer(
    store: &Store,
    item: &Value,
    dependencies: &[Value],
    repo_path: &str,
) -> Result<Value, String> {
    let decision = resolve_stack_target(item, dependencies, None)?;
    let choices = decision["choices"].as_array().cloned().unwrap_or_default();
    if decision["kind"] != "escalate" || choices.is_empty() {
        return Ok(decision);
    }
    match recorded_stack_answer(store, item, &choices, repo_path).await? {
        Some(answer) => resolve_stack_target(item, dependencies, Some(&answer)),
        None => Ok(decision),
    }
}

/// `recordedStackAnswer({ db, item, choices, repoPath })`: the newest usable answer in the thread,
/// or the newest unusable one written since EO last asked, quoted back (invariant 8).
pub async fn recorded_stack_answer(
    store: &Store,
    item: &Value,
    choices: &[Value],
    repo_path: &str,
) -> Result<Option<Value>, String> {
    let item_id = item["id"].as_str().unwrap_or_default();
    let replies =
        eo_core::core::roles::answers::answers_in_thread(store, item_id).map_err(thrown)?;
    if replies.is_empty() {
        return Ok(None);
    }
    let mut rejected: Option<Value> = None;
    for reply in replies.iter().rev() {
        let answer = read_stack_answer(reply["body"].as_str().unwrap_or_default(), choices)?;
        if answer.is_null() {
            continue;
        }
        match answer["kind"].as_str() {
            Some("dependency") => {
                let key = answer["key"].as_str().unwrap_or_default();
                if choices.iter().any(|choice| names_item(key, choice)) {
                    return Ok(Some(answer));
                }
                rejected.get_or_insert(answer);
            }
            Some("branch") => {
                let branch = answer["branch"].as_str().unwrap_or_default().to_owned();
                if git::ref_exists(repo_path, &branch).await {
                    return Ok(Some(answer));
                }
                rejected.get_or_insert_with(|| {
                    json!({
                        "kind": "unusable",
                        "answer": branch,
                        "problem": format!("there is no branch or ref named \"{branch}\" in {}.", git::code_span(repo_path)),
                    })
                });
            }
            _ => {
                rejected.get_or_insert(answer);
            }
        }
    }
    let Some(rejected) = rejected else {
        return Ok(None);
    };
    let since =
        eo_core::core::roles::answers::answers_since_last_ask(store, item_id).map_err(thrown)?;
    Ok((!since.is_empty()).then_some(rejected))
}

/// `branchFor(decision, workspace)`.
pub fn branch_for(decision: &Value, workspace: &Value) -> String {
    if decision["kind"] == "base" {
        return config_text(workspace, "baseBranch");
    }
    decision["branch"].as_str().unwrap_or_default().to_owned()
}

/// `baseRefFor(decision, workspace, resolve, options)`: the ref a decision names, resolved on the
/// remote, or why it cannot be.
pub async fn base_ref_for(
    decision: &Value,
    workspace: &Value,
    signal: Option<&AbortSignal>,
) -> Result<String, String> {
    let branch = branch_for(decision, workspace);
    let repo_path = config_text(workspace, "repoPath");
    let remote = config_text(workspace, "forgeRemote");
    let named = decision["kind"] == "named-base";
    match resolve_remote_ref(&repo_path, &remote, &branch, signal).await {
        RemoteRefResolution::Remote {
            unconfirmed: Some(unconfirmed),
            ..
        } if named => Err(format!(
            "This ticket is set to branch from `{branch}`, and EO could not confirm it is still on `{remote}`: `git fetch {remote} {branch}` failed: {unconfirmed} No branch or worktree was created from the copy EO fetched earlier, since the branch may have been deleted upstream. Push `{branch}` to `{remote}` or check the remote is reachable, or change or clear the ticket's base branch, then reply to retry."
        )),
        RemoteRefResolution::Remote { reference, .. } => Ok(reference),
        RemoteRefResolution::NoRemote if named => Err(format!(
            "This ticket is set to branch from `{branch}` on `{remote}`, and this repository has no remote called `{remote}`. No branch or worktree was created — not even from a local `{branch}`, which EO cannot check against the remote. Add the remote, correct the repository's remote name in Settings, or clear the ticket's base branch, then reply to retry."
        )),
        RemoteRefResolution::NoRemote => Ok(branch),
        RemoteRefResolution::Unresolved(problem) if named => Err(format!(
            "This ticket is set to branch from `{branch}`, and EO could not resolve it on `{remote}`: {problem} No branch or worktree was created. Push `{branch}` to `{remote}`, or change or clear the ticket's base branch, then reply to retry."
        )),
        RemoteRefResolution::Unresolved(_) if decision["kind"] != "base" => Ok(branch),
        RemoteRefResolution::Unresolved(problem) => Err(format!(
            "EO works from the remote base branch, and could not resolve `{branch}` on `{remote}`: {problem} Nothing was cut from the local `{branch}`, since it may be behind — fix the remote or the configured base branch, then reply to retry."
        )),
    }
}

/// `resolveStartPoint(db, workspace, item, run, options, onStacked)`: where a new branch is cut
/// from, and where the cut was made when it stacks on a dependency (EO-780).
pub async fn resolve_start_point(
    store: &Store,
    workspace: &Value,
    item: &Value,
    signal: Option<&AbortSignal>,
    progress: Option<&dyn Fn(&str)>,
) -> Result<(String, Option<Value>), Refusal> {
    let say = |text: &str| {
        if let Some(progress) = progress {
            progress(text);
        }
    };
    let decision = resolve_item_stack_target(store, workspace, item, signal)
        .await
        .map_err(Refusal::new)?;
    let base = config_text(workspace, "baseBranch");
    match decision["kind"].as_str() {
        Some("escalate") => {
            let choices: Vec<String> = decision["choices"]
                .as_array()
                .map(|choices| {
                    choices
                        .iter()
                        .filter_map(|choice| choice["key"].as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            return Err(Refusal {
                reason: decision["reason"].as_str().unwrap_or_default().to_owned(),
                options: (!choices.is_empty()).then_some(choices),
            });
        }
        Some("named-base") => say(&format!(
            "Branching from {}, the base branch set on this ticket, rather than from {base}.",
            decision["branch"].as_str().unwrap_or_default()
        )),
        Some("stack") => say(&format!(
            "Stacking on {}, which is still open, rather than on {base}.",
            decision["dependency"]["key"].as_str().unwrap_or_default()
        )),
        Some("branch") => say(&format!(
            "Using \"{}\", which you named when EO asked what to stack this on.",
            decision["branch"].as_str().unwrap_or_default()
        )),
        _ => say(&format!("Nothing to stack on, so this comes off {base}.")),
    }
    let reference = base_ref_for(&decision, workspace, signal)
        .await
        .map_err(Refusal::new)?;
    if decision["kind"] != "stack" {
        return Ok((reference, None));
    }
    let dependency = &decision["dependency"];
    let dependency_key = dependency["key"].as_str().unwrap_or_default();
    let commit = git::run(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
        &config_text(workspace, "repoPath"),
    )
    .await;
    let commit = match commit {
        Ok(commit) if !commit.is_empty() => commit,
        other => {
            let why = match other {
                Ok(_) => "git printed nothing".to_owned(),
                Err(error) => error,
            };
            return Err(Refusal::new(format!(
                "Could not read which commit `{reference}` is on, to cut {}'s branch from {dependency_key}'s: {why}. Nothing was created; reply to retry.",
                item["key"].as_str().unwrap_or_default()
            )));
        }
    };
    say(&format!(
        "{dependency_key}'s branch is at {} ({reference}).",
        utf16_prefix(&commit, 12)
    ));
    let stacked_on = json!({ "itemId": dependency["id"], "commit": commit });
    Ok((commit, Some(stacked_on)))
}

/// `startPointFor(db, workspace, item, signal)`'s answer, as `kinds.startPoint` carried it.
pub async fn start_point_answer(
    store: &Store,
    workspace: &Value,
    item: &Value,
    signal: Option<&AbortSignal>,
) -> Value {
    match resolve_start_point(store, workspace, item, signal, None).await {
        Ok((value, stacked_on)) => json!({ "ok": true, "value": value, "stackedOn": stacked_on }),
        Err(refusal) => {
            let mut answer = json!({ "ok": false, "reason": refusal.reason });
            if let Some(options) = refusal.options {
                answer["options"] = json!(options);
            }
            answer
        }
    }
}

/// `text.slice(0, units)` in UTF-16 code units.
pub fn utf16_prefix(text: &str, units: usize) -> String {
    let kept: Vec<u16> = text.encode_utf16().take(units).collect();
    String::from_utf16_lossy(&kept)
}

/// The item's git workspace by the id a caller names, or the TypeScript's refusal.
pub fn workspace_named(store: &Store, workspace_id: &str) -> Result<Value, String> {
    super::state::get_git_workspace(store, workspace_id)
        .map_err(thrown)?
        .ok_or_else(|| format!("The repository this ticket was to work in ({workspace_id}) is not attached any more."))
}

/// The branch an item's git state records, where it has one.
pub fn recorded_branch(item: &Value) -> Option<String> {
    git_text(&git_state_of(item), "branch")
}
