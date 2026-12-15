//! What a module run is told about where it runs (EO-711): `ctx.run`, `ctx.workspace` and
//! `ctx.project`, built once and sent on stdin (`ipc/domainQueries.ts`'s `intakeRunContext`,
//! `moduleRunContext` and `moduleProjectSnapshot`), read from the store as the screens read them.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::rows::{Fallible, Job, all, as_number, as_text, one, text};
use super::versions::json_column;
use crate::ported::pipelines::{PipelineScope, listed_pipeline_ids};

/// `SCRATCH_KIND`.
pub const SCRATCH_KIND: &str = "scratch";

/// `GIT_WORKTREE_KIND`.
pub const GIT_WORKTREE_KIND: &str = "git-worktree";

/// A number as JavaScript writes it.
pub fn js_number(value: f64) -> Value {
    crate::ported::js::number(value)
}

/// `specFields(parseSpecShape(row.spec_shape))`, as a module is told them: `{ name, kind,
/// required }` in the order the shape declares them.
pub fn spec_fields(spec_shape: &Value) -> Vec<Value> {
    let shape = crate::ported::items::spec_shape_of(spec_shape);
    let required: Vec<&str> = shape["required"]
        .as_array()
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    shape["properties"]
        .as_object()
        .map(|properties| {
            properties
                .iter()
                .map(|(name, property)| {
                    let kind = match property["type"].as_str() {
                        Some("array") => Value::String("string list".to_owned()),
                        _ => property["type"].clone(),
                    };
                    json!({ "name": name, "kind": kind, "required": required.contains(&name.as_str()) })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A workspace as `getWorkspace` reads it: its kind and its configuration with the git kind's
/// defaults filled (`GitWorkspaceConfigSchema`).
#[derive(Debug, Clone)]
pub struct WorkspaceRow {
    pub id: String,
    pub kind: String,
    pub project_id: Option<String>,
    pub config: Map<String, Value>,
}

impl WorkspaceRow {
    /// `workspaceLabel`: a repository's name, a folder's path, else the kind.
    pub fn label(&self) -> String {
        let named = match self.kind.as_str() {
            GIT_WORKTREE_KIND => self.config.get("name").and_then(Value::as_str),
            "folder" => self.config.get("path").and_then(Value::as_str),
            _ => None,
        };
        named.unwrap_or(&self.kind).to_owned()
    }

    pub fn is_git(&self) -> bool {
        self.kind == GIT_WORKTREE_KIND
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        self.config.get(key).and_then(Value::as_str)
    }
}

/// `getWorkspace(db, id)`.
pub fn workspace_row(connection: &Connection, id: &str) -> Fallible<Option<WorkspaceRow>> {
    one(
        connection,
        "SELECT id, kind, project_id, config FROM workspaces WHERE id = ?1",
        &[text(id)],
    )?
    .map(|row| {
        let kind = as_text(&row[1]).unwrap_or_default();
        let mut config = json_column(&row[3])?
            .as_object()
            .cloned()
            .unwrap_or_default();
        if kind == GIT_WORKTREE_KIND {
            let defaults = [
                ("description", Value::Null),
                ("baseBranch", json!("main")),
                ("testCommand", Value::Null),
                ("lintCommand", Value::Null),
                ("buildCommand", Value::Null),
                ("forgeOpenPr", json!(false)),
                ("forgeKind", Value::Null),
                ("forgeRemote", json!("origin")),
                ("forgeDraft", json!(false)),
                ("forgeTemplatePath", Value::Null),
                ("forgeReviewers", json!([])),
            ];
            for (key, default) in defaults {
                config.entry(key).or_insert(default);
            }
        }
        Ok(WorkspaceRow {
            id: as_text(&row[0]).unwrap_or_default(),
            kind,
            project_id: as_text(&row[2]),
            config,
        })
    })
    .transpose()
}

/// `projectWorkspaceList(db, projectId)`: by position, then id.
pub fn project_workspace_rows(
    connection: &Connection,
    project: &str,
) -> Fallible<Vec<WorkspaceRow>> {
    let mut rows = Vec::new();
    for row in all(
        connection,
        "SELECT id FROM workspaces WHERE project_id = ?1 ORDER BY position ASC, id ASC",
        &[text(project)],
    )? {
        if let Some(id) = as_text(&row[0])
            && let Some(found) = workspace_row(connection, &id)?
        {
            rows.push(found);
        }
    }
    Ok(rows)
}

/// `{ id, name }` of a pipeline, or null.
pub fn pipeline_ref(connection: &Connection, id: Option<&str>) -> Fallible<Value> {
    let Some(id) = id else {
        return Ok(Value::Null);
    };
    Ok(one(
        connection,
        "SELECT id, name FROM pipelines WHERE id = ?1",
        &[text(id)],
    )?
    .map_or(
        Value::Null,
        |row| json!({ "id": as_text(&row[0]), "name": as_text(&row[1]) }),
    ))
}

/// `moduleProjectSnapshot(db, project)`: `ctx.project`, or null for no project.
pub fn project_snapshot(connection: &Connection, project: Option<&str>) -> Fallible<Value> {
    let Some(project) = project else {
        return Ok(Value::Null);
    };
    let Some(row) = one(
        connection,
        "SELECT id, name, key_prefix FROM projects WHERE id = ?1",
        &[text(project)],
    )?
    else {
        return Ok(Value::Null);
    };
    let workspaces: Vec<Value> = project_workspace_rows(connection, project)?
        .iter()
        .map(|workspace| json!({ "kind": workspace.kind, "id": workspace.id, "name": workspace.label() }))
        .collect();
    let mut item_types = Vec::new();
    for row in all(
        connection,
        "SELECT id, slug, label, container, spec_shape FROM item_types WHERE item_types.project_id = ?1 \
         ORDER BY item_types.created_at ASC, item_types.slug ASC",
        &[text(project)],
    )? {
        item_types.push(json!({
            "id": as_text(&row[0]),
            "slug": as_text(&row[1]),
            "label": as_text(&row[2]),
            "container": as_number(&row[3]).is_some_and(|flag| flag != 0.0),
            "fields": spec_fields(&json_column(&row[4])?),
        }));
    }
    let ids = listed_pipeline_ids(connection, PipelineScope::Project(Some(project)))
        .map_err(super::rows::broken)?;
    let mut pipelines = Vec::new();
    for id in ids {
        let name = one(
            connection,
            "SELECT name FROM pipelines WHERE id = ?1",
            &[text(&id)],
        )?
        .and_then(|row| as_text(&row[0]));
        let steps: Vec<Value> = all(
            connection,
            "SELECT id, name, type FROM pipeline_steps WHERE pipeline_id = ?1 AND retired_version IS NULL ORDER BY position ASC",
            &[text(&id)],
        )?
        .into_iter()
        .map(|step| json!({ "id": as_text(&step[0]), "name": as_text(&step[1]), "kind": as_text(&step[2]) }))
        .collect();
        pipelines.push(json!({ "id": id, "name": name, "steps": steps }));
    }
    Ok(json!({
        "id": as_text(&row[0]),
        "name": as_text(&row[1]),
        "keyPrefix": as_text(&row[2]),
        "workspaces": workspaces,
        "itemTypes": item_types,
        "pipelines": pipelines,
    }))
}

/// `intakeRunContext(db, { job, intervalMs, now })`: no step and nowhere it came from, the job's
/// pipeline and project, and a scratch directory.
pub fn intake_run_context(
    connection: &Connection,
    job: &Job,
    interval_ms: f64,
    now: f64,
) -> Fallible<Value> {
    let started_at = job.created_at;
    Ok(json!({
        "run": {
            "step": null,
            "pipeline": pipeline_ref(connection, job.pipeline_id.as_deref())?,
            "attempt": 1,
            "cameFrom": { "step": null, "result": null },
            "trial": false,
            "watch": {
                "startedAt": js_number(started_at),
                "waitingMs": js_number((now - started_at).max(0.0)),
                "intervalMs": js_number(interval_ms),
            },
        },
        "workspace": { "kind": SCRATCH_KIND, "id": null, "name": null, "git": null },
        "project": project_snapshot(connection, job.project_id.as_deref())?,
    }))
}

/// A boolean column as Drizzle reads one.
pub fn flag(value: &Sql) -> bool {
    as_number(value).is_some_and(|flag| flag != 0.0)
}
