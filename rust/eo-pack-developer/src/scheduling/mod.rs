//! The developer pack's scheduling hooks (rust/W8.md P5): `scheduling.ts`' dispatch gate
//! (`createDispatchGate`, EO-213 and EO-781) and the answers the core asks for every tick
//! (`scheduling.answers`): the git kind's `capacityKeyOf` for each item on it, and the gate for
//! each item on a step.
//!
//! Both are the database's alone, so both are answered here whole. `capacityKeyOf` is the git
//! kind's (`workspace/gitKind.ts`) and is one line, `workspaceFor(db, item)?.id ?? null`, which the
//! core ports; it is answered here rather than through the kind's port (P1a) because this is the
//! one place it is asked.

use eo_core::core::repo::items::items_where;
use eo_core::core::repo::versions::{finished_item_ids, step_for_item};
use eo_core::core::supervisor::workspace_resolution::{resolve_item_workspace, workspace_for};
use eo_core::core::unported::Deps;
use eo_core::ported::registry::{
    GateDependency, GateRefusal, Subject, SubjectStep, acceptance_criteria, git_extension,
    has_pull_request, read_git_state, stored_shape,
};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::answering::{read, set, text, thrown};

/// The builtin that opens an item's pull request; the action the second rule is keyed on.
const OPEN_PULL_REQUEST_ACTION: &str = "open_pull_request";

/// `REVIEW_ACTION`: the action the first rule is keyed on.
const REVIEW_ACTION: &str = "review";

/// The git kind's slug (`GIT_WORKTREE_KIND`): the one kind the pack contributes.
pub const GIT_WORKTREE_KIND: &str = "git-worktree";

/// `createDispatchGate(db)(item, step)`: why `step` may not run on `item` yet, or none.
/// `dependency` reads the item `item`'s branch is stacked on, as the caller reads its rows.
pub fn refusal(
    connection: &Connection,
    item: &Subject<'_>,
    step: &SubjectStep<'_>,
    dependency: &mut dyn FnMut(&str) -> Result<Option<GateDependency>, String>,
) -> Result<Option<GateRefusal>, String> {
    if step.entry_action == Some(OPEN_PULL_REQUEST_ACTION) {
        return pull_request_hold(connection, item.id, dependency);
    }
    if step.entry_action != Some(REVIEW_ACTION) {
        return Ok(None);
    }
    let shape = stored_shape(connection, item.type_id)?;
    Ok(acceptance_criteria(item.spec, shape.as_ref())
        .is_empty()
        .then_some(GateRefusal::NoAcceptanceCriteria))
}

/// `pullRequestHold`: the dependency this item's branch is stacked on, while it is not finished
/// and has no pull request recorded; none otherwise, a deleted dependency included.
fn pull_request_hold(
    connection: &Connection,
    item_id: &str,
    dependency: &mut dyn FnMut(&str) -> Result<Option<GateDependency>, String>,
) -> Result<Option<GateRefusal>, String> {
    let git = read_git_state(git_extension(connection, item_id)?.as_ref());
    let Some(stacked_on) = git.stacked_on else {
        return Ok(None);
    };
    let Some(found) = dependency(&stacked_on)? else {
        return Ok(None);
    };
    if found.pull_request || found.finished {
        return Ok(None);
    }
    Ok(Some(GateRefusal::DependencyPullRequestPending {
        dependency_key: found.key,
    }))
}

/// What the gate asks of a dependency, read as `scheduling.ts` reads it: `getItem`, archived
/// included, its git extension and `finishedItemIds`.
pub fn dependency_of(connection: &Connection, id: &str) -> Result<Option<GateDependency>, String> {
    let sql = |error: rusqlite::Error| error.to_string();
    let Some(dependency) = eo_core::core::store::items::get_item(connection, id).map_err(sql)?
    else {
        return Ok(None);
    };
    let finished = finished_item_ids(connection, std::slice::from_ref(&dependency))
        .map_err(sql)?
        .contains(&json!(id));
    Ok(Some(GateDependency {
        key: text(&dependency, "key").unwrap_or_default().to_owned(),
        pull_request: has_pull_request(connection, id)?,
        finished,
    }))
}

/// A refusal as it crosses the link (`GateRefusal`'s TypeScript shape).
pub fn refusal_json(refusal: Option<GateRefusal>) -> Value {
    match refusal {
        None => Value::Null,
        Some(GateRefusal::NoAcceptanceCriteria) => json!({ "kind": "no_acceptance_criteria" }),
        Some(GateRefusal::DependencyPullRequestPending { dependency_key }) => {
            json!({ "kind": "dependency_pull_request_pending", "dependencyKey": dependency_key })
        }
    }
}

/// `scheduling.answers`: for every live item, the git kind's capacity key where the item resolves
/// to it (and is no preview), and the gate's answer where it stands on a step.
pub fn answers(deps: Deps<'_>) -> Result<Value, String> {
    let store = deps.store;
    let items = read(store, |connection| {
        items_where(connection, "items.archived_at IS NULL", &[]).map_err(|error| error.to_string())
    })?;
    let mut capacity_keys = Vec::new();
    let mut gates = Vec::new();
    for item in &items {
        let id = text(item, "id").unwrap_or_default();
        let step_id = item.get("stepId").cloned().unwrap_or(Value::Null);
        if !set(item, "previewAt") {
            let resolved = resolve_item_workspace(deps, item).map_err(thrown)?;
            if text(&resolved, "kind") == Some(GIT_WORKTREE_KIND) {
                let workspace = workspace_for(deps, item).map_err(thrown)?;
                let key = workspace
                    .and_then(|workspace| workspace.get("id").cloned())
                    .unwrap_or(Value::Null);
                capacity_keys.push(json!({ "itemId": id, "stepId": step_id, "answer": key }));
            }
        }
        let answer = read(store, |connection| {
            let Some(step) = step_for_item(connection, item).map_err(|error| error.to_string())?
            else {
                return Ok(None);
            };
            let subject = Subject {
                id,
                type_id: text(item, "typeId").unwrap_or_default(),
                spec: item.get("spec").filter(|spec| !spec.is_null()),
                container: false,
                preview: set(item, "previewAt"),
                workspace_id: text(item, "workspaceId"),
                project_id: text(item, "projectId"),
            };
            let subject_step = SubjectStep {
                entry_action: text(&step, "entryAction"),
                workspace_id: text(&step, "workspaceId"),
                off_board: step.get("offBoard") == Some(&Value::Bool(true)),
            };
            let mut dependency = |id: &str| dependency_of(connection, id);
            refusal(connection, &subject, &subject_step, &mut dependency).map(Some)
        })?;
        if let Some(refusal) = answer {
            gates.push(json!({ "itemId": id, "stepId": step_id, "answer": refusal_json(refusal) }));
        }
    }
    Ok(json!({ "capacityKeys": capacity_keys, "gates": gates, "gated": true }))
}
