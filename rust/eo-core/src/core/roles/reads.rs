//! The repo reads the roles make that W7a's store had no need of, each as its TypeScript reads it:
//! `listAgents` (`agentsRepo.ts`), `stepForItem` (`pipelineVersionsRepo.ts`), `getItemType`'s
//! spec shape (`itemTypesRepo.ts`) and `listReviewVerdictsByItem` (`runEventsRepo.ts`).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::store::sql::{all, bind, boolean, bound, first, js, json_column};
use crate::core::store::{Outcome, Store, items, transitions};

use super::{field, same};

/// `toDomain` (`agentsRepo.ts`): an `agents` row as `Agent`.
fn agent_of(row: &[Sql]) -> rusqlite::Result<Value> {
    let mut agent = Map::new();
    agent.insert("id".into(), js(&row[0]));
    agent.insert("name".into(), js(&row[1]));
    agent.insert("role".into(), js(&row[2]));
    agent.insert("provider".into(), js(&row[3]));
    agent.insert("model".into(), js(&row[4]));
    agent.insert("instructions".into(), js(&row[5]));
    agent.insert("promptHash".into(), js(&row[6]));
    agent.insert("config".into(), json_column(&row[7], "agents.config")?);
    agent.insert("enabled".into(), Value::Bool(boolean(&row[8])));
    agent.insert("archivedAt".into(), js(&row[9]));
    agent.insert("deletedAt".into(), js(&row[10]));
    agent.insert("projectId".into(), js(&row[11]));
    Ok(Value::Object(agent))
}

/// `listAgents(db)`: every agent, in the table's own order (the TypeScript names none).
pub fn list_agents(store: &Store) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        all(
            connection,
            "SELECT id, name, role, provider, model, instructions, prompt_hash, config, enabled, archived_at, deleted_at, project_id FROM agents",
            &[],
        )?
        .iter()
        .map(|row| agent_of(row))
        .collect()
    })
}

/// `getItem(db, id)`.
pub fn get_item(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| items::get_item(connection, id))
}

/// `getItemType(db, typeId)?.specShape`: the type's shape as `specShapeOf` reads it, or `None`
/// (`undefined`) where the type row is gone.
pub fn spec_shape_of_type(store: &Store, type_id: Option<&Value>) -> Outcome<Option<Value>> {
    let Some(type_id) = type_id else {
        return Ok(None);
    };
    store.read(|connection| {
        first(
            connection,
            "SELECT spec_shape FROM item_types WHERE item_types.id = ?1",
            &[bind(type_id)],
        )?
        .map(|row| {
            json_column(&row[0], "item_types.spec_shape")
                .map(|shape| crate::ported::items::spec_shape_of(&shape))
        })
        .transpose()
    })
}

/// The live `pipeline_steps` columns `toStep` reads.
const STEP_COLUMNS: &str = "id, pipeline_id, position, name, type, agent_id, entry_action, instructions_summary, is_terminal, \
     plan_mode, workspace_mode, workspace_id, off_board, owner_person_id, owner_group_id, inputs, timeout_ms, \
     watch_every_minutes, watch_give_up_hours, watch_never_gives_up, results, module_version, brief";

/// `getStep(db, id)`: a live row as `PipelineStep`.
fn get_step(connection: &Connection, id: &Value) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {STEP_COLUMNS} FROM pipeline_steps WHERE pipeline_steps.id = ?1"),
        &[bind(id)],
    )?
    .map(|row| crate::core::jobs::versions::to_step(&row).map(Value::Object))
    .transpose()
}

/// `stepForItem(db, item)`: the step the item stands on as its own version defines it, the live
/// row where that version lacks it or the item is on the current version, `None` for an item on
/// no step.
pub fn step_for_item(store: &Store, item: &Value) -> Outcome<Option<Value>> {
    let step_id = match field(item, "stepId") {
        None | Some(Value::Null) => return Ok(None),
        Some(step_id) => step_id.clone(),
    };
    let pipeline = field(item, "pipelineId").map_or(Sql::Null, bind);
    let version = field(item, "pipelineVersionId").map_or(Sql::Null, bind);
    store.read(|connection| {
        if let Some((_, steps)) = transitions::bound_graph(connection, &pipeline, &version)?
            && let Some(step) = steps
                .into_iter()
                .find(|step| same(step.get("id"), Some(&step_id)))
        {
            return Ok(Some(Value::Object(step)));
        }
        get_step(connection, &step_id)
    })
}

/// `asReviewVerdict(payload)`: a `review_verdict` event's payload, read without trusting it.
fn as_review_verdict(payload: &Value) -> Option<Value> {
    let row = payload.as_object()?;
    let verdict = row.get("verdict").and_then(Value::as_str)?;
    if !matches!(verdict, "approve" | "reject" | "needs_user_input") {
        return None;
    }
    let number = |key: &str| match row.get(key) {
        Some(Value::Number(number)) => Value::Number(number.clone()),
        _ => json!(0),
    };
    Some(json!({
        "verdict": verdict,
        "blockingIssues": number("blockingIssues"),
        "declaredCriteria": number("declaredCriteria"),
        "met": number("met"),
        "notMet": number("notMet"),
        "notAssessed": number("notAssessed"),
        "notReported": number("notReported"),
        "unexamined": number("unexamined"),
    }))
}

/// `listReviewVerdictsByItem(db)`: every review verdict, grouped by item in the order each item
/// was first reviewed, oldest first within each.
pub fn list_review_verdicts_by_item(store: &Store) -> Outcome<Value> {
    store.read(|connection| {
        let rows = all(
            connection,
            "SELECT items.key, runs.item_id, run_events.payload FROM run_events \
             INNER JOIN runs ON runs.id = run_events.run_id INNER JOIN items ON items.id = runs.item_id \
             WHERE run_events.type = ?1 ORDER BY run_events.ts ASC, run_events.seq ASC",
            &[bound(REVIEW_VERDICT_EVENT)],
        )?;
        let mut grouped: Vec<(Value, Value, Vec<Value>)> = Vec::new();
        for row in rows {
            let Some(verdict) = as_review_verdict(&json_column(&row[2], "run_events.payload")?)
            else {
                continue;
            };
            let item_id = js(&row[1]);
            match grouped.iter_mut().find(|(id, _, _)| *id == item_id) {
                Some((_, _, reviews)) => reviews.push(verdict),
                None => grouped.push((item_id, js(&row[0]), vec![verdict])),
            }
        }
        Ok(Value::Array(
            grouped
                .into_iter()
                .map(|(_, key, reviews)| json!({ "item": key, "reviews": reviews }))
                .collect(),
        ))
    })
}

/// `REVIEW_VERDICT_EVENT`.
// recorded-literal: the constant REVIEW_VERDICT_EVENT from @eo/core
pub const REVIEW_VERDICT_EVENT: &str = "review_verdict";
