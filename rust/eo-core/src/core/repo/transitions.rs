//! `transitionsRepo.ts`'s reads: an item's moves, who made its last one and whether one is
//! recorded (W7a's leftovers `lastMover` and `hasTransition`), the moves a traversal limit counts,
//! when items arrived where they stand, and the gates their dependencies reached.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::store::sql::{all, bind, bound, first, js, marks};
use crate::core::store::{Outcome, Store};

use super::{arg, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "listTransitionsForItem" => {
            store.read(|c| list_transitions_for_item(c, text(args, 0)).map(Value::Array))
        }
        "lastMover" => store.read(|c| last_mover(c, text(args, 0))),
        "hasTransition" => store.read(|c| has_transition(c, text(args, 0)).map(Value::Bool)),
        "latestResultArrivals" => store.read(|c| latest_result_arrivals(c).map(Value::Array)),
        "lastHumanCommentAt" => store.read(|c| last_human_comment_at(c, text(args, 0))),
        "listRouteTraversals" => store.read(|c| {
            list_route_traversals(c, text(args, 0), text(args, 1), text(args, 2), arg(args, 3))
                .map(Value::Array)
        }),
        "stepEntryTransitionIds" => {
            store.read(|c| step_entry_transition_ids(c, strings(arg(args, 0))).map(as_map))
        }
        "stepEntryTimes" => store.read(|c| step_entry_times(c, strings(arg(args, 0))).map(as_map)),
        "gateArrivals" => store.read(|c| gate_arrivals(c, arg(args, 0))),
        _ => return None,
    })
}

/// A list of strings handed over, as a `readonly string[]`.
fn strings(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

/// A `Map`, as the recorder writes one.
fn as_map(entries: Vec<(Value, Value)>) -> Value {
    json!({ "$map": entries.into_iter().map(|(key, value)| json!([key, value])).collect::<Vec<_>>() })
}

/// `new Map(rows)`: a later entry for a key replaces the earlier one where it stands.
fn mapped(rows: Vec<(Value, Value)>) -> Vec<(Value, Value)> {
    let mut entries: Vec<(Value, Value)> = Vec::new();
    for (key, value) in rows {
        match entries.iter_mut().find(|(seen, _)| *seen == key) {
            Some(entry) => entry.1 = value,
            None => entries.push((key, value)),
        }
    }
    entries
}

/// `toDomain` (`transitionsRepo.ts`).
fn transition_of(row: &[Sql]) -> Value {
    let mut transition = Map::new();
    for (index, key) in [
        "id",
        "itemId",
        "fromStepId",
        "toStepId",
        "actor",
        "runId",
        "reason",
        "ts",
    ]
    .into_iter()
    .enumerate()
    {
        transition.insert(key.into(), js(&row[index]));
    }
    Value::Object(transition)
}

/// `listTransitionsForItem(db, itemId)`: oldest first, ties broken by id.
pub fn list_transitions_for_item(
    connection: &Connection,
    item_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        "SELECT id, item_id, from_step_id, to_step_id, actor, run_id, reason, ts FROM transitions \
         WHERE transitions.item_id = ?1 ORDER BY transitions.ts ASC, transitions.id ASC",
        &[bound(item_id)],
    )?
    .iter()
    .map(|row| transition_of(row))
    .collect())
}

/// `lastMover(db, itemId)`: who made the item's latest move and on which device, or `null`.
pub fn last_mover(connection: &Connection, item_id: &str) -> rusqlite::Result<Value> {
    Ok(first(
        connection,
        "SELECT actor, device_id FROM transitions WHERE transitions.item_id = ?1 \
         ORDER BY transitions.ts DESC, transitions.id DESC LIMIT 1",
        &[bound(item_id)],
    )?
    .map_or(
        Value::Null,
        |row| json!({ "actor": js(&row[0]), "deviceId": js(&row[1]) }),
    ))
}

/// `hasTransition(db, id)`: whether this move is already recorded here (EO-324).
pub fn has_transition(connection: &Connection, id: &str) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        "SELECT id FROM transitions WHERE transitions.id = ?1",
        &[bound(id)],
    )?
    .is_some())
}

/// `latestResultArrivals(db)`: each unarchived item's newest move, where it arrived on a result at
/// the step the item stands on (EO-921).
pub fn latest_result_arrivals(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        "select t.item_id as \"itemId\", t.from_step_id as \"fromStepId\", t.result_key as \"resultKey\",
      t.from_pipeline_version_id as \"fromPipelineVersionId\", t.ts as \"ts\"
    from \"items\" i
    join \"transitions\" t on t.id = (
      select t2.id from \"transitions\" t2 where t2.item_id = i.id order by t2.ts desc, t2.id desc limit 1
    )
    where i.archived_at is null
      and t.result_key is not null
      and t.from_step_id is not null
      and t.to_step_id = i.step_id",
        &[],
    )?
    .iter()
    .map(|row| {
        json!({
            "itemId": js(&row[0]),
            "fromStepId": js(&row[1]),
            "resultKey": js(&row[2]),
            "fromPipelineVersionId": js(&row[3]),
            "ts": js(&row[4]),
        })
    })
    .collect())
}

/// `lastHumanCommentAt(db, itemId)`: when a person last commented, or `null`.
pub fn last_human_comment_at(connection: &Connection, item_id: &str) -> rusqlite::Result<Value> {
    Ok(first(
        connection,
        "select max(\"comments\".\"created_at\") as \"at\" from \"comments\"
    where \"comments\".\"item_id\" = ?1 and \"comments\".\"author_type\" = 'human'",
        &[bound(item_id)],
    )?
    .map_or(Value::Null, |row| js(&row[0])))
}

/// `listRouteTraversals(db, itemId, fromStepId, resultKey, after)`: the item's moves along one
/// route after `after` (all of them for `null`), oldest first.
pub fn list_route_traversals(
    connection: &Connection,
    item_id: &str,
    from_step_id: &str,
    result_key: &str,
    after: &Value,
) -> rusqlite::Result<Vec<Value>> {
    let mut parameters = vec![bound(item_id), bound(from_step_id), bound(result_key)];
    let mut condition = String::new();
    if !after.is_null() {
        condition.push_str(" AND transitions.ts > ?4");
        parameters.push(bind(after));
    }
    Ok(all(
        connection,
        &format!(
            "SELECT id, run_id, ts FROM transitions WHERE (transitions.item_id = ?1 AND transitions.from_step_id = ?2 \
             AND transitions.result_key = ?3{condition}) ORDER BY transitions.ts ASC, transitions.id ASC"
        ),
        &parameters,
    )?
    .iter()
    .map(|row| json!({ "id": js(&row[0]), "runId": js(&row[1]), "ts": js(&row[2]) }))
    .collect())
}

/// `stepEntryTransitionIds(db, itemIds)`: the latest move onto the step each item stands on.
pub fn step_entry_transition_ids(
    connection: &Connection,
    item_ids: Vec<Value>,
) -> rusqlite::Result<Vec<(Value, Value)>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    let parameters: Vec<Sql> = item_ids.iter().map(bind).collect();
    let rows = all(
        connection,
        &format!(
            "SELECT transitions.item_id, transitions.id FROM transitions INNER JOIN items \
             ON (items.id = transitions.item_id AND items.step_id = transitions.to_step_id) \
             WHERE transitions.item_id IN {} ORDER BY transitions.ts ASC, transitions.id ASC",
            marks(1, parameters.len())
        ),
        &parameters,
    )?;
    Ok(mapped(
        rows.iter().map(|row| (js(&row[0]), js(&row[1]))).collect(),
    ))
}

/// `stepEntryTimes(db, itemIds)`: when each item last arrived on the step it stands on.
pub fn step_entry_times(
    connection: &Connection,
    item_ids: Vec<Value>,
) -> rusqlite::Result<Vec<(Value, Value)>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    let parameters: Vec<Sql> = item_ids.iter().map(bind).collect();
    let rows = all(
        connection,
        &format!(
            "SELECT transitions.item_id, max(transitions.ts) FROM transitions INNER JOIN items \
             ON (items.id = transitions.item_id AND items.step_id = transitions.to_step_id) \
             WHERE transitions.item_id IN {} GROUP BY transitions.item_id",
            marks(1, parameters.len())
        ),
        &parameters,
    )?;
    Ok(mapped(
        rows.iter().map(|row| (js(&row[0]), js(&row[1]))).collect(),
    ))
}

/// `gateArrivals(db, edges)`: for every `reached` edge, whether its dependency has ever stood on
/// the step it waits for — a move onto it or out of it, or standing there now (EO-776).
pub fn gate_arrivals(connection: &Connection, edges: &Value) -> rusqlite::Result<Value> {
    // The gates, by dependency, each a set of steps, in the order first named.
    let mut gates: Vec<(Value, Vec<Value>)> = Vec::new();
    for edge in edges.as_array().map(Vec::as_slice).unwrap_or_default() {
        let step = edge.get("waitStepId").cloned().unwrap_or(Value::Null);
        if edge.get("wait") != Some(&json!("reached")) || step.is_null() {
            continue;
        }
        let dependency = edge.get("dependsOnId").cloned().unwrap_or(Value::Null);
        match gates.iter_mut().find(|(seen, _)| *seen == dependency) {
            Some((_, steps)) => {
                if !steps.contains(&step) {
                    steps.push(step);
                }
            }
            None => gates.push((dependency, vec![step])),
        }
    }
    let mut arrivals: Vec<(Value, Vec<Value>)> = Vec::new();
    if gates.is_empty() {
        return Ok(json!({ "$map": [] }));
    }
    let mut note = |item: Value, step: Value| {
        if step.is_null()
            || !gates
                .iter()
                .any(|(seen, steps)| *seen == item && steps.contains(&step))
        {
            return;
        }
        match arrivals.iter_mut().find(|(seen, _)| *seen == item) {
            Some((_, seen)) => {
                if !seen.contains(&step) {
                    seen.push(step);
                }
            }
            None => arrivals.push((item, vec![step])),
        }
    };
    let dependencies: Vec<Sql> = gates.iter().map(|(id, _)| bind(id)).collect();
    let mut steps: Vec<Value> = Vec::new();
    for (_, gated) in &gates {
        for step in gated {
            if !steps.contains(step) {
                steps.push(step.clone());
            }
        }
    }
    let step_parameters: Vec<Sql> = steps.iter().map(bind).collect();
    let mut parameters = dependencies.clone();
    parameters.extend(step_parameters.iter().cloned());
    parameters.extend(step_parameters.iter().cloned());
    let d = dependencies.len();
    let s = step_parameters.len();
    for row in all(
        connection,
        &format!(
            "SELECT item_id, to_step_id, from_step_id FROM transitions WHERE (transitions.item_id IN {} \
             AND (transitions.to_step_id IN {} OR transitions.from_step_id IN {}))",
            marks(1, d),
            marks(1 + d, s),
            marks(1 + d + s, s)
        ),
        &parameters,
    )? {
        note(js(&row[0]), js(&row[1]));
        note(js(&row[0]), js(&row[2]));
    }
    for row in all(
        connection,
        &format!(
            "SELECT id, step_id FROM items WHERE items.id IN {}",
            marks(1, d)
        ),
        &dependencies,
    )? {
        note(js(&row[0]), js(&row[1]));
    }
    Ok(json!({
        "$map": arrivals
            .into_iter()
            .map(|(item, steps)| json!([item, { "$set": steps }]))
            .collect::<Vec<_>>()
    }))
}
