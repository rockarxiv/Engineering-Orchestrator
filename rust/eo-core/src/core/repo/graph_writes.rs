//! The plain graph writes of `pipelineStepsRepo.ts` (rust/W8.md LD-2): one step, one route, a
//! pipeline's entry step and a human step's owner, each written as the TypeScript writes it and
//! nothing more. No version is filed and nothing is judged: a caller that wants the graph's shape
//! held to the validator publishes the whole graph (`replacePipelineGraph`,
//! [`crate::core::boot::templates::graph`]) instead.
//!
//! Each runs on the connection of the write it is part of, as the TypeScript's run on the caller's
//! `db`; the caller mints the row's id (`uuidv7()`) and reads the clock (`Date.now()`), so a
//! writer's [`crate::core::ids::Ids`] names it.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::store::sql::{bind, json_text};

type R<T> = rusqlite::Result<T>;

/// `DEFAULT_WORKSPACE_MODE`.
const DEFAULT_WORKSPACE_MODE: &str = "isolated";

/// `input.<key> ?? fallback`: missing and `null` both fall back.
fn or<'v>(fields: &'v Map<String, Value>, key: &str, fallback: &'v Value) -> &'v Value {
    match fields.get(key) {
        None | Some(Value::Null) => fallback,
        Some(value) => value,
    }
}

/// A `{ mode: "boolean" }` column: `input.<key> ?? false`.
fn flag(fields: &Map<String, Value>, key: &str) -> Sql {
    Sql::Integer(i64::from(fields.get(key) == Some(&Value::Bool(true))))
}

/// `createStep(db, input)` with `id` minted by the caller where `input.id` names none: every
/// field the input leaves out at `createStep`'s default.
pub fn create_step(connection: &Connection, id: &str, input: &Map<String, Value>) -> R<String> {
    let null = Value::Null;
    let id = match input.get("id") {
        Some(Value::String(named)) => named.clone(),
        _ => id.to_owned(),
    };
    let agent = Value::from("agent");
    let mode = Value::from(DEFAULT_WORKSPACE_MODE);
    let empty = json!({});
    let none = json!([]);
    let watch = or(input, "watch", &null);
    let watch_field = |key: &str| watch.get(key).map_or(Sql::Null, bind);
    let module_version = crate::core::boot::templates::graph::step_module_version(connection, &{
        let mut step = input.clone();
        step.insert("type".into(), or(input, "type", &agent).clone());
        step
    })?;
    connection.execute(
        "INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, \
         instructions_summary, is_terminal, plan_mode, workspace_mode, workspace_id, off_board, inputs, \
         timeout_ms, watch_every_minutes, watch_give_up_hours, watch_never_gives_up, owner_person_id, \
         results, brief, module_version) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, \
         ?20, ?21, ?22)",
        rusqlite::params_from_iter([
            Sql::Text(id.clone()),
            bind(or(input, "pipelineId", &null)),
            bind(or(input, "position", &null)),
            bind(or(input, "name", &null)),
            bind(or(input, "type", &agent)),
            bind(or(input, "agentId", &null)),
            bind(or(input, "entryAction", &null)),
            bind(or(input, "instructionsSummary", &null)),
            flag(input, "isTerminal"),
            flag(input, "planMode"),
            bind(or(input, "workspaceMode", &mode)),
            bind(or(input, "workspaceId", &null)),
            flag(input, "offBoard"),
            json_text(or(input, "inputs", &empty)),
            bind(or(input, "timeoutMs", &null)),
            watch_field("everyMinutes"),
            watch_field("giveUpAfterHours"),
            Sql::Integer(i64::from(
                watch.get("neverGivesUp") == Some(&Value::Bool(true)),
            )),
            bind(or(input, "ownerPersonId", &null)),
            json_text(or(input, "results", &none)),
            match or(input, "brief", &null) {
                Value::Null => Sql::Null,
                brief => json_text(brief),
            },
            bind(&module_version),
        ]),
    )?;
    Ok(id)
}

/// `createRoute(db, input)`, its id minted by the caller.
pub fn create_route(connection: &Connection, id: &str, input: &Map<String, Value>) -> R<()> {
    let null = Value::Null;
    let info = Value::from("info");
    let zero = Value::from(0);
    connection.execute(
        "INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        rusqlite::params_from_iter([
            Sql::Text(id.to_owned()),
            bind(or(input, "pipelineId", &null)),
            bind(or(input, "fromStepId", &null)),
            bind(or(input, "resultKey", &null)),
            bind(or(input, "label", &null)),
            bind(or(input, "tone", &info)),
            bind(or(input, "target", &null)),
            bind(or(input, "position", &zero)),
            bind(or(input, "traversalLimit", &null)),
        ]),
    )?;
    Ok(())
}

/// `setEntryStep(db, pipelineId, entryStepId)`: where work enters, and `updated_at` at `now`.
pub fn set_entry_step(
    connection: &Connection,
    pipeline_id: &str,
    entry_step_id: Option<&str>,
    now: i64,
) -> R<()> {
    connection.execute(
        "UPDATE pipelines SET entry_step_id = ?2, updated_at = ?3 WHERE pipelines.id = ?1",
        rusqlite::params![pipeline_id, entry_step_id, now],
    )?;
    Ok(())
}

/// `setStepOwner(db, id, { personId, groupId })`: both columns, always (EO-323). The caller checks
/// that the person and the group exist.
pub fn set_step_owner(
    connection: &Connection,
    step_id: &str,
    person_id: Option<&str>,
    group_id: Option<&str>,
) -> R<()> {
    connection.execute(
        "UPDATE pipeline_steps SET owner_person_id = ?2, owner_group_id = ?3 WHERE pipeline_steps.id = ?1",
        rusqlite::params![step_id, person_id, group_id],
    )?;
    Ok(())
}
