//! `workspace/implementationVerifier.ts` (G-02, rust/W8.md P1b): the `implementation` check of the
//! git kind's `verify` (`createImplementationVerifier`), and the range it measures, which is what
//! the run's diff is taken over (`createVerifiedRange`, EO-298). What the agent said is not an
//! argument: the repository is checked, not the claim (invariant 5).

use eo_core::core::store::Store;
use serde_json::Value;

use super::dispatch_workspace::worktree_config_for;
use super::stack_target::{base_ref_for, resolve_item_stack_target, utf16_prefix};
use super::state::{config_text, get_git_workspace, get_item, git_state_of, git_text};
use super::verify::{
    CheckCommands, VerifyOptions, format_verification_comment, verify_implementation,
};
use super::work_name::item_branch_name;

fn thrown(thrown: eo_core::core::store::Thrown) -> String {
    thrown.0
}

/// `VerifyRunResult`.
#[derive(Debug, Clone, PartialEq)]
pub enum Verified {
    Passed(Option<Value>),
    Failed {
        reason: String,
        comment: Option<String>,
        verification: Option<Value>,
    },
}

fn refused(reason: String) -> Verified {
    Verified::Failed {
        comment: Some(reason.clone()),
        reason,
        verification: None,
    }
}

fn workspace_of(store: &Store, item: &Value) -> Result<Option<Value>, String> {
    match item["workspaceId"].as_str() {
        Some(id) => get_git_workspace(store, id).map_err(thrown),
        None => Ok(None),
    }
}

/// `createVerifiedRange(db, worktreeRoot)(item)`: the two ends of what the implementation check
/// measures, or none where there is no checkout.
pub async fn verified_range(
    store: &Store,
    worktree_root: Option<&str>,
    item: &Value,
) -> Result<Option<(String, String)>, String> {
    let workspace = workspace_of(store, item)?;
    let Some(workspace) = workspace else {
        return Ok(None);
    };
    if worktree_config_for(store, item["workspaceId"].as_str(), worktree_root)
        .map_err(thrown)?
        .is_none()
    {
        return Ok(None);
    }
    let stored_item = get_item(store, item["id"].as_str().unwrap_or_default())
        .map_err(thrown)?
        .unwrap_or_else(|| item.clone());
    let stored = git_state_of(&stored_item);
    let branch = item_branch_name(store, &stored_item)
        .await
        .map_err(thrown)?;
    if stored["namedBranch"] == true
        && let Some(attached_at) = git_text(&stored, "attachedAt")
    {
        return Ok(Some((attached_at, branch)));
    }
    let base_branch = config_text(&workspace, "baseBranch");
    let decision = resolve_item_stack_target(store, &workspace, item, None).await?;
    if decision["kind"] == "escalate" {
        return Ok(Some((base_branch, branch)));
    }
    let from = base_ref_for(&decision, &workspace, None)
        .await
        .unwrap_or(base_branch);
    Ok(Some((from, branch)))
}

/// `createImplementationVerifier(db, worktreeRoot, options)(item)`.
pub async fn verify_item_implementation(
    store: &Store,
    worktree_root: Option<&str>,
    options: &VerifyOptions,
    item: &Value,
) -> Result<Verified, String> {
    let Some(config) =
        worktree_config_for(store, item["workspaceId"].as_str(), worktree_root).map_err(thrown)?
    else {
        return Ok(Verified::Passed(None));
    };
    let workspace = workspace_of(store, item)?;
    let stored_item = get_item(store, item["id"].as_str().unwrap_or_default())
        .map_err(thrown)?
        .unwrap_or_else(|| item.clone());
    let stored = git_state_of(&stored_item);
    let branch = item_branch_name(store, &stored_item)
        .await
        .map_err(thrown)?;
    let key = item["key"].as_str().unwrap_or_default();
    let timeout_ms = options.timeout_ms.or_else(|| {
        workspace
            .as_ref()
            .and_then(|workspace| workspace["config"]["checkTimeoutMinutes"].as_f64())
            .map(|minutes| minutes * 60_000.0)
    });
    let mut resolved = VerifyOptions {
        branch: Some(branch.clone()),
        timeout_ms,
        ..options.clone()
    };

    if stored["namedBranch"] == true {
        let Some(attached_at) = git_text(&stored, "attachedAt") else {
            return Ok(refused(format!(
                "{key} works on \"{branch}\", a branch named on the ticket, and EO has no record of which commit it was on when it was checked out, so it cannot tell this run's commits from the ones already there. Run the ticket's Worktree step again, then retry."
            )));
        };
        resolved.base_label = Some(format!(
            "{}, where EO checked it out for {key}",
            utf16_prefix(&attached_at, 12)
        ));
        resolved.base_ref = Some(attached_at);
        resolved.no_rebase = Some(format!(
            "Not rebased: \"{branch}\" is a branch named on this ticket, and EO never rewrites it."
        ));
    } else if let Some(workspace) = &workspace {
        let decision = resolve_item_stack_target(store, workspace, item, None).await?;
        if decision["kind"] == "escalate" {
            return Ok(refused(
                decision["reason"].as_str().unwrap_or_default().to_owned(),
            ));
        }
        let target = match base_ref_for(&decision, workspace, None).await {
            Ok(target) => target,
            Err(reason) => return Ok(refused(reason)),
        };
        let base = if decision["kind"] == "base" || decision["kind"] == "named-base" {
            target.clone()
        } else {
            match base_ref_for(&serde_json::json!({ "kind": "base" }), workspace, None).await {
                Ok(base) => base,
                Err(reason) => return Ok(refused(reason)),
            }
        };
        resolved.rebase_target = Some(target);
        resolved.base_ref = Some(base);
    }

    let config_field = |name: &str| {
        workspace
            .as_ref()
            .and_then(|workspace| workspace["config"][name].as_str())
            .map(str::to_owned)
    };
    let commands = CheckCommands {
        test: config_field("testCommand"),
        lint: config_field("lintCommand"),
        build: config_field("buildCommand"),
    };
    let result = verify_implementation(&config, key, &commands, &resolved).await;
    if result["ok"] == true {
        return Ok(Verified::Passed(Some(result)));
    }
    let failed = result["steps"]
        .as_array()
        .and_then(|steps| steps.iter().find(|step| step["ok"] != true));
    let reason = format!(
        "Verification failed at \"{}\": {}",
        result["failedStep"].as_str().unwrap_or("undefined"),
        failed
            .and_then(|step| step["detail"].as_str())
            .unwrap_or_default()
    );
    Ok(Verified::Failed {
        reason: eo_core::ported::js_trim(&reason).to_owned(),
        comment: Some(format_verification_comment(key, &result)),
        verification: Some(result),
    })
}
