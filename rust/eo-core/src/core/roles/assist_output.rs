//! What an `assist` turn returned, read through `AssistOutputSchema` (`@eo/core`'s
//! `schemas/assist.ts`), and the catalog and pipeline reads the assistant's replies and cards
//! make that nothing ported before them needed.
//!
//! The schema is the gated crate `core-schemas-assist-rs` (`assist_output_safe_parse`), used
//! rather than written again (CORE.md rule 6). Its answer holds `{"$undefined": true}` for a key
//! zod kept as `undefined`; [`defined`] leaves such a key out, which is what every `=== undefined`
//! the TypeScript asks of it reads, and what `JSON.stringify` and the recorder's `json` write.
//!
//! Reads only. Each is the column subset its caller reads, or the whole row where the row is
//! handed on (a step to `settledStepSettings`, a module to `publishedStepInputs`), read as the
//! repo reads it: `listStepsForPipeline` (live steps by position), `listRoutesForPipeline` (by
//! position), `listModules(db, true)` (by slug), `getModuleBySlug`, `getPipeline`, `getStep` and
//! `listItemsOnStepIncludingArchived`.

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value};

use crate::core::store::sql::{all, bound, first, js};
use crate::core::store::{Outcome, Store};
use crate::core::unported::is_undefined;

use super::conversation_thread::Schema;
use super::module_reads::get_module;

/// `AssistOutputSchema`: `safeParse`'s data, `undefined` keys left out, where it passes.
pub const ASSIST_OUTPUT: Schema = Schema {
    name: "AssistOutputSchema",
    parse: assist_output,
};

/// `AssistOutputSchema.safeParse(value)`'s data, or `None` where it fails.
pub fn assist_output(value: &Value) -> Option<Value> {
    let answer = core_schemas_assist_rs::port::assist_output_safe_parse(value.clone()).ok()?;
    if answer.get("success") != Some(&Value::Bool(true)) {
        return None;
    }
    Some(defined(answer.get("data").unwrap_or(&Value::Null)))
}

/// A value as `JSON.stringify` writes it: a key holding `undefined` left out of an object, and
/// `undefined` in an array written `null`.
pub fn defined(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter(|(_, item)| !is_undefined(item))
                .map(|(key, item)| (key.clone(), defined(item)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| {
                    if is_undefined(item) {
                        Value::Null
                    } else {
                        defined(item)
                    }
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A list field of a parsed value, or none (`value.key ?? []`).
pub fn listed<'v>(value: &'v Value, key: &str) -> &'v [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

// ── Reads ───────────────────────────────────────────────────────────

/// The live `pipeline_steps` columns `toStep` reads, in its order.
const STEP_COLUMNS: &str = "id, pipeline_id, position, name, type, agent_id, entry_action, instructions_summary, is_terminal, \
     plan_mode, workspace_mode, workspace_id, off_board, owner_person_id, owner_group_id, inputs, timeout_ms, \
     watch_every_minutes, watch_give_up_hours, watch_never_gives_up, results, module_version, brief";

/// `getPipeline(db, id)`: the fields of `Pipeline` the assistant reads — `id`, `projectId`,
/// `name`, `webhookUnattended` and `archivedAt`.
pub fn get_pipeline(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT id, project_id, name, webhook_unattended, archived_at FROM pipelines WHERE pipelines.id = ?1",
            &[bound(id)],
        )?
        .map(|row| {
            let mut pipeline = Map::new();
            pipeline.insert("id".into(), js(&row[0]));
            pipeline.insert("projectId".into(), js(&row[1]));
            pipeline.insert("name".into(), js(&row[2]));
            pipeline.insert(
                "webhookUnattended".into(),
                Value::Bool(crate::core::store::sql::boolean(&row[3])),
            );
            pipeline.insert("archivedAt".into(), js(&row[4]));
            Value::Object(pipeline)
        }))
    })
}

/// `getStep(db, id)`'s `name` and `pipelineId`, where the row is there.
pub fn get_step(store: &Store, id: &str) -> Outcome<Option<(Value, String)>> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT name, pipeline_id FROM pipeline_steps WHERE pipeline_steps.id = ?1",
            &[bound(id)],
        )?
        .map(|row| {
            (
                js(&row[0]),
                crate::core::store::sql::text(&row[1]).unwrap_or_default(),
            )
        }))
    })
}

/// `listStepsForPipeline(db, pipelineId)`: the current version's steps, by position, as
/// `PipelineStep`.
pub fn list_steps_for_pipeline(store: &Store, pipeline_id: &str) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        all(
            connection,
            &format!(
                "SELECT {STEP_COLUMNS} FROM pipeline_steps WHERE (pipeline_steps.pipeline_id = ?1 AND pipeline_steps.retired_version IS NULL) \
                 ORDER BY pipeline_steps.position ASC"
            ),
            &[bound(pipeline_id)],
        )?
        .iter()
        .map(|row| crate::core::jobs::versions::to_step(row).map(Value::Object))
        .collect()
    })
}

/// `listRoutesForPipeline(db, pipelineId)`, by position: each route's `fromStepId`, `resultKey`
/// and `traversalLimit`.
pub fn route_limits(store: &Store, pipeline_id: &str) -> Outcome<Vec<(Value, Value, Value)>> {
    store.read(|connection| {
        Ok(all(
            connection,
            "SELECT from_step_id, result_key, traversal_limit FROM step_routes WHERE step_routes.pipeline_id = ?1 \
             ORDER BY step_routes.position ASC",
            &[bound(pipeline_id)],
        )?
        .iter()
        .map(|row| (js(&row[0]), js(&row[1]), js(&row[2])))
        .collect())
    })
}

fn module_ids(store: &Store, statement: &str, parameters: &[Sql]) -> Outcome<Vec<String>> {
    store.read(|connection| {
        Ok(all(connection, statement, parameters)?
            .iter()
            .filter_map(|row| crate::core::store::sql::text(&row[0]))
            .collect())
    })
}

/// `listModules(db, true)`: every module, deleted ones too, by slug.
pub fn list_modules(store: &Store) -> Outcome<Vec<Value>> {
    let mut modules = Vec::new();
    for id in module_ids(
        store,
        "SELECT id FROM modules ORDER BY modules.slug ASC",
        &[],
    )? {
        if let Some(module) = get_module(store, &id)? {
            modules.push(module);
        }
    }
    Ok(modules)
}

/// `getModuleBySlug(db, slug)`.
pub fn get_module_by_slug(store: &Store, slug: &str) -> Outcome<Option<Value>> {
    match module_ids(
        store,
        "SELECT id FROM modules WHERE modules.slug = ?1",
        &[bound(slug)],
    )?
    .first()
    {
        Some(id) => get_module(store, id),
        None => Ok(None),
    }
}

/// `listItemsOnStepIncludingArchived(db, stepId)`: the ids of the items on a step, put-away ones
/// too.
pub fn item_ids_on_step(store: &Store, step_id: &str) -> Outcome<Vec<String>> {
    store.read(|connection| {
        Ok(all(
            connection,
            "SELECT id FROM items WHERE items.step_id = ?1",
            &[bound(step_id)],
        )?
        .iter()
        .filter_map(|row| crate::core::store::sql::text(&row[0]))
        .collect())
    })
}
