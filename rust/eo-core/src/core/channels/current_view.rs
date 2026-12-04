//! `view:current` where no backend is spawned (rust/W8.md C8a; `ipc/currentView.ts`'s
//! `readCurrentView`): what the window published, held by the core's view (`core.view.published`),
//! resolved against the database.
//!
//! Ported: every answer that says there is no view (no window, nothing published, a route EO does
//! not describe, a route missing the parameter that names its row, a row gone since), an item's
//! page, and a screen about no single row with no filter set. Not yet: a pipeline's board and its
//! Changes view, a proposed item, and the rows a filtered list is showing (`resolveMatching`),
//! which throw here naming what is missing rather than answer differently.

use std::rc::Rc;

use serde_json::{Value, json};

use super::assist_view::AssistView;
use super::commands::{field, text};
use super::comments::with_deps;
use crate::core::store::sql::{all, bound, json_column};
use crate::core::store::{Outcome, Thrown, items};

/// `SCREENS`: a screen about no single row, by its route's key: its name and what it is for.
fn screen(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "items" => (
            "Tickets",
            "the flat list of this project's live tickets, whatever pipeline and step each is on.",
        ),
        "inbox" => (
            "Inbox",
            "everything waiting on a person — open mentions, questions an agent asked, and runs that escalated.",
        ),
        "jobs" => (
            "Jobs",
            "what this project files on its own: each job is a trigger, a pipeline and a template for the item it stamps out, with a history of every occurrence including the ones that were skipped.",
        ),
        "archive" => (
            "Archive",
            "the work this project has put away. An archived ticket keeps its comments and runs and can be restored.",
        ),
        "agents" => (
            "Agents",
            "the agents this installation has — their roles, providers, models and instructions — and the runtimes they run on.",
        ),
        "agent-tools" => (
            "Agent tools",
            "the MCP servers, skills and command-line tools agents are given. Not Settings → MCP server, which points the other way and lets another program drive EO.",
        ),
        "gallery" => (
            "Templates",
            "the gallery a project can be started from: each card is a template — a pipeline with its kinds of work, its roles and what it needs set up — with a Preview that runs on the fake backend and costs nothing.",
        ),
        "settings" => (
            "Settings",
            "how EO itself is configured: guardrails, projects and repositories, modules, Jira, and the archive sweep.",
        ),
        _ => return None,
    })
}

/// `nothing(absence)`.
fn nothing(absence: String) -> Value {
    json!({ "view": null, "absence": absence })
}

fn not_ported(what: &str) -> Thrown {
    Thrown(format!(
        "view:current cannot resolve {what} in the core yet (rust/W8.md C8a)"
    ))
}

/// `readCurrentViewNow(db, deps)`: the window asked of the view the core holds.
pub async fn read(view: &Rc<AssistView>) -> Outcome<Value> {
    let core = view
        .core()
        .ok_or_else(|| Thrown("the core has stopped".into()))?;
    if !view.has_window() {
        return Ok(nothing(
            "EO has no window open, so nobody is looking at a screen.".into(),
        ));
    }
    let snapshot = core
        .call("core.view.published", json!({}))
        .await
        .map_err(Thrown)?;
    resolve(view, &snapshot)
}

/// `readCurrentView(db, deps, held)` once the window is known to be open.
fn resolve(view: &AssistView, snapshot: &Value) -> Outcome<Value> {
    if snapshot.is_null() {
        return Ok(nothing(
            "The window has not said what it is showing yet.".into(),
        ));
    }
    let page = field(snapshot, "page");
    let shown_route = text(field(page, "route"));
    let route =
        core_schemas_pagedescriptor_rs::port::assist_page_route_of(page.clone()).map_err(Thrown)?;
    let Some(route) = route else {
        return Ok(nothing(format!(
            "EO does not describe `{shown_route}`. There is a window open, but this is not a screen it can resolve."
        )));
    };
    let key = text(field(&route, "key"));
    let implied = if field(&route, "implied") == &Value::Bool(true) {
        return Err(not_ported("the project's own board"));
    } else {
        None
    };
    let id = core_schemas_pagedescriptor_rs::port::assist_page_subject_of(page.clone(), implied)
        .map_err(Thrown)?;
    if !field(&route, "param").is_null() && id.is_null() {
        return Ok(nothing(format!(
            "`{shown_route}` names no {}, so there is nothing to look up.",
            text(field(&route, "param"))
        )));
    }
    let showing = match key.as_str() {
        "item" => match resolve_item(view, &text(&id))? {
            Some(item) => item,
            None => {
                return Ok(nothing(format!(
                    "The item `{}` is not there any more. It has been deleted or archived since that screen was drawn.",
                    text(&id)
                )));
            }
        },
        "pipeline" | "pipelineChanges" => return Err(not_ported("a pipeline's screens")),
        "proposal" => return Err(not_ported("a proposed item")),
        other => match screen(other) {
            Some((name, describes)) => {
                json!({ "kind": "screen", "screen": { "name": name, "describes": describes } })
            }
            None => {
                return Ok(nothing(format!(
                    "EO has nothing written down about `{shown_route}`."
                )));
            }
        },
    };
    // `resolveMatching`: the rows a filtered list is showing.
    let filter = field(snapshot, "filter");
    if !filter.is_null() && matches!(key.as_str(), "items" | "agents" | "inbox" | "archive") {
        return Err(not_ported("the rows a filtered list is showing"));
    }
    Ok(json!({
        "view": {
            "route": field(page, "route"),
            "showing": showing,
            "matching": null,
            "parameters": {
                "filter": filter,
                "selection": field(snapshot, "selection"),
                "sort": field(snapshot, "sort"),
            },
            "unsavedEdits": field(snapshot, "unsavedEdits"),
        },
        "absence": null,
    }))
}

/// `resolveItem(db, itemId)`.
fn resolve_item(view: &AssistView, item_id: &str) -> Outcome<Option<Value>> {
    let store = view.store();
    let Some(item) = store.read(|connection| items::get_item(connection, item_id))? else {
        return Ok(None);
    };
    let step = resolve_item_step(view, &item)?;
    let mut dependencies = Vec::new();
    let edges = with_deps(store, view.supervisor(), |deps| {
        deps.ask("listDependencies", vec![field(&item, "id").clone()])
    })?;
    for edge in edges.as_array().map_or(&[][..], Vec::as_slice) {
        let depends_on = text(field(edge, "dependsOnId"));
        if let Some(dependency) =
            store.read(|connection| items::get_item(connection, &depends_on))?
        {
            dependencies.push(json!({
                "key": field(&dependency, "key"),
                "title": field(&dependency, "title"),
            }));
        }
    }
    let git_of =
        |item: &Value| crate::ported::items::git_state(field(item, "extensions").get("git"));
    let git = git_of(&item);
    let parent = match field(&item, "parentId") {
        Value::String(parent) => store.read(|connection| items::get_item(connection, parent))?,
        _ => None,
    };
    let parent_git = parent.as_ref().map(git_of);
    // `effectiveReference`: its own, else its feature's.
    let reference = match (&git["reference"], &parent, &parent_git) {
        (Value::String(reference), _, _) => json!({ "value": reference, "inheritedFrom": null }),
        (_, Some(parent), Some(parent_git)) if parent_git["reference"].is_string() => {
            json!({ "value": parent_git["reference"], "inheritedFrom": field(parent, "key") })
        }
        _ => Value::Null,
    };
    // `itemReviewers`: its own, else its feature's, else its repository's.
    let reviewers = match (&git["reviewers"], &parent, &parent_git) {
        (Value::Array(own), _, _) => json!({ "value": own, "inheritedFrom": null }),
        (_, Some(parent), Some(parent_git)) if parent_git["reviewers"].is_array() => {
            json!({ "value": parent_git["reviewers"], "inheritedFrom": field(parent, "key") })
        }
        _ => json!({
            "value": repository_reviewers(view, field(&item, "workspaceId"))?,
            "inheritedFrom": "repository",
        }),
    };
    Ok(Some(json!({
        "kind": "item",
        "item": {
            "id": field(&item, "id"),
            "key": field(&item, "key"),
            "title": field(&item, "title"),
            "type": field(&item, "type"),
            "step": step,
            "dependencies": dependencies,
            "git": git,
            "reference": reference,
            "reviewers": reviewers,
        },
    })))
}

/// A git repository's `forgeReviewers`, none for any other workspace or none at all.
fn repository_reviewers(view: &AssistView, workspace_id: &Value) -> Outcome<Value> {
    let Value::String(workspace_id) = workspace_id else {
        return Ok(json!([]));
    };
    let rows = view.store().read(|connection| {
        all(
            connection,
            "SELECT kind, config FROM workspaces WHERE id = ?1",
            &[bound(workspace_id)],
        )
    })?;
    let Some(row) = rows.first() else {
        return Ok(json!([]));
    };
    if row[0] != rusqlite::types::Value::Text("git-worktree".into()) {
        return Ok(json!([]));
    }
    let config = view
        .store()
        .read(|_| json_column(&row[1], "workspaces.config"))?;
    Ok(match config.get("forgeReviewers") {
        Some(Value::Array(reviewers)) => Value::Array(reviewers.clone()),
        _ => json!([]),
    })
}

/// `resolveItemStep(db, item)`: the step as the item's version defines it, and everywhere a
/// result can send it.
fn resolve_item_step(view: &AssistView, item: &Value) -> Outcome<Value> {
    if field(item, "stepId").is_null() || field(item, "pipelineId").is_null() {
        return Ok(Value::Null);
    }
    with_deps(view.store(), view.supervisor(), |deps| {
        let Some(step) = deps.find("stepForItem", vec![item.clone()])? else {
            return Ok(Value::Null);
        };
        let agents = Value::Array(crate::core::roles::reads::list_agents(deps.store)?);
        let owner_role =
            core_domain_rs::port::step_agent_kind(agents, step.clone()).map_err(Thrown)?;
        let graph = deps.ask("graphForItem", vec![item.clone()])?;
        let step_id = field(&step, "id");
        let mut routes: Vec<&Value> = field(&graph, "routes")
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter(|route| field(route, "fromStepId") == step_id)
            .collect();
        routes.sort_by(|a, b| {
            let at = |route: &Value| field(route, "position").as_f64().unwrap_or(0.0);
            at(a).total_cmp(&at(b))
        });
        let mut results = Vec::new();
        for route in routes {
            let label = match field(route, "label") {
                Value::String(label) if label.is_empty() => Value::Null,
                label => label.clone(),
            };
            let target = field(route, "target").clone();
            let target_name = deps
                .find("getStep", vec![target.clone()])?
                .map_or(Value::Null, |step| field(&step, "name").clone());
            results.push(json!({
                "resultKey": field(route, "resultKey"),
                "label": label,
                "target": target,
                "targetName": target_name,
            }));
        }
        let agent_id = if field(&step, "type") == "agent" {
            field(&step, "agentId").clone()
        } else {
            Value::Null
        };
        Ok(json!({
            "id": step_id,
            "name": field(&step, "name"),
            "type": field(&step, "type"),
            "agentId": agent_id,
            "ownerRole": owner_role,
            "entryAction": field(&step, "entryAction"),
            "isTerminal": field(&step, "isTerminal"),
            "results": results,
        }))
    })
}
