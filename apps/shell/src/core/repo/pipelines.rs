//! `pipelineStepsRepo.ts`'s reads — a pipeline, its steps and routes, the organisation's
//! visibility rules of `listPipelines`, the off-board steps — and `jobsRepo.ts`'s
//! `pipelineHasWebhookEntry`.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::jobs::versions::{entry_rules_of, to_step};
use crate::core::store::refuse;
use crate::core::store::sql::{all, boolean, bound, first, js, json_column};
use crate::core::store::{Outcome, Store};
use crate::ported::pipelines::{PipelineScope, listed_pipeline_ids_with};

use super::{arg, or_undefined, text};
use crate::core::unported::is_undefined;

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getPipeline" => store.read(|c| get_pipeline(c, text(args, 0)).map(or_undefined)),
        "getStep" => store.read(|c| get_step(c, text(args, 0)).map(or_undefined)),
        "listPipelineSteps" => store.read(|c| list_pipeline_steps(c).map(Value::Array)),
        "listStepsForPipeline" => {
            store.read(|c| list_steps_for_pipeline(c, text(args, 0)).map(Value::Array))
        }
        "listRoutesForPipeline" => {
            store.read(|c| list_routes_for_pipeline(c, text(args, 0)).map(Value::Array))
        }
        "listPipelines" => store.read(|c| {
            list_pipelines(c, args.first(), arg(args, 1) == &Value::Bool(true)).map(Value::Array)
        }),
        "offBoardStepIds" => {
            store.read(|c| off_board_step_ids(c).map(|ids| json!({ "$set": ids })))
        }
        "pipelineHasWebhookEntry" => store.read(|c| {
            crate::ported::pipelines_writes::has_webhook_entry(c, text(args, 0)).map(Value::Bool)
        }),
        _ => return None,
    })
}

/// The `pipeline_steps` columns `toStep` reads, in `to_step`'s order.
pub(crate) const STEP_COLUMNS: &str = "id, pipeline_id, position, name, type, agent_id, entry_action, instructions_summary, is_terminal, \
     plan_mode, workspace_mode, workspace_id, off_board, owner_person_id, owner_group_id, inputs, timeout_ms, \
     watch_every_minutes, watch_give_up_hours, watch_never_gives_up, results, module_version, brief";

/// The `pipelines` columns `toPipeline` reads.
const PIPELINE_COLUMNS: &str = "id, project_id, name, icon, entry_step_id, position, preview_item, webhook_unattended, entry_rules, archived_at";

/// `previewItemOf`: the template item, `PreviewItemSchema` parsed, or `null` for none or one it
/// refuses.
fn preview_item_of(value: &Value) -> Value {
    let Some(fields) = value.as_object() else {
        return Value::Null;
    };
    let filled = |key: &str| match fields.get(key) {
        Some(Value::String(text)) if text.encode_utf16().count() >= 1 => Some(text.clone()),
        _ => None,
    };
    let (Some(title), Some(kind)) = (filled("title"), filled("type")) else {
        return Value::Null;
    };
    let body = match fields.get("body") {
        None => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(_) => return Value::Null,
    };
    let spec = match fields.get("spec") {
        None => json!({}),
        Some(Value::Object(spec)) => Value::Object(spec.clone()),
        Some(_) => return Value::Null,
    };
    json!({ "title": title, "type": kind, "body": body, "spec": spec })
}

/// `toPipeline`: a `pipelines` row as `Pipeline`.
fn pipeline_of(row: &[Sql]) -> rusqlite::Result<Value> {
    let preview = json_column(&row[6], "pipelines.preview_item")?;
    let rules = json_column(&row[8], "pipelines.entry_rules")?;
    let mut pipeline = Map::new();
    pipeline.insert("id".into(), js(&row[0]));
    pipeline.insert("projectId".into(), js(&row[1]));
    pipeline.insert("name".into(), js(&row[2]));
    pipeline.insert("icon".into(), js(&row[3]));
    pipeline.insert("entryStepId".into(), js(&row[4]));
    pipeline.insert("position".into(), js(&row[5]));
    pipeline.insert("previewItem".into(), preview_item_of(&preview));
    pipeline.insert("webhookUnattended".into(), Value::Bool(boolean(&row[7])));
    pipeline.insert(
        "entryRules".into(),
        Value::Array(entry_rules_of(Some(&rules)).unwrap_or_default()),
    );
    pipeline.insert("archivedAt".into(), js(&row[9]));
    Ok(Value::Object(pipeline))
}

/// `getPipeline(db, id)`.
pub fn get_pipeline(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    pipeline_by(connection, &bound(id))
}

fn pipeline_by(connection: &Connection, id: &Sql) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {PIPELINE_COLUMNS} FROM pipelines WHERE pipelines.id = ?1"),
        std::slice::from_ref(id),
    )?
    .map(|row| pipeline_of(&row))
    .transpose()
}

/// `listPipelines(db, projectId?, includeArchived)`: every live pipeline but a trial, oldest
/// position first, seen from `projectId` by the organisation's rules (EO-766): a project's own,
/// the shared ones a managed or unsplit project still sees or that stay shared, and those a
/// managed project is served.
pub fn list_pipelines(
    connection: &Connection,
    project_id: Option<&Value>,
    include_archived: bool,
) -> rusqlite::Result<Vec<Value>> {
    let scope = match project_id {
        None => PipelineScope::Every,
        Some(given) if is_undefined(given) => PipelineScope::Every,
        Some(Value::Null) => PipelineScope::Project(None),
        Some(Value::String(id)) => PipelineScope::Project(Some(id)),
        Some(_) => PipelineScope::Project(Some("")),
    };
    let ids = listed_pipeline_ids_with(connection, scope, include_archived).map_err(refuse)?;
    let mut listed = Vec::with_capacity(ids.len());
    for id in &ids {
        if let Some(pipeline) = pipeline_by(connection, id)? {
            listed.push(pipeline);
        }
    }
    Ok(listed)
}

/// `getStep(db, id)`: the step's row, retired or not.
pub fn get_step(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {STEP_COLUMNS} FROM pipeline_steps WHERE pipeline_steps.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| to_step(&row).map(Value::Object))
    .transpose()
}

/// `listPipelineSteps(db)`: every step of every pipeline, retired ones included, by pipeline
/// and position.
pub fn list_pipeline_steps(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        &format!(
            "SELECT {STEP_COLUMNS} FROM pipeline_steps ORDER BY pipeline_steps.pipeline_id ASC, pipeline_steps.position ASC"
        ),
        &[],
    )?
    .iter()
    .map(|row| to_step(row).map(Value::Object))
    .collect()
}

/// `listStepsForPipeline(db, pipelineId)`: the current version's steps, by position.
pub fn list_steps_for_pipeline(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        &format!(
            "SELECT {STEP_COLUMNS} FROM pipeline_steps WHERE (pipeline_steps.pipeline_id = ?1 AND pipeline_steps.retired_version IS NULL) \
             ORDER BY pipeline_steps.position ASC"
        ),
        &[bound(pipeline_id)],
    )?
    .iter()
    .map(|row| to_step(row).map(Value::Object))
    .collect()
}

/// `toRoute`: a `step_routes` row as `StepRoute`.
fn route_of(row: &[Sql]) -> Value {
    let mut route = Map::new();
    for (index, key) in [
        "id",
        "pipelineId",
        "fromStepId",
        "resultKey",
        "label",
        "tone",
        "target",
        "position",
        "traversalLimit",
    ]
    .into_iter()
    .enumerate()
    {
        route.insert(key.into(), js(&row[index]));
    }
    Value::Object(route)
}

/// `listRoutesForPipeline(db, pipelineId)`: every route of the pipeline, by position.
pub fn list_routes_for_pipeline(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        "SELECT id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit \
         FROM step_routes WHERE step_routes.pipeline_id = ?1 ORDER BY step_routes.position ASC",
        &[bound(pipeline_id)],
    )?
    .iter()
    .map(|row| route_of(row))
    .collect())
}

/// `offBoardStepIds(db)`: the steps that hold something other than work.
pub fn off_board_step_ids(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        "SELECT id FROM pipeline_steps WHERE pipeline_steps.off_board = 1",
        &[],
    )?
    .iter()
    .map(|row| js(&row[0]))
    .collect())
}
