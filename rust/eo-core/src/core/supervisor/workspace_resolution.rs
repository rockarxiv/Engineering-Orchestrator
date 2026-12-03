//! `supervisor/workspaceResolution.ts`: which workspace an item's next run happens on, and how it
//! is used (EO-296, EO-301, EO-364), asked by the supervisor, the git kind, the scheduler's
//! capacity key and the card's badge alike, so that they cannot disagree.
//!
//! The step the item is on gets the first word (its pick, if this item's project holds it), then
//! the item's own workspace, then the first its project spans; "no disk" is `none`, said out
//! loud. The workspace and step reads are asked through
//! [`Unported`](crate::core::unported::Unported) (`stepForItem`, `getWorkspace`,
//! `projectWorkspaceList`).

use serde_json::{Value, json};

use super::asked::{field, found, object, same};
use crate::core::memory::js::{get, items, text, thrown};
use crate::core::store::Outcome;
use crate::core::unported::Deps;

/// `NONE_KIND`.
pub const NONE_KIND: &str = "none";
/// `GIT_WORKTREE_KIND`.
pub const GIT_WORKTREE_KIND: &str = "git-worktree";
/// `DEFAULT_WORKSPACE_MODE`.
pub const DEFAULT_WORKSPACE_MODE: &str = "isolated";

/// `stepWorkspaceChoice(workspaceId)`: `inherit`, `none`, or `workspace` with its id.
fn choice(workspace_id: Value) -> Outcome<Value> {
    core_schemas_workspaces_rs::port::step_workspace_choice(workspace_id).map_err(thrown)
}

/// `step?.workspaceId ?? null`.
fn step_pick(step: Option<&Value>) -> Value {
    step.and_then(|step| get(step, "workspaceId"))
        .cloned()
        .unwrap_or(Value::Null)
}

fn step_for_item(deps: Deps<'_>, item: &Value) -> Outcome<Option<Value>> {
    Ok(found(deps.ask("stepForItem", vec![item.clone()])?))
}

fn get_workspace(deps: Deps<'_>, id: &Value) -> Outcome<Option<Value>> {
    Ok(found(deps.ask("getWorkspace", vec![id.clone()])?))
}

fn first_of_project(deps: Deps<'_>, project_id: &Value) -> Outcome<Option<Value>> {
    let listed = deps.ask("projectWorkspaceList", vec![project_id.clone()])?;
    Ok(items(Some(&listed)).first().cloned())
}

/// `projectAnsweringFor(db, item)`: the item's project, else its own workspace's.
fn project_answering_for(deps: Deps<'_>, item: &Value) -> Outcome<Value> {
    let project = field(item, "projectId");
    if !project.is_null() {
        return Ok(project);
    }
    let own = match field(item, "workspaceId") {
        Value::Null => None,
        id => get_workspace(deps, &id)?,
    };
    Ok(match own.as_ref().and_then(|own| get(own, "projectId")) {
        None | Some(Value::Null) => Value::Null,
        Some(project) => project.clone(),
    })
}

/// `pickedBy(db, item, step)`: the step's pick, where it names a row this item's project holds.
fn picked_by(deps: Deps<'_>, item: &Value, step: Option<&Value>) -> Outcome<Option<Value>> {
    let choice = choice(step_pick(step))?;
    if choice["pick"] == "workspace" {
        let picked = get_workspace(deps, &choice["workspaceId"])?;
        if let Some(picked) = picked
            && same(
                &field(&picked, "projectId"),
                &project_answering_for(deps, item)?,
            )
        {
            return Ok(Some(picked));
        }
    }
    Ok(None)
}

/// `workspaceForStep(db, item, step)`.
fn workspace_for_step(
    deps: Deps<'_>,
    item: &Value,
    step: Option<&Value>,
) -> Outcome<Option<Value>> {
    if choice(step_pick(step))?["pick"] == "none" {
        return Ok(None);
    }
    if let Some(picked) = picked_by(deps, item, step)? {
        return Ok(Some(picked));
    }
    let own = match field(item, "workspaceId") {
        Value::Null => None,
        id => get_workspace(deps, &id)?,
    };
    if own.is_some() {
        return Ok(own);
    }
    match field(item, "projectId") {
        Value::Null => Ok(None),
        project => first_of_project(deps, &project),
    }
}

/// `workspaceFor(db, item)`: the workspace a run on this item answers to, if any.
pub fn workspace_for(deps: Deps<'_>, item: &Value) -> Outcome<Option<Value>> {
    let step = step_for_item(deps, item)?;
    workspace_for_step(deps, item, step.as_ref())
}

/// `stepPickedWorkspace(db, item)`: the step's pick apart from the fallbacks.
pub fn step_picked_workspace(deps: Deps<'_>, item: &Value) -> Outcome<Option<Value>> {
    let step = step_for_item(deps, item)?;
    picked_by(deps, item, step.as_ref())
}

/// `skillRunScope(db, item)`: `{ projectId, workspaceId }` as a skill's scope reads a run (EO-470).
pub fn skill_run_scope(deps: Deps<'_>, item: &Value) -> Outcome<Value> {
    let project_id = project_answering_for(deps, item)?;
    let workspace = workspace_for(deps, item)?;
    Ok(json!({
        "projectId": project_id,
        "workspaceId": workspace.map_or(Value::Null, |workspace| field(&workspace, "id")),
    }))
}

/// `readsOnly(item, step)`: a container, or a conversation's off-board step.
fn reads_only(item: &Value, step: Option<&Value>) -> bool {
    let container = field(item, "container");
    if eo_js::Js::of(&container).truthy() {
        return true;
    }
    step.and_then(|step| get(step, "offBoard"))
        .is_some_and(|off| eo_js::Js::of(off).truthy())
}

/// `resolveItemWorkspace(db, item)`: `{ kind, mode, workspaceId, workspace }`, the workspace left
/// out where there is none.
pub fn resolve_item_workspace(deps: Deps<'_>, item: &Value) -> Outcome<Value> {
    let step = step_for_item(deps, item)?;
    let workspace = workspace_for_step(deps, item, step.as_ref())?;
    let mode = if reads_only(item, step.as_ref()) {
        json!("read")
    } else {
        match step.as_ref().and_then(|step| get(step, "workspaceMode")) {
            None | Some(Value::Null) => json!(DEFAULT_WORKSPACE_MODE),
            Some(mode) => mode.clone(),
        }
    };
    let kind = match workspace
        .as_ref()
        .and_then(|workspace| get(workspace, "kind"))
    {
        None | Some(Value::Null) => json!(NONE_KIND),
        Some(kind) => kind.clone(),
    };
    Ok(object([
        ("kind", kind),
        ("mode", mode),
        (
            "workspaceId",
            workspace
                .as_ref()
                .map_or(Value::Null, |workspace| field(workspace, "id")),
        ),
        (
            "workspace",
            workspace.unwrap_or_else(eo_js::undefined_value),
        ),
    ]))
}

/// `worksOnABranch(db, item)`: a git workspace in "Works on a branch" mode (EO-364).
pub fn works_on_a_branch(deps: Deps<'_>, item: &Value) -> Outcome<bool> {
    let resolved = resolve_item_workspace(deps, item)?;
    Ok(text(&resolved, "kind") == Some(GIT_WORKTREE_KIND)
        && text(&resolved, "mode") == Some("isolated"))
}

/// `projectWorkspaceKind(db, projectId)`: the kind of the project's first workspace.
pub fn project_workspace_kind(deps: Deps<'_>, project_id: &Value) -> Outcome<Value> {
    if project_id.is_null() {
        return Ok(json!(NONE_KIND));
    }
    let first = first_of_project(deps, project_id)?;
    Ok(match first.as_ref().and_then(|first| get(first, "kind")) {
        None | Some(Value::Null) => json!(NONE_KIND),
        Some(kind) => kind.clone(),
    })
}

/// `stepWorkspaceKind(db, step, inherited)`: the kind one step runs on (EO-312).
pub fn step_workspace_kind(deps: Deps<'_>, step: &Value, inherited: &Value) -> Outcome<Value> {
    let choice = choice(field(step, "workspaceId"))?;
    if choice["pick"] == "none" {
        return Ok(json!(NONE_KIND));
    }
    if choice["pick"] == "inherit" {
        return Ok(inherited.clone());
    }
    let picked = get_workspace(deps, &choice["workspaceId"])?;
    Ok(
        match picked.as_ref().and_then(|picked| get(picked, "kind")) {
            None | Some(Value::Null) => json!(NONE_KIND),
            Some(kind) => kind.clone(),
        },
    )
}
