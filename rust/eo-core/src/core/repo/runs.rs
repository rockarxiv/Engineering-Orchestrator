//! `runsRepo.ts`'s reads past W7a's — an item's runs, the failed ones a retry waits out, the
//! dispatches the overlap hold reads, the parked items, the resumable directories — the inferred
//! dispatch it writes, and the record's sync readers (W7a's leftovers `runsNeedingSync` and
//! `runEventsRepo.ts`'s `listRunEventsSince`).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::runs::runs_where;
use crate::core::store::sql::{all, bind, bound, first, js, json_column, json_text};
use crate::core::store::{Outcome, Store};

use super::items::ids;
use super::{arg, nothing, text};

/// `INTERPRET_ACTION` (`packages/core/src/schemas/interpret.ts`).
const INTERPRET_ACTION: &str = "interpret";

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "listRunsForItem" => store.read(|c| {
            list_runs_for_item(c, text(args, 0), args.get(1)).map(Value::Array)
        }),
        "latestRunForItem" => store.read(|c| {
            runs_where(
                c,
                "WHERE runs.item_id = ?1 ORDER BY coalesce(runs.started_at, 0) DESC, runs.id DESC LIMIT 1",
                &[bound(text(args, 0))],
            )
            .map(|runs| super::or_undefined(runs.into_iter().next()))
        }),
        "listRunsFailedSince" => store.read(|c| {
            runs_where(
                c,
                "WHERE (runs.status = 'failed' AND runs.ended_at >= ?1) ORDER BY runs.ended_at DESC",
                &[bind(arg(args, 0))],
            )
            .map(Value::Array)
        }),
        "listDispatches" => store.read(|c| list_dispatches(c, arg(args, 0))),
        "dispatchOf" => store.read(|c| dispatch_of(c, text(args, 0))),
        "listLegacyDispatches" => store.read(|c| {
            Ok(Value::Array(
                all(
                    c,
                    "select r.id as \"id\", r.item_id as \"itemId\", r.step_id as \"stepId\", r.action as \"action\"
    from \"runs\" r
    where r.dispatch_basis = 'legacy' and r.step_id is not null",
                    &[],
                )?
                .iter()
                .map(|row| {
                    json!({
                        "id": js(&row[0]),
                        "itemId": js(&row[1]),
                        "stepId": js(&row[2]),
                        "action": js(&row[3]),
                    })
                })
                .collect(),
            ))
        }),
        "setInferredDispatch" => nothing(set_inferred_dispatch(store, text(args, 0), arg(args, 1))),
        "listAwaitingInputItemIds" => store.read(|c| {
            ids(
                c,
                "select r1.item_id as \"itemId\"
    from \"runs\" r1
    where r1.status = 'awaiting_input'
      and not exists (
        select 1 from \"runs\" r2
        where r2.item_id = r1.item_id
          and r2.action <> ?1
          and (r2.started_at > r1.started_at or (r2.started_at = r1.started_at and r2.id > r1.id))
      )",
                &[bound(INTERPRET_ACTION)],
            )
            .map(|ids| json!({ "$set": ids }))
        }),
        "resumableRunCwds" => store.read(|c| {
            Ok(Value::Array(
                all(
                    c,
                    "SELECT cwd FROM runs WHERE runs.status IN ('queued', 'running', 'awaiting_input')",
                    &[],
                )?
                .iter()
                .filter(|row| matches!(&row[0], Sql::Text(cwd) if !cwd.is_empty()))
                .map(|row| js(&row[0]))
                .collect(),
            ))
        }),
        "runsNeedingSync" => store.read(|c| runs_needing_sync(c, args.first())),
        "listRunEventsSince" => {
            store.read(|c| list_run_events_since(c, arg(args, 0), arg(args, 1), args.get(2)))
        }
        _ => return None,
    })
}

/// `listRunsForItem(db, itemId, newest?)`: every run of the item, oldest id first, or only the
/// newest few.
pub fn list_runs_for_item(
    connection: &Connection,
    item_id: &str,
    newest: Option<&Value>,
) -> rusqlite::Result<Vec<Value>> {
    match newest {
        Some(limit) if !limit.is_null() && !crate::core::unported::is_undefined(limit) => {
            let mut runs = runs_where(
                connection,
                "WHERE runs.item_id = ?1 ORDER BY runs.id DESC LIMIT ?2",
                &[bound(item_id), bind(limit)],
            )?;
            runs.reverse();
            Ok(runs)
        }
        _ => runs_where(
            connection,
            "WHERE runs.item_id = ?1 ORDER BY runs.id ASC",
            &[bound(item_id)],
        ),
    }
}

/// `placesFrom(stored)`: a list of bucket names, or `null` for anything else.
fn places_from(stored: &Sql) -> Value {
    let Sql::Text(text) = stored else {
        return Value::Null;
    };
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(places)) if places.iter().all(Value::is_string) => Value::Array(places),
        _ => Value::Null,
    }
}

/// `listDispatches(db, itemIds)`: the runs that may be each item's dispatches, by item (EO-912).
pub fn list_dispatches(connection: &Connection, item_ids: &Value) -> rusqlite::Result<Value> {
    let item_ids = item_ids.as_array().cloned().unwrap_or_default();
    if item_ids.is_empty() {
        return Ok(json!({ "$map": [] }));
    }
    let rows = all(
        connection,
        "select distinct r.item_id as \"itemId\", r.step_id as \"stepId\", r.action as \"action\", r.dispatched_in as \"dispatchedIn\", r.dispatch_basis as \"basis\"
    from \"runs\" r
    where r.item_id in (select value from json_each(?1))
      and r.step_id is not null
      and r.dry_run = 0
      and not (r.status = 'awaiting_input' and r.thread_id is null)
      and (r.agent_id is null or r.thread_id is not null or r.status in ('queued', 'running'))",
        &[bound(&crate::ported::agents_writes::js_stringify(&Value::Array(
            item_ids,
        )))],
    )?;
    let mut found: Vec<(Value, Vec<Value>)> = Vec::new();
    for row in rows {
        let dispatch = json!({
            "stepId": js(&row[1]),
            "action": js(&row[2]),
            "dispatchedIn": places_from(&row[3]),
            "basis": js(&row[4]),
        });
        let item = js(&row[0]);
        match found.iter_mut().find(|(seen, _)| *seen == item) {
            Some((_, dispatches)) => dispatches.push(dispatch),
            None => found.push((item, vec![dispatch])),
        }
    }
    Ok(json!({
        "$map": found
            .into_iter()
            .map(|(item, dispatches)| json!([item, dispatches]))
            .collect::<Vec<_>>()
    }))
}

/// `dispatchOf(db, runId)`: where a run says it was dispatched, and on what.
pub fn dispatch_of(connection: &Connection, run_id: &str) -> rusqlite::Result<Value> {
    let row = first(
        connection,
        "SELECT dispatched_in, dispatch_basis FROM runs WHERE runs.id = ?1",
        &[bound(run_id)],
    )?;
    Ok(match row {
        Some(row) => json!({
            "dispatchedIn": json_column(&row[0], "runs.dispatched_in")?,
            "dispatchBasis": js(&row[1]),
        }),
        None => json!({ "dispatchedIn": null, "dispatchBasis": null }),
    })
}

/// `setInferredDispatch(db, runId, dispatchedIn)`: what a run from before the stamp was read as,
/// `inferred` from then on (EO-912).
pub fn set_inferred_dispatch(store: &Store, run_id: &str, dispatched_in: &Value) -> Outcome<()> {
    store.write(|connection| {
        connection.execute(
            "UPDATE runs SET dispatched_in = ?1, dispatch_basis = 'inferred' WHERE runs.id = ?2",
            rusqlite::params![json_text(dispatched_in), run_id],
        )?;
        Ok(())
    })
}

/// `runsNeedingSync(db, limit = 20)`: the runs this device has not finished handing to the
/// record, oldest first, each with its bookmark (EO-324, EO-325).
pub fn runs_needing_sync(
    connection: &Connection,
    limit: Option<&Value>,
) -> rusqlite::Result<Value> {
    let limit = match limit {
        Some(limit) if !limit.is_null() && !crate::core::unported::is_undefined(limit) => {
            bind(limit)
        }
        _ => Sql::Integer(20),
    };
    let tail = "INNER JOIN items ON items.id = runs.item_id \
         WHERE ((runs.synced_status is null or runs.synced_status <> runs.status \
           or runs.synced_seq < coalesce((select max(seq) from run_events where run_id = runs.id), -1)) \
          and (items.project_id is null \
               or exists (select 1 from projects p where p.id = items.project_id and p.managed_at is not null))) \
         ORDER BY runs.id ASC LIMIT ?1";
    let runs = runs_where(connection, tail, std::slice::from_ref(&limit))?;
    let bookmarks = all(
        connection,
        &format!("SELECT runs.synced_seq, runs.synced_status FROM runs {tail}"),
        &[limit],
    )?;
    Ok(Value::Array(
        runs.into_iter()
            .zip(bookmarks)
            .map(|(run, bookmark)| {
                json!({ "run": run, "syncedSeq": js(&bookmark[0]), "syncedStatus": js(&bookmark[1]) })
            })
            .collect(),
    ))
}

/// `listRunEventsSince(db, cursor, limit, within?)`: the run events after a keyset cursor
/// `(position, runId, seq)`, the position being when the event arrived here or else when it was
/// written; one project's where `within` names it (EO-325).
pub fn list_run_events_since(
    connection: &Connection,
    cursor: &Value,
    limit: &Value,
    within: Option<&Value>,
) -> rusqlite::Result<Value> {
    let mut parameters = vec![
        cursor.get("ts").map_or(Sql::Null, bind),
        cursor.get("runId").map_or(Sql::Null, bind),
        cursor.get("seq").map_or(Sql::Null, bind),
        bind(limit),
    ];
    let scope = match within {
        Some(Value::String(project)) => {
            parameters.push(bound(project));
            " and run_events.run_id in (select runs.id from runs where runs.item_id in \
             (select items.id from items where items.project_id = ?5))"
        }
        _ => "",
    };
    Ok(Value::Array(
        all(
            connection,
            &format!(
                "SELECT run_events.run_id, run_events.device_id, run_events.seq, run_events.ts, \
                 coalesce(run_events.arrival, run_events.ts), run_events.type, run_events.payload FROM run_events \
                 WHERE ((coalesce(run_events.arrival, run_events.ts) > ?1 \
                   or (coalesce(run_events.arrival, run_events.ts) = ?1 \
                       and (run_events.run_id > ?2 or (run_events.run_id = ?2 and run_events.seq > ?3)))){scope}) \
                 ORDER BY coalesce(run_events.arrival, run_events.ts) ASC, run_events.run_id ASC, run_events.seq ASC LIMIT ?4"
            ),
            &parameters,
        )?
        .iter()
        .map(|row| {
            Ok(json!({
                "runId": js(&row[0]),
                "deviceId": js(&row[1]),
                "seq": js(&row[2]),
                "ts": js(&row[3]),
                "position": js(&row[4]),
                "type": js(&row[5]),
                "payload": json_column(&row[6], "run_events.payload")?,
            }))
        })
        .collect::<rusqlite::Result<Vec<_>>>()?,
    ))
}
