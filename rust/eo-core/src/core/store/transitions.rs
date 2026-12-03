//! `transitionItem` (`db/repos/transitionsRepo.ts`): the one function allowed to write
//! `items.step_id` (invariant 1). It writes the item and its `transitions` row in one transaction,
//! so both land or neither does, and announces the move once that has committed.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::ids::Ids;
use crate::ported::js;

use super::items::{enqueue_outbox, get_item, jira_gate};
use super::sql::{bind, first, js as js_value};
use super::{Fired, Outcome, Store, refuse};

/// `LOCAL_PERSON_ID` (`@eo/core`, `people.ts`). // recorded-literal: the constant LOCAL_PERSON_ID from @eo/core
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// A field of the caller's input as JavaScript reads `input.field ?? null`.
fn nullish<'a>(input: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    input.get(key).filter(|value| !value.is_null())
}

/// A value as a template literal writes it (`${value}`).
fn written(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => js::number(number.as_f64().unwrap_or(f64::NAN)).to_string(),
        Some(other) => other.to_string(),
    }
}

/// An older version's number, and its steps as its document holds them.
pub(crate) type Bound = (Sql, Vec<Map<String, Value>>);

/// `boundGraphForItem`'s steps and number: the older version's document an item is bound to,
/// where it is on one and its document parses (`None` means "the live rows answer").
pub(crate) fn bound_graph(
    connection: &Connection,
    pipeline_id: &Sql,
    version_id: &Sql,
) -> rusqlite::Result<Option<Bound>> {
    if matches!(pipeline_id, Sql::Null) || matches!(version_id, Sql::Null) {
        return Ok(None);
    }
    let Some(pipeline) = first(
        connection,
        "SELECT current_version_id FROM pipelines WHERE id = ?1",
        std::slice::from_ref(pipeline_id),
    )?
    else {
        return Ok(None);
    };
    if &pipeline[0] == version_id {
        return Ok(None);
    }
    let Some(number) = first(
        connection,
        "SELECT number FROM pipeline_versions WHERE id = ?1",
        std::slice::from_ref(version_id),
    )?
    else {
        return Ok(None);
    };
    let snapshot = crate::core::jobs::versions::stored_snapshot(connection, version_id)?;
    Ok(snapshot.map(|snapshot| (number[0].clone(), snapshot.steps)))
}

/// `assigneeOnArrival(db, step)`: who an item arriving on a step is given to. A person's step is
/// that person's, a team's nobody's until one of them takes it, and an unowned one the local
/// person's on a solo installation (one row in `people`); no say at all on any other step.
fn assignee_on_arrival(
    connection: &Connection,
    step: Option<(Value, Value, Value)>,
) -> rusqlite::Result<Option<Value>> {
    let Some((kind, owner_person_id, owner_group_id)) = step else {
        return Ok(None);
    };
    if kind != "user" {
        return Ok(None);
    }
    if !owner_person_id.is_null() {
        return Ok(Some(owner_person_id));
    }
    if !owner_group_id.is_null() {
        return Ok(Some(Value::Null));
    }
    let people: i64 = connection.query_row("SELECT count(*) FROM people", [], |row| row.get(0))?;
    Ok(Some(if people <= 1 {
        Value::String(LOCAL_PERSON_ID.into())
    } else {
        Value::Null
    }))
}

/// A snapshot step's say about who waits at it.
fn ownership(step: &Map<String, Value>) -> (Value, Value, Value) {
    let get = |key: &str| step.get(key).cloned().unwrap_or(Value::Null);
    (get("type"), get("ownerPersonId"), get("ownerGroupId"))
}

/// `transitionItem(db, input)`: the moved item, read back as `getItem` reads it.
pub fn transition_item(store: &Store, input: &Value) -> Outcome<Value> {
    let Some(input) = input.as_object() else {
        return Err(super::Thrown(
            "Cannot read properties of undefined (reading 'itemId')".into(),
        ));
    };
    let item_id = written(input.get("itemId"));
    let to_step = input.get("toStepId").cloned().unwrap_or(Value::Null);
    let mirrored = input.get("mirrored") == Some(&Value::Bool(true));
    // Whether this installation owns the item, asked once and outside the transaction.
    let ours = !store.is_replica(Some(&item_id));
    let ids = MintingIds(store.writer.as_ref());
    let (item, applied) = store.write(|transaction| {
        let Some(current) = first(
            transaction,
            "SELECT pipeline_id, step_id, pipeline_version_id FROM items WHERE id = ?1",
            &[bind(input.get("itemId").unwrap_or(&Value::Null))],
        )?
        else {
            return Err(refuse(format!("transitionItem: ticket {item_id} not found")));
        };
        let [current_pipeline, current_step, current_version] = <[Sql; 3]>::try_from(current)
            .map_err(|_| refuse("transitionItem: an item row of the wrong shape"))?;

        // A named pipeline is verified against the step, never trusted (invariant 5).
        let to_pipeline = nullish(input, "toPipelineId").cloned();
        if let Some(to_pipeline) = &to_pipeline {
            let destination = first(
                transaction,
                "SELECT pipeline_id FROM pipeline_steps WHERE id = ?1",
                &[bind(&to_step)],
            )?;
            let belongs = destination.is_some_and(|row| js_value(&row[0]) == *to_pipeline);
            if !belongs {
                return Err(refuse(format!(
                    "transitionItem: step \"{}\" does not belong to pipeline \"{}\" — refusing a move that would leave the ticket on a step its own pipeline does not have",
                    written(Some(&to_step)),
                    written(Some(to_pipeline)),
                )));
            }
        }

        // …and against the item's own version, within its own pipeline, unless the move is the
        // record's being copied here.
        let stays_on_pipeline = to_pipeline
            .as_ref()
            .is_none_or(|to_pipeline| *to_pipeline == js_value(&current_pipeline));
        if !mirrored
            && stays_on_pipeline
            && let Some((number, steps)) =
                bound_graph(transaction, &current_pipeline, &current_version)?
            && !steps.iter().any(|step| step.get("id") == Some(&to_step))
        {
            return Err(refuse(format!(
                "transitionItem: step \"{}\" is not part of v{}, which item {item_id} entered on — refusing a move that would leave it on a step its own version cannot dispatch or route out of",
                written(Some(&to_step)),
                written(Some(&js_value(&number))),
            )));
        }

        let now = store.now();
        let mut assignments: Vec<(&str, Sql)> = vec![("step_id", bind(&to_step)), ("updated_at", Sql::Integer(now))];
        if let Some(to_pipeline) = &to_pipeline {
            assignments.push(("pipeline_id", bind(to_pipeline)));
        }

        // Arriving on another pipeline is entering it: bound to a version of it that has the step.
        let arrival = match &to_pipeline {
            Some(Value::String(to_pipeline))
                if js_value(&current_pipeline) != Value::String(to_pipeline.clone()) =>
            {
                crate::core::jobs::versions::version_for_arrival(
                    transaction,
                    &ids,
                    now,
                    to_pipeline,
                    &written(Some(&to_step)),
                )?
            }
            _ => None,
        };
        if let Some(arrival) = &arrival {
            assignments.push(("pipeline_version_id", arrival.id.clone()));
        }

        // Who has it on arrival, by the version it is arriving on.
        let arrived_on = if stays_on_pipeline {
            bound_graph(transaction, &current_pipeline, &current_version)?
        } else {
            bound_graph(
                transaction,
                &to_pipeline.as_ref().map_or(Sql::Null, bind),
                &arrival.as_ref().map_or(Sql::Null, |arrival| arrival.id.clone()),
            )?
        }
        .and_then(|(_, steps)| steps.into_iter().find(|step| step.get("id") == Some(&to_step)));
        let destination = match arrived_on {
            Some(step) => Some(ownership(&step)),
            None => first(
                transaction,
                "SELECT type, owner_person_id, owner_group_id FROM pipeline_steps WHERE id = ?1",
                &[bind(&to_step)],
            )?
            .map(|row| (js_value(&row[0]), js_value(&row[1]), js_value(&row[2]))),
        };
        if let Some(assignee) = assignee_on_arrival(transaction, destination)? {
            assignments.push(("assignee_id", bind(&assignee)));
        }

        let set: Vec<String> = assignments
            .iter()
            .enumerate()
            .map(|(index, (column, _))| format!("{column} = ?{}", index + 2))
            .collect();
        let mut parameters = vec![bind(input.get("itemId").unwrap_or(&Value::Null))];
        parameters.extend(assignments.into_iter().map(|(_, value)| value));
        transaction.execute(
            &format!("UPDATE items SET {} WHERE id = ?1", set.join(", ")),
            rusqlite::params_from_iter(parameters),
        )?;

        let transition_id = match nullish(input, "id") {
            Some(id) => id.clone(),
            None => Value::String(ids.new_id()),
        };
        let field = |key: &str| nullish(input, key).cloned().unwrap_or(Value::Null);
        transaction.execute(
            "INSERT INTO transitions (id, device_id, item_id, from_step_id, to_step_id, actor, run_id, reason, result_key, from_pipeline_version_id, ts) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            rusqlite::params_from_iter([
                bind(&transition_id),
                bind(&field("deviceId")),
                bind(input.get("itemId").unwrap_or(&Value::Null)),
                current_step.clone(),
                bind(&to_step),
                bind(input.get("actor").unwrap_or(&Value::Null)),
                bind(&field("runId")),
                bind(&field("reason")),
                bind(&field("resultKey")),
                current_version.clone(),
                Sql::Integer(now),
            ]),
        )?;

        // The push and its cause commit together (J-04): a move of an item Jira mirrors, made
        // here, queues its new status.
        let moved = js_value(&current_step) != to_step;
        let (key, sync) = jira_gate(transaction, &item_id)?;
        let workspace = super::items::workspace_of(transaction, &item_id)?;
        if let (true, true, Some(workspace), true, true) = (ours, key, workspace, sync, moved) {
            enqueue_outbox(
                transaction,
                &ids.new_id(),
                now,
                &item_id,
                &workspace,
                "status",
                &json!({ "toStepId": to_step, "fromStepId": js_value(&current_step) }),
            )?;
        }

        let Some(item) = get_item(transaction, &item_id)? else {
            return Err(refuse(format!(
                "transitionItem: item {item_id} vanished mid-transition"
            )));
        };
        let applied = json!({
            "id": transition_id,
            "itemId": input.get("itemId"),
            "fromStepId": js_value(&current_step),
            "toStepId": to_step,
            "actor": input.get("actor"),
            "runId": field("runId"),
            "reason": field("reason"),
            "ts": now,
            "toPipelineId": to_pipeline,
            "resultKey": field("resultKey"),
        });
        Ok((item, applied))
    })?;

    // Said after the transaction, and only when the move was decided here (EO-324).
    if !mirrored {
        store.fire([Fired::TransitionApplied {
            transition: applied,
        }]);
    }
    Ok(item)
}

/// The writer's ids, as the version code that files a v1 mints them.
struct MintingIds<'a>(&'a crate::ported::write::Writer);

impl Ids for MintingIds<'_> {
    fn new_id(&self) -> String {
        self.0.new_id()
    }
}
