//! The needs check's lines for a project that exists (`projectNeeds`, `gallery/commands.ts`):
//! the pack's own lines (`galleryNeeds`), somewhere to work, the forge CLI under each repository
//! (the pack's `forge.needs`), something to work with, each module its steps run, and the
//! assistant on a project with no job.

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use super::preflight::document_steps;
use crate::core::repo::agents::list_agents;
use crate::core::repo::pipelines::{list_pipelines, list_steps_for_pipeline};
use crate::core::repo::projects::project_workspace_list;
use crate::core::store::{Outcome, Thrown};

/// `GIT_WORKTREE_KIND`.
pub const GIT_WORKTREE_KIND: &str = "git-worktree";
/// `SYSTEM_ROLE`.
const SYSTEM_ROLE: &str = "system";

fn thrown(error: impl std::fmt::Display) -> Thrown {
    Thrown(error.to_string())
}

/// `isDispatchable(agent)`, as a condition.
pub fn dispatchable(agent: &Value) -> Outcome<bool> {
    Ok(core_domain_rs::port::is_dispatchable(agent.clone()).map_err(thrown)? == Value::Bool(true))
}

/// `isBoundAgent(agent)`.
pub fn bound(agent: &Value) -> Outcome<bool> {
    core_domain_rs::port::is_bound_agent(agent.clone()).map_err(thrown)
}

/// `runtimeName(id)`.
fn runtime_name(id: &str) -> Outcome<String> {
    Ok(desktop_gallery_rs::port::runtime_name(id.to_owned())
        .map_err(thrown)?
        .as_str()
        .unwrap_or(id)
        .to_owned())
}

/// `GalleryNeedSchema`'s reading of a line: its keys in the schema's order, `why` and `fix`
/// defaulted to null, a fix's `target` likewise, and anything else dropped.
pub fn held(need: &Value) -> Value {
    let mut line = Map::new();
    line.insert("key".into(), need["key"].clone());
    line.insert("line".into(), need["line"].clone());
    line.insert("met".into(), need["met"].clone());
    line.insert(
        "why".into(),
        need.get("why").cloned().unwrap_or(Value::Null),
    );
    let fix = match need.get("fix") {
        Some(Value::Object(fix)) => {
            let mut held = Map::new();
            held.insert("kind".into(), fix["kind"].clone());
            held.insert("label".into(), fix["label"].clone());
            held.insert(
                "target".into(),
                fix.get("target").cloned().unwrap_or(Value::Null),
            );
            if let Some(Value::Object(link)) = fix.get("link") {
                held.insert(
                    "link".into(),
                    json!({ "label": link["label"], "url": link["url"] }),
                );
            }
            Value::Object(held)
        }
        _ => Value::Null,
    };
    line.insert("fix".into(), fix);
    if let Some(Value::Array(parts)) = need.get("parts") {
        line.insert(
            "parts".into(),
            Value::Array(
                parts
                    .iter()
                    .map(|part| {
                        json!({
                            "key": part["key"],
                            "line": part["line"],
                            "met": part["met"],
                            "why": part.get("why").cloned().unwrap_or(Value::Null),
                        })
                    })
                    .collect(),
            ),
        );
    }
    Value::Object(line)
}

/// `galleryNeeds(preflight, extra, signedIn)`.
pub fn gallery_needs(
    preflight: &Value,
    extra: Vec<Value>,
    signed_in: &[String],
) -> Outcome<Vec<Value>> {
    desktop_gallery_rs::port::gallery_needs(
        preflight.clone(),
        Value::Array(extra),
        json!(signed_in),
    )
    .map_err(thrown)
}

/// `wantsRepository(document)`.
pub fn wants_repository(document: &Value) -> Outcome<bool> {
    desktop_gallery_rs::port::wants_repository(document.clone()).map_err(thrown)
}

/// `opensPullRequests(document)`: a builtin step, on any board, whose function opens one.
pub fn opens_pull_requests(document: &Value) -> Outcome<bool> {
    Ok(document_steps(document)?.iter().any(|step| {
        step["type"] == "builtin"
            && step["entryAction"].as_str().is_some_and(|action| {
                crate::ported::registry::builtin(action)
                    .is_some_and(|builtin| builtin.opens_pull_request)
            })
    }))
}

/// `forgeCardNeed(document)`.
pub fn forge_card_need(document: &Value) -> Outcome<Vec<Value>> {
    if !opens_pull_requests(document)? {
        return Ok(Vec::new());
    }
    Ok(vec![json!({
        "key": "forge",
        "line": "GitHub or GitLab CLI",
        "met": false,
        "why": "This pipeline opens pull requests through the GitHub CLI (gh) or the GitLab CLI (glab), whichever the repository's remote is on. EO checks which once a repository is attached.",
        "fix": null,
    })])
}

/// `workspaceProblem(workspace)`: the git kind's checkout and the folder kind's path.
pub fn workspace_problem(workspace: &Value) -> Option<String> {
    let text = |key: &str| {
        workspace["config"][key]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    match workspace["kind"].as_str() {
        Some(GIT_WORKTREE_KIND) => {
            crate::ported::workspaces::repository_read_problem(&text("repoPath"))
        }
        Some(super::using::FOLDER_KIND) => {
            crate::ported::workspaces::folder_path_problem(&text("path"))
        }
        _ => None,
    }
}

/// `workspacePath(workspace)`.
fn workspace_path(workspace: &Value) -> String {
    let key = match workspace["kind"].as_str() {
        Some(GIT_WORKTREE_KIND) => "repoPath",
        Some(super::using::FOLDER_KIND) => "path",
        _ => return String::new(),
    };
    workspace["config"][key]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// `repositoryPart(workspace)`.
fn repository_part(workspace: &Value) -> Value {
    let why = workspace_problem(workspace);
    let line = if workspace["kind"] == GIT_WORKTREE_KIND {
        workspace["config"]["name"].clone()
    } else {
        json!(workspace_path(workspace))
    };
    json!({ "key": workspace["id"], "line": line, "met": why.is_none(), "why": why })
}

/// `workspaceNeed(db, projectId, document)`.
fn workspace_need(connection: &Connection, project_id: &str, document: &Value) -> Outcome<Value> {
    let repository = wants_repository(document)?;
    let attached: Vec<Value> = project_workspace_list(connection, project_id)
        .map_err(thrown)?
        .into_iter()
        .filter(|workspace| !repository || workspace["kind"] == GIT_WORKTREE_KIND)
        .collect();
    let line = if repository {
        "A repository — the checkout its work happens in"
    } else {
        "A folder — somewhere its work happens"
    };
    let (fix_kind, fix_label) = if repository {
        ("repository", "Choose a repository")
    } else {
        ("folder", "Choose folder")
    };
    let parts = (repository && !attached.is_empty())
        .then(|| Value::Array(attached.iter().map(repository_part).collect()));
    let with_parts = |mut need: Value| {
        if let Some(parts) = &parts {
            need["parts"] = parts.clone();
        }
        need
    };
    if attached
        .iter()
        .any(|workspace| workspace_problem(workspace).is_none())
    {
        return Ok(with_parts(json!({
            "key": "workspace",
            "line": line,
            "met": true,
            "why": null,
            "fix": if repository {
                json!({ "kind": "addRepository", "label": "Add another repository", "target": null })
            } else {
                Value::Null
            },
        })));
    }
    let Some(broken) = attached.first() else {
        return Ok(json!({
            "key": "workspace",
            "line": line,
            "met": false,
            "why": if repository {
                "This project has no repository yet, so nothing can be branched, reviewed or opened as a pull request."
            } else {
                "This project has nowhere to work yet, so nothing it files has anywhere to be written."
            },
            "fix": { "kind": fix_kind, "label": fix_label, "target": "" },
        }));
    };
    let why = if repository && attached.len() > 1 {
        Some(
            "None of this project's repositories can be used yet. Each one below says why."
                .to_owned(),
        )
    } else {
        workspace_problem(broken)
    };
    Ok(with_parts(json!({
        "key": "workspace",
        "line": line,
        "met": false,
        "why": why,
        "fix": { "kind": fix_kind, "label": fix_label, "target": workspace_path(broken) },
    })))
}

/// `backendNeed(preflight, signedInBackends)`.
fn backend_need(preflight: &Value, signed_in: &[String]) -> Value {
    let recommended = preflight["roleSlots"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|slot| slot["recommendedBackend"].as_str().map(str::to_owned));
    let met = !signed_in.is_empty();
    json!({
        "key": "backend",
        "line": "A coding agent signed in",
        "met": met,
        "why": if met {
            Value::Null
        } else {
            match &recommended {
                None => json!("Nothing on this machine is signed in, so no step would dispatch."),
                Some(backend) => json!(format!("Nothing on this machine is signed in, and this pack was built on {backend}.")),
            }
        },
        "fix": if met {
            Value::Null
        } else {
            json!({ "kind": "backend", "label": "Sign in", "target": recommended })
        },
    })
}

/// `assistantRow(db)`: the dispatchable system agent, else the first one somebody switched off;
/// never an archived or a preview's own.
pub fn assistant_row(connection: &Connection) -> Outcome<Option<Value>> {
    let mut rows = Vec::new();
    for agent in list_agents(connection).map_err(thrown)? {
        if agent["role"] == SYSTEM_ROLE
            && agent["archivedAt"].is_null()
            && !core_domain_rs::port::is_preview_agent(agent.clone()).map_err(thrown)?
        {
            rows.push(agent);
        }
    }
    for row in &rows {
        if dispatchable(row)? {
            return Ok(Some(row.clone()));
        }
    }
    Ok(rows.into_iter().next())
}

/// `listJobs(db, projectId).length > 0`.
pub fn first_job(connection: &Connection, project_id: &str) -> Outcome<Option<String>> {
    let mut statement = connection
        .prepare(
            "SELECT id FROM jobs WHERE project_id = ?1 AND deleted_at IS NULL \
             ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .map_err(thrown)?;
    let mut rows = statement
        .query_map([project_id], |row| row.get::<_, String>(0))
        .map_err(thrown)?;
    rows.next().transpose().map_err(thrown)
}

/// `assistantNeed(db, projectId, signedIn)`.
fn assistant_need(
    connection: &Connection,
    project_id: &str,
    signed_in: &[String],
) -> Outcome<Vec<Value>> {
    if first_job(connection, project_id)?.is_some() {
        return Ok(Vec::new());
    }
    let line = "The assistant, which plans the first piece of work with you";
    let Some(agent) = assistant_row(connection)? else {
        return Ok(vec![json!({
            "key": "assistant",
            "line": line,
            "met": false,
            "why": "This installation has no assistant, so nothing would answer when first run asks for the first piece of work.",
            "fix": null,
        })]);
    };
    let provider = agent["provider"].as_str().unwrap_or_default();
    let on_signed_in = signed_in.iter().any(|held| held == provider);
    if on_signed_in && dispatchable(&agent)? {
        return Ok(vec![
            json!({ "key": "assistant", "line": line, "met": true, "why": null, "fix": null }),
        ]);
    }
    let usable = if on_signed_in {
        Some(provider.to_owned())
    } else {
        signed_in.first().cloned()
    };
    let Some(usable) = usable else {
        return Ok(vec![json!({
            "key": "assistant",
            "line": line,
            "met": false,
            "why": "Nothing on this machine is signed in, so the assistant has nothing to run on yet.",
            "fix": { "kind": "backend", "label": "Sign in", "target": null },
        })]);
    };
    Ok(vec![json!({
        "key": "assistant",
        "line": line,
        "met": false,
        "why": if on_signed_in {
            "The assistant is switched off, so nothing would answer."
        } else {
            "The assistant does not run on a coding agent signed in on this machine yet, so nothing would answer."
        },
        "fix": {
            "kind": "assistant",
            "label": if on_signed_in {
                "Turn the assistant on".to_owned()
            } else {
                format!("Use {} for the assistant", runtime_name(&usable)?)
            },
            "target": usable,
        },
    })])
}

/// `moduleNeeds(db, projectId)`: one line per module the project's steps run.
fn module_needs(connection: &Connection, project_id: &str) -> Outcome<Vec<Value>> {
    let mut ids: Vec<String> = Vec::new();
    for pipeline in list_pipelines(connection, Some(&json!(project_id)), false).map_err(thrown)? {
        let id = pipeline["id"].as_str().unwrap_or_default();
        for step in list_steps_for_pipeline(connection, id).map_err(thrown)? {
            if step["type"] == "module"
                && let Some(action) = step["entryAction"].as_str()
                && !ids.iter().any(|held| held == action)
            {
                ids.push(action.to_owned());
            }
        }
    }
    let mut needs = Vec::new();
    for id in ids {
        let found = connection.query_row(
            "SELECT id, name, approved_at FROM modules WHERE id = ?1",
            [&id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            },
        );
        let (id, name, approved) = match found {
            Ok(found) => found,
            Err(rusqlite::Error::QueryReturnedNoRows) => continue,
            Err(error) => return Err(thrown(error)),
        };
        let met = approved.is_some();
        needs.push(json!({
            "key": format!("module:{id}"),
            "line": format!("{name} — a module, read and approved"),
            "met": met,
            "why": if met { Value::Null } else { json!("A module is code from somebody else's machine. EO runs none of it until you have read it and approved it.") },
            "fix": if met { Value::Null } else { json!({ "kind": "module", "label": "Read and approve", "target": id }) },
        }));
    }
    Ok(needs)
}

/// `installedStepsOfKind(db, document, projectId, kind)`: the template's steps of the kind on
/// the project, on every board, as they are here.
pub fn installed_steps_of_kind(
    connection: &Connection,
    document: &Value,
    project_id: &str,
    kind: &str,
) -> Outcome<Vec<Value>> {
    let Some(slug) = document["template"]["slug"].as_str() else {
        return Ok(Vec::new());
    };
    let needing: Vec<Value> = document_steps(document)?
        .into_iter()
        .filter(|step| step["type"] == "agent" && step["ownerRole"] == kind)
        .collect();
    let holders = crate::core::boot::templates::origins::template_board_holders(
        connection,
        slug,
        &json!(project_id),
    )
    .map_err(thrown)?;
    let mut steps = Vec::new();
    for holder in holders {
        for step in &needing {
            let template_id = step["id"].as_str().unwrap_or_default();
            let Some(id) = holder.step_ids.get(template_id).and_then(Value::as_str) else {
                continue;
            };
            if let Some(here) =
                crate::core::repo::pipelines::get_step(connection, id).map_err(thrown)?
                && here["type"] == "agent"
            {
                steps.push(here);
            }
        }
    }
    Ok(steps)
}

/// `installedKindReady(db, document, projectId, kind)`: whether every installed step of the kind
/// names an agent that runs work on the project; none where it has none.
fn installed_kind_ready(
    connection: &Connection,
    document: &Value,
    project_id: &str,
    kind: &str,
) -> Outcome<Option<bool>> {
    let steps = installed_steps_of_kind(connection, document, project_id, kind)?;
    if steps.is_empty() {
        return Ok(None);
    }
    let agents = list_agents(connection).map_err(thrown)?;
    let item = json!({ "previewAt": null, "projectId": project_id });
    for step in steps {
        let agent = step["agentId"]
            .as_str()
            .and_then(|id| agents.iter().find(|agent| agent["id"] == id));
        let runs = match agent {
            None => false,
            Some(agent) => {
                bound(agent)?
                    && core_domain_rs::port::step_agent_refusal(agent.clone(), item.clone())
                        .map_err(thrown)?
                        .is_none()
            }
        };
        if !runs {
            return Ok(Some(false));
        }
    }
    Ok(Some(true))
}

/// `projectNeeds(db, { document, preflight, projectId, signedInBackends, forge })`, each line
/// held to `GalleryNeedSchema`.
pub fn project_needs(
    connection: &Connection,
    document: &Value,
    preflight: &Value,
    project_id: &str,
    signed_in: &[String],
    forge: Vec<Value>,
) -> Outcome<Vec<Value>> {
    let mut adjusted = preflight.clone();
    if let Some(slots) = adjusted["roleSlots"].as_array_mut() {
        for slot in slots {
            let slug = slot["slug"].as_str().unwrap_or_default().to_owned();
            if let Some(ready) = installed_kind_ready(connection, document, project_id, &slug)? {
                slot["filled"] = Value::Bool(ready);
            }
        }
    }
    let mut extra = vec![workspace_need(connection, project_id, document)?];
    extra.extend(forge);
    extra.push(backend_need(preflight, signed_in));
    let mut needs: Vec<Value> = gallery_needs(&adjusted, extra, signed_in)?
        .into_iter()
        .filter(|need| need["key"] != "modules")
        .collect();
    needs.extend(module_needs(connection, project_id)?);
    needs.extend(assistant_need(connection, project_id, signed_in)?);
    Ok(needs.iter().map(held).collect())
}
