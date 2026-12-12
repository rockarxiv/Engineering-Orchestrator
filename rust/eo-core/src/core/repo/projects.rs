//! `projectsRepo.ts` and `workspacesRepo.ts`'s reads: a project, the archived and mid-adoption
//! projects' items, a workspace and what to call it, a project's workspaces; and the two project
//! choices the IPC layer makes, `activeProjectId` (`ipc/repositoryCommands.ts`) and
//! `chatPipelineProjectId` (`ipc/pipelineHome.ts`).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::store::refuse;
use crate::core::store::sql::{all, bound, first, js, json_column, text as text_of};
use crate::core::store::{Outcome, Store};

use super::{arg, or_undefined, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getProject" => store.read(|c| get_project(c, text(args, 0)).map(or_undefined)),
        "archivedProjectOf" => {
            store.read(|c| archived_project_of(c, text(args, 0)).map(or_undefined))
        }
        "itemsOnArchivedProjects" => store.read(|c| {
            items_where(c, "projects.archived_at IS NOT NULL").map(|ids| json!({ "$set": ids }))
        }),
        "itemsMidAdoption" => store.read(|c| {
            items_where(c, "projects.adopting_at IS NOT NULL").map(|ids| json!({ "$set": ids }))
        }),
        "getWorkspace" => store.read(|c| get_workspace(c, text(args, 0)).map(or_undefined)),
        "workspaceLabel" => Ok(Value::String(workspace_label(arg(args, 0)))),
        "projectWorkspaceList" => {
            store.read(|c| project_workspace_list(c, text(args, 0)).map(Value::Array))
        }
        "activeProjectId" => store.read(|c| {
            crate::ported::items::active_project_id(c)
                .map_err(refuse)
                .map(|id| id.map_or(Value::Null, Value::String))
        }),
        "chatPipelineProjectId" => store.read(|c| chat_pipeline_project_id(c, arg(args, 0))),
        _ => return None,
    })
}

/// `toDomain` (`projectsRepo.ts`), from `PROJECT_COLUMNS`.
fn project_of(row: &[Sql]) -> Value {
    let mut project = Map::new();
    for (index, key) in [
        "id",
        "name",
        "keyPrefix",
        "managedAt",
        "keptLocalAt",
        "ownerId",
        "adoptingAt",
        "archivedAt",
        "createdAt",
        "updatedAt",
    ]
    .into_iter()
    .enumerate()
    {
        project.insert(key.into(), js(&row[index]));
    }
    Value::Object(project)
}

const PROJECT_COLUMNS: &str = "projects.id, projects.name, projects.key_prefix, projects.managed_at, projects.kept_local_at, \
     projects.owner_id, projects.adopting_at, projects.archived_at, projects.created_at, projects.updated_at";

/// `getProject(db, id)`.
pub fn get_project(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    Ok(first(
        connection,
        &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE projects.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| project_of(&row)))
}

/// `archivedProjectOf(db, itemId)`: the archived project the item is on, or `None` while its
/// project is live or it has none (EO-347).
pub fn archived_project_of(
    connection: &Connection,
    item_id: &str,
) -> rusqlite::Result<Option<Value>> {
    Ok(first(
        connection,
        &format!(
            "SELECT {PROJECT_COLUMNS} FROM items INNER JOIN projects ON projects.id = items.project_id \
             WHERE (items.id = ?1 AND projects.archived_at IS NOT NULL)"
        ),
        &[bound(item_id)],
    )?
    .map(|row| project_of(&row)))
}

/// `itemsOnArchivedProjects(db)` and `itemsMidAdoption(db)`: the items whose project meets
/// `condition`.
fn items_where(connection: &Connection, condition: &str) -> rusqlite::Result<Vec<Value>> {
    let mut ids: Vec<Value> = Vec::new();
    for row in all(
        connection,
        &format!(
            "SELECT items.id FROM items INNER JOIN projects ON projects.id = items.project_id WHERE {condition}"
        ),
        &[],
    )? {
        let id = js(&row[0]);
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// `toDomain` (`workspacesRepo.ts`): a `workspaces` row, its config parsed by its kind's schema.
fn workspace_of(row: &[Sql]) -> rusqlite::Result<Value> {
    let raw = json_column(&row[3], "workspaces.config")?;
    let config = crate::ported::workspaces::parse_config(&row[2], &raw)
        .ok_or_else(|| refuse("workspaces.config: refused by its kind's schema"))?;
    let mut workspace = Map::new();
    workspace.insert("id".into(), js(&row[0]));
    workspace.insert("projectId".into(), js(&row[1]));
    workspace.insert("kind".into(), js(&row[2]));
    workspace.insert("position".into(), js(&row[4]));
    workspace.insert("config".into(), Value::Object(config));
    workspace.insert("createdAt".into(), js(&row[5]));
    workspace.insert("updatedAt".into(), js(&row[6]));
    Ok(Value::Object(workspace))
}

const WORKSPACE_COLUMNS: &str = "id, project_id, kind, config, position, created_at, updated_at";

/// `getWorkspace(db, id)`.
pub fn get_workspace(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE workspaces.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| workspace_of(&row))
    .transpose()
}

/// `projectWorkspaceList(db, projectId)`: by position, then id, each read as `getWorkspace`
/// reads it.
pub fn project_workspace_list(
    connection: &Connection,
    project_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    let ids = all(
        connection,
        "SELECT id FROM workspaces WHERE workspaces.project_id = ?1 ORDER BY workspaces.position ASC, workspaces.id ASC",
        &[bound(project_id)],
    )?;
    let mut listed = Vec::with_capacity(ids.len());
    for row in ids {
        if let Some(id) = text_of(&row[0])
            && let Some(workspace) = get_workspace(connection, &id)?
        {
            listed.push(workspace);
        }
    }
    Ok(listed)
}

/// `workspaceLabel(workspace)`: a repository's name, a folder's path, or the kind.
pub fn workspace_label(workspace: &Value) -> String {
    let kind = workspace["kind"].as_str().unwrap_or_default();
    let config = &workspace["config"];
    let named = |key: &str| config.get(key).and_then(Value::as_str).map(str::to_owned);
    match kind {
        "git-worktree" => named("name"),
        "folder" => named("path"),
        _ => None,
    }
    .unwrap_or_else(|| kind.to_owned())
}

/// `chatPipelineProjectId(db, chatProjectId)`: the chat's project, else the oldest project, else
/// `null`.
pub fn chat_pipeline_project_id(
    connection: &Connection,
    chat_project_id: &Value,
) -> rusqlite::Result<Value> {
    if !chat_project_id.is_null() && !crate::core::unported::is_undefined(chat_project_id) {
        return Ok(chat_project_id.clone());
    }
    Ok(first(
        connection,
        "SELECT id FROM projects ORDER BY projects.created_at ASC",
        &[],
    )?
    .map_or(Value::Null, |row| js(&row[0])))
}
