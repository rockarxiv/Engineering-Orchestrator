//! `pipelineVersionsRepo.ts`'s reads: a version by id or number, the graph it froze, and the
//! step an item stands on as its own version defines it (EO-327).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::jobs::versions::stored_snapshot;
use crate::core::store::sql::{bind, bound, first, js};
use crate::core::store::{Outcome, Store};

use super::pipelines::{STEP_COLUMNS, get_step, list_routes_for_pipeline, list_steps_for_pipeline};
use super::{arg, or_undefined, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getPipelineVersion" => {
            store.read(|c| get_pipeline_version(c, text(args, 0)).map(or_undefined))
        }
        "pipelineVersionByNumber" => store.read(|c| {
            pipeline_version_by_number(c, text(args, 0), arg(args, 1)).map(or_undefined)
        }),
        "versionSnapshot" => store.read(|c| version_snapshot(c, text(args, 0)).map(or_undefined)),
        "boundGraphForItem" => store.read(|c| {
            bound_graph_for_item(c, arg(args, 0)).map(|bound| bound.unwrap_or(Value::Null))
        }),
        "graphForItem" => store.read(|c| graph_for_item(c, arg(args, 0))),
        "stepForItem" => store.read(|c| step_for_item(c, arg(args, 0)).map(or_undefined)),
        "stepsOfVersion" => store.read(|c| {
            steps_of_version(c, text(args, 0), text(args, 1)).map(Value::Array)
        }),
        "versionHasStep" => {
            store.read(|c| version_has_step(c, arg(args, 0), text(args, 1)).map(Value::Bool))
        }
        "stepsByItemVersion" => store.read(|c| {
            steps_by_item_version(c, list(arg(args, 0))).map(|resolved| {
                json!({ "$map": resolved.into_iter().map(|(id, step)| json!([id, step])).collect::<Vec<_>>() })
            })
        }),
        "finishedItemIds" => store.read(|c| {
            finished_item_ids(c, list(arg(args, 0))).map(|ids| json!({ "$set": ids }))
        }),
        "isFinishedOnItsVersion" => {
            store.read(|c| is_finished_on_its_version(c, arg(args, 0)).map(Value::Bool))
        }
        _ => return None,
    })
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// A field of an item as `BoundItem` reads it, bound to a statement: `undefined` as `null`.
fn column(item: &Value, key: &str) -> Sql {
    item.get(key).map_or(Sql::Null, bind)
}

/// `toVersion`: a `pipeline_versions` row as `PipelineVersionRow`.
fn version_of(row: &[Sql]) -> Value {
    let mut version = Map::new();
    for (index, key) in [
        "id",
        "pipelineId",
        "number",
        "createdAt",
        "createdBy",
        "releaseNotes",
    ]
    .into_iter()
    .enumerate()
    {
        version.insert(key.into(), js(&row[index]));
    }
    Value::Object(version)
}

const VERSION_COLUMNS: &str = "id, pipeline_id, number, created_at, created_by, release_notes";

/// `getPipelineVersion(db, versionId)`.
pub fn get_pipeline_version(
    connection: &Connection,
    version_id: &str,
) -> rusqlite::Result<Option<Value>> {
    Ok(first(
        connection,
        &format!("SELECT {VERSION_COLUMNS} FROM pipeline_versions WHERE pipeline_versions.id = ?1"),
        &[bound(version_id)],
    )?
    .map(|row| version_of(&row)))
}

/// `pipelineVersionByNumber(db, pipelineId, number)`: one version by the number a person reads.
pub fn pipeline_version_by_number(
    connection: &Connection,
    pipeline_id: &str,
    number: &Value,
) -> rusqlite::Result<Option<Value>> {
    Ok(first(
        connection,
        &format!(
            "SELECT {VERSION_COLUMNS} FROM pipeline_versions \
             WHERE (pipeline_versions.pipeline_id = ?1 AND pipeline_versions.number = ?2)"
        ),
        &[bound(pipeline_id), bind(number)],
    )?
    .map(|row| version_of(&row)))
}

/// `versionSnapshot(db, versionId)`: the document a version froze, or `None` where there is no
/// such version or its JSON is not one this build reads.
pub fn version_snapshot(
    connection: &Connection,
    version_id: &str,
) -> rusqlite::Result<Option<Value>> {
    Ok(
        stored_snapshot(connection, &bound(version_id))?.map(|snapshot| {
            json!({
                "steps": snapshot.steps,
                "routes": snapshot.routes,
                "entryStepId": snapshot.entry_step_id,
                "entryRules": snapshot.entry_rules,
            })
        }),
    )
}

/// `boundGraphForItem(db, item)`: the older version an item is bound to, its number, steps and
/// routes; `None` (`null`) where the live graph answers — no pipeline or version, the current
/// version, or a document this build cannot read.
pub fn bound_graph_for_item(
    connection: &Connection,
    item: &Value,
) -> rusqlite::Result<Option<Value>> {
    let pipeline_id = column(item, "pipelineId");
    let version_id = column(item, "pipelineVersionId");
    if matches!(pipeline_id, Sql::Null) || matches!(version_id, Sql::Null) {
        return Ok(None);
    }
    let Some(pipeline) = first(
        connection,
        "SELECT current_version_id FROM pipelines WHERE pipelines.id = ?1",
        std::slice::from_ref(&pipeline_id),
    )?
    else {
        return Ok(None);
    };
    if pipeline[0] == version_id {
        return Ok(None);
    }
    let Some(number) = first(
        connection,
        "SELECT number FROM pipeline_versions WHERE pipeline_versions.id = ?1",
        std::slice::from_ref(&version_id),
    )?
    else {
        return Ok(None);
    };
    let Some(snapshot) = stored_snapshot(connection, &version_id)? else {
        return Ok(None);
    };
    Ok(Some(json!({
        "number": js(&number[0]),
        "steps": snapshot.steps,
        "routes": snapshot.routes,
    })))
}

/// `graphForItem(db, item)`: the item's own version's graph, or the live one.
pub fn graph_for_item(connection: &Connection, item: &Value) -> rusqlite::Result<Value> {
    let Some(pipeline_id) = item.get("pipelineId").and_then(Value::as_str) else {
        return Ok(json!({ "steps": [], "routes": [] }));
    };
    if let Some(bound) = bound_graph_for_item(connection, item)? {
        return Ok(bound);
    }
    Ok(json!({
        "steps": list_steps_for_pipeline(connection, pipeline_id)?,
        "routes": list_routes_for_pipeline(connection, pipeline_id)?,
    }))
}

/// The steps of a bound graph, where there is one.
fn bound_steps(bound: Option<&Value>) -> Option<&[Value]> {
    bound.and_then(|bound| bound["steps"].as_array().map(Vec::as_slice))
}

/// `stepForItem(db, item)`: the step the item stands on as its own version defines it, the live
/// row where that version lacks it, `None` for an item on no step.
pub fn step_for_item(connection: &Connection, item: &Value) -> rusqlite::Result<Option<Value>> {
    let step_id = match item.get("stepId") {
        None | Some(Value::Null) => return Ok(None),
        Some(step_id) => step_id,
    };
    let bound = bound_graph_for_item(connection, item)?;
    if let Some(step) = bound_steps(bound.as_ref())
        .and_then(|steps| steps.iter().find(|step| step.get("id") == Some(step_id)))
    {
        return Ok(Some(step.clone()));
    }
    match step_id {
        Value::String(id) => get_step(connection, id),
        other => step_by(connection, other),
    }
}

fn step_by(connection: &Connection, id: &Value) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {STEP_COLUMNS} FROM pipeline_steps WHERE pipeline_steps.id = ?1"),
        &[bind(id)],
    )?
    .map(|row| crate::core::jobs::versions::to_step(&row).map(Value::Object))
    .transpose()
}

/// `versionHasStep(db, item, stepId)`: whether the item's own version has the step.
pub fn version_has_step(
    connection: &Connection,
    item: &Value,
    step_id: &str,
) -> rusqlite::Result<bool> {
    let bound = bound_graph_for_item(connection, item)?;
    Ok(match bound_steps(bound.as_ref()) {
        None => true,
        Some(steps) => steps.iter().any(|step| step["id"] == step_id),
    })
}

/// `stepsOfVersion(db, pipelineId, versionId)`: the steps one version holds.
pub fn steps_of_version(
    connection: &Connection,
    pipeline_id: &str,
    version_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    let item = json!({ "pipelineId": pipeline_id, "pipelineVersionId": version_id });
    match bound_graph_for_item(connection, &item)? {
        Some(Value::Object(mut bound)) => Ok(match bound.remove("steps") {
            Some(Value::Array(steps)) => steps,
            _ => Vec::new(),
        }),
        _ => list_steps_for_pipeline(connection, pipeline_id),
    }
}

/// `stepsByItemVersion(db, items)`: each item on an older version, by id, with its step as that
/// version defines it; one read of each version.
pub fn steps_by_item_version(
    connection: &Connection,
    items: &[Value],
) -> rusqlite::Result<Vec<(Value, Value)>> {
    let mut by_version: Vec<(Value, Option<Value>)> = Vec::new();
    let mut resolved: Vec<(Value, Value)> = Vec::new();
    for item in items {
        let version_id = item
            .get("pipelineVersionId")
            .cloned()
            .unwrap_or(Value::Null);
        let step_id = item.get("stepId").cloned().unwrap_or(Value::Null);
        if version_id.is_null() || step_id.is_null() {
            continue;
        }
        if !by_version.iter().any(|(id, _)| *id == version_id) {
            let bound = bound_graph_for_item(connection, item)?;
            by_version.push((version_id.clone(), bound));
        }
        let bound = by_version
            .iter()
            .find(|(id, _)| *id == version_id)
            .and_then(|(_, bound)| bound.as_ref());
        let Some(steps) = bound_steps(bound) else {
            continue;
        };
        if let Some(step) = steps.iter().find(|step| step.get("id") == Some(&step_id)) {
            let id = item.get("id").cloned().unwrap_or(Value::Null);
            match resolved.iter_mut().find(|(seen, _)| *seen == id) {
                Some(entry) => entry.1 = step.clone(),
                None => resolved.push((id, step.clone())),
            }
        }
    }
    Ok(resolved)
}

/// `finishedItemIds(db, rows)`: the items standing on a terminal step, as each one's own version
/// defines it.
pub fn finished_item_ids(connection: &Connection, rows: &[Value]) -> rusqlite::Result<Vec<Value>> {
    let bound = steps_by_item_version(connection, rows)?;
    let live_terminal: Vec<Value> = super::pipelines::list_pipeline_steps(connection)?
        .into_iter()
        .filter(|step| step["isTerminal"] == Value::Bool(true))
        .map(|step| step["id"].clone())
        .collect();
    let mut finished: Vec<Value> = Vec::new();
    for item in rows {
        let step_id = match item.get("stepId") {
            None | Some(Value::Null) => continue,
            Some(step_id) => step_id,
        };
        let id = item.get("id").cloned().unwrap_or(Value::Null);
        let terminal = match bound.iter().find(|(seen, _)| *seen == id) {
            Some((_, own)) => own["isTerminal"] == Value::Bool(true),
            None => live_terminal.contains(step_id),
        };
        if terminal && !finished.contains(&id) {
            finished.push(id);
        }
    }
    Ok(finished)
}

/// `isFinishedOnItsVersion(db, item)`.
pub fn is_finished_on_its_version(connection: &Connection, item: &Value) -> rusqlite::Result<bool> {
    Ok(
        step_for_item(connection, item)?
            .is_some_and(|step| step["isTerminal"] == Value::Bool(true)),
    )
}
