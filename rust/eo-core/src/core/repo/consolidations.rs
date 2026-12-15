//! `memoryConsolidationsRepo.ts` (EO-480): the one module that writes `memory_consolidations`, and
//! the only one that retires entries as `consolidated` — what the memory consolidator
//! (`supervisor/consolidator.rs`, rust/W7D.md S10c) reads its schedule from and applies its answers
//! through. Nothing here deletes: a consolidation retires what it replaced and writes what it
//! returned. Beside it, `similarMemoryNeighbours` (`memorySearchRepo.ts`): the entries most like
//! each, asked of the full-text index, which batches are grouped by.
//!
//! `restoreConsolidation` is the channels' (`ported::knowledge_writes`), not the consolidator's,
//! and is not here; `listConsolidations` is, but answered by name from `record::answers`, for the
//! remote record's fallback when the record cannot be asked (W8 C1; held to the TypeScript by
//! `ported-device-record.json`).
//!
//! Held to the TypeScript by `apps/shell/tests/ported/memory_consolidations_repo.rs`, replaying
//! `ported-memory-consolidations-repo.json`; [`answer`] is that replay's door, named as the
//! TypeScript functions are, and the consolidator's for the names W7c's skill proposals ask
//! (`getConsolidation`).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::sql::{all, bind, bound, first, js, json_column, json_text};
use crate::core::store::{Outcome, Store, refuse};

use super::memories::{add_memory, get_memory, memory_entry_project_id, retire_memory};
use super::{arg, nothing, or_undefined, text};

/// The names [`answer`] answers, each named as the TypeScript function it ports.
pub const PORTED: &[&str] = &[
    "getConsolidation",
    "startConsolidation",
    "addConsolidationSlotTime",
    "consolidationSlotTime",
    "markConsolidationStuckNoticed",
    "failConsolidation",
    "appendConsolidationNote",
    "recordSkippedConsolidation",
    "skipConsolidation",
    "closeAbandonedConsolidations",
    "consolidationState",
    "consolidationWatermark",
    "markConsolidationRunComplete",
    "entriesNewSinceConsolidated",
    "lastRestoredAt",
    "scopeTallies",
    "runsDeliveredFromScopeSince",
    "applyConsolidation",
    "similarMemoryNeighbours",
];

/// `MEMORY_DELIVERED_EVENT`.
const MEMORY_DELIVERED_EVENT: &str = "memory_delivered";
/// `NEIGHBOUR_QUERY_CHARS`: how much of an entry's body its neighbours are looked up by.
const NEIGHBOUR_QUERY_CHARS: usize = 600;

fn at(args: &[Value], index: usize) -> Option<i64> {
    arg(args, index).as_f64().map(|at| at as i64)
}

/// `function(...args)` on `store`, where it is one of [`PORTED`]; `None` otherwise.
pub fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    let input = arg(args, 0);
    Some(match function {
        "getConsolidation" => store.read(|c| get_consolidation(c, text(args, 0)).map(or_undefined)),
        "startConsolidation" => {
            let id = input["id"]
                .as_str()
                .map_or_else(|| store.new_id(), str::to_owned);
            store.write(|c| {
                start_consolidation(
                    c,
                    &input["scope"],
                    input["trigger"].as_str().unwrap_or_default(),
                    input["now"].as_f64().unwrap_or(0.0) as i64,
                    &id,
                )
            })
        }
        "addConsolidationSlotTime" => {
            let ms = arg(args, 1).as_f64().unwrap_or(f64::NAN);
            nothing(store.write(|c| add_consolidation_slot_time(c, text(args, 0), ms)))
        }
        "consolidationSlotTime" => store.read(|c| {
            consolidation_slot_time(c, text(args, 0)).map(|ms| ms.map_or(Value::Null, Value::from))
        }),
        "markConsolidationStuckNoticed" => nothing(store.write(|c| {
            mark_consolidation_stuck_noticed(c, text(args, 0), at(args, 1).unwrap_or(0))
        })),
        "failConsolidation" => {
            let fail = arg(args, 1);
            nothing(store.write(|c| {
                fail_consolidation(
                    c,
                    text(args, 0),
                    fail["reason"].as_str().unwrap_or_default(),
                    fail["note"].as_str().unwrap_or_default(),
                    fail["now"].as_f64().unwrap_or(0.0) as i64,
                )
            }))
        }
        "appendConsolidationNote" => {
            nothing(store.write(|c| append_consolidation_note(c, text(args, 0), text(args, 1))))
        }
        "recordSkippedConsolidation" => {
            let id = store.new_id();
            store.write(|c| {
                record_skipped_consolidation(
                    c,
                    &input["scope"],
                    input["trigger"].as_str().unwrap_or_default(),
                    input["note"].as_str().unwrap_or_default(),
                    input["now"].as_f64().unwrap_or(0.0) as i64,
                    &id,
                )
            })
        }
        "skipConsolidation" => {
            let skip = arg(args, 1);
            nothing(store.write(|c| {
                skip_consolidation(
                    c,
                    text(args, 0),
                    skip["note"].as_str().unwrap_or_default(),
                    skip["now"].as_f64().unwrap_or(0.0) as i64,
                )
            }))
        }
        "closeAbandonedConsolidations" => store
            .write(|c| close_abandoned_consolidations(c, at(args, 0).unwrap_or(0)))
            .map(Value::from),
        "consolidationState" => store.read(|c| consolidation_state(c, input)),
        "consolidationWatermark" => store.read(|c| {
            consolidation_watermark(c, input).map(|at| at.map_or(Value::Null, Value::from))
        }),
        "markConsolidationRunComplete" => {
            nothing(store.write(|c| mark_consolidation_run_complete(c, text(args, 0))))
        }
        "entriesNewSinceConsolidated" => store.read(|c| {
            entries_new_since_consolidated(c, input)
                .map(|ids| Value::Array(ids.into_iter().map(Value::String).collect()))
        }),
        "lastRestoredAt" => store.read(|c| {
            last_restored_at(c, input, text(args, 1)).map(|at| at.map_or(Value::Null, Value::from))
        }),
        "scopeTallies" => store.read(scope_tallies).map(Value::Array),
        "runsDeliveredFromScopeSince" => store
            .read(|c| runs_delivered_from_scope_since(c, input, &arg(args, 1).clone()))
            .map(Value::from),
        "applyConsolidation" => apply_consolidation(store, input),
        "similarMemoryNeighbours" => {
            let limit = args
                .get(1)
                .filter(|limit| !crate::core::unported::is_undefined(limit))
                .and_then(Value::as_u64)
                .unwrap_or(8) as usize;
            let among = args
                .get(2)
                .filter(|among| !crate::core::unported::is_undefined(among))
                .unwrap_or(input)
                .clone();
            store.read(|c| {
                similar_memory_neighbours(c, items(input), limit, items(&among)).map(|found| {
                    json!({ "$map": found.into_iter().map(|(id, ids)| json!([id, ids])).collect::<Vec<_>>() })
                })
            })
        }
        _ => return None,
    })
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

const COLUMNS: &str = "id, scope_kind, scope_id, \"trigger\", status, started_at, finished_at, restored_at, retired_ids, written_ids, note";

/// `toView(row)`: a `MemoryConsolidationView`.
fn view_of(row: &[Sql]) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": js(&row[0]),
        "scope": { "kind": js(&row[1]), "id": js(&row[2]) },
        "trigger": js(&row[3]),
        "status": js(&row[4]),
        "startedAt": js(&row[5]),
        "finishedAt": js(&row[6]),
        "restoredAt": js(&row[7]),
        "retiredIds": json_column(&row[8], "memory_consolidations.retired_ids")?,
        "writtenIds": json_column(&row[9], "memory_consolidations.written_ids")?,
        "note": js(&row[10]),
    }))
}

/// `listConsolidations(db, scope, page)`: a scope's consolidations, newest first — every one of
/// them, or a page: at most `limit`, strictly older than `before` (EO-545).
pub fn list_consolidations(
    connection: &Connection,
    scope: &Value,
    page: &Value,
) -> rusqlite::Result<Vec<Value>> {
    let [kind, id] = scope_of(scope);
    let mut parameters = vec![kind, id];
    let mut statement = format!(
        "SELECT {COLUMNS} FROM memory_consolidations \
         WHERE (memory_consolidations.scope_kind = ?1 AND memory_consolidations.scope_id = ?2)"
    );
    let before = page
        .get("before")
        .filter(|before| !crate::core::unported::is_undefined(before));
    if let Some(before) = before {
        statement.push_str(
            " AND (memory_consolidations.started_at < ?3 OR (memory_consolidations.started_at = ?3 \
             AND memory_consolidations.id < ?4))",
        );
        parameters.push(bind(&before["startedAt"]));
        parameters.push(bind(&before["id"]));
    }
    statement
        .push_str(" ORDER BY memory_consolidations.started_at DESC, memory_consolidations.id DESC");
    if let Some(limit) = page.get("limit").and_then(Value::as_i64) {
        statement.push_str(&format!(" LIMIT {limit}"));
    }
    all(connection, &statement, &parameters)?
        .iter()
        .map(|row| view_of(row))
        .collect()
}

/// `getConsolidation(db, id)`.
pub fn get_consolidation(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {COLUMNS} FROM memory_consolidations WHERE memory_consolidations.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| view_of(&row))
    .transpose()
}

fn scope_of(scope: &Value) -> [Sql; 2] {
    [bind(&scope["kind"]), bind(&scope["id"])]
}

/// `startConsolidation(db, { scope, trigger, now, id })`: its row, `running`.
pub fn start_consolidation(
    connection: &Connection,
    scope: &Value,
    trigger: &str,
    now: i64,
    id: &str,
) -> rusqlite::Result<Value> {
    let [kind, scope_id] = scope_of(scope);
    connection.execute(
        "INSERT INTO memory_consolidations (id, scope_kind, scope_id, \"trigger\", status, started_at, finished_at, restored_at, \
         retired_ids, written_ids, failure_reason, note, caps_entries, caps_chars, completes_run, slot_held_ms, stuck_noticed_at) \
         VALUES (?1, ?2, ?3, ?4, 'running', ?5, NULL, NULL, '[]', '[]', NULL, NULL, NULL, NULL, NULL, 0, NULL)",
        rusqlite::params_from_iter([bound(id), kind, scope_id, bound(trigger), Sql::Integer(now)]),
    )?;
    Ok(json!({
        "id": id,
        "scope": { "kind": scope["kind"], "id": scope["id"] },
        "trigger": trigger,
        "status": "running",
        "startedAt": now,
        "finishedAt": null,
        "restoredAt": null,
        "retiredIds": [],
        "writtenIds": [],
        "note": null,
    }))
}

/// `addConsolidationSlotTime(db, id, ms)`: the time one of its side calls held a global slot.
pub fn add_consolidation_slot_time(
    connection: &Connection,
    id: &str,
    ms: f64,
) -> rusqlite::Result<()> {
    if ms.is_nan() || ms <= 0.0 {
        return Ok(());
    }
    connection.execute(
        "UPDATE memory_consolidations SET slot_held_ms = coalesce(memory_consolidations.slot_held_ms, 0) + ?1 WHERE memory_consolidations.id = ?2",
        rusqlite::params![crate::ported::js::math_round(ms) as i64, id],
    )?;
    Ok(())
}

/// `consolidationSlotTime(db, id)`.
pub fn consolidation_slot_time(connection: &Connection, id: &str) -> rusqlite::Result<Option<i64>> {
    Ok(first(
        connection,
        "SELECT slot_held_ms FROM memory_consolidations WHERE memory_consolidations.id = ?1",
        &[bound(id)],
    )?
    .and_then(|row| match row[0] {
        Sql::Integer(ms) => Some(ms),
        _ => None,
    }))
}

/// `markConsolidationStuckNoticed(db, id, now)`.
pub fn mark_consolidation_stuck_noticed(
    connection: &Connection,
    id: &str,
    now: i64,
) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE memory_consolidations SET stuck_noticed_at = ?1 WHERE memory_consolidations.id = ?2",
        rusqlite::params![now, id],
    )?;
    Ok(())
}

/// `failConsolidation(db, id, { reason, note, now })`.
pub fn fail_consolidation(
    connection: &Connection,
    id: &str,
    reason: &str,
    note: &str,
    now: i64,
) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE memory_consolidations SET status = 'failed', finished_at = ?1, failure_reason = ?2, note = ?3 WHERE memory_consolidations.id = ?4",
        rusqlite::params![now, reason, note, id],
    )?;
    Ok(())
}

/// `appendConsolidationNote(db, id, note)`: a sentence added to its note, after it finished.
pub fn append_consolidation_note(
    connection: &Connection,
    id: &str,
    note: &str,
) -> rusqlite::Result<()> {
    let Some(current) = get_consolidation(connection, id)? else {
        return Ok(());
    };
    let note = match current["note"].as_str() {
        None => note.to_owned(),
        Some(held) => format!("{held} {note}"),
    };
    connection.execute(
        "UPDATE memory_consolidations SET note = ?1 WHERE memory_consolidations.id = ?2",
        rusqlite::params![note, id],
    )?;
    Ok(())
}

/// `recordSkippedConsolidation(db, { scope, trigger, note, now })`: a skip as its own row.
pub fn record_skipped_consolidation(
    connection: &Connection,
    scope: &Value,
    trigger: &str,
    note: &str,
    now: i64,
    id: &str,
) -> rusqlite::Result<Value> {
    start_consolidation(connection, scope, trigger, now, id)?;
    skip_consolidation(connection, id, note, now)?;
    get_consolidation(connection, id)?.ok_or_else(|| refuse("the skip just written is not there"))
}

/// `skipConsolidation(db, id, { note, now })`.
pub fn skip_consolidation(
    connection: &Connection,
    id: &str,
    note: &str,
    now: i64,
) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE memory_consolidations SET status = 'skipped', finished_at = ?1, note = ?2 WHERE memory_consolidations.id = ?3",
        rusqlite::params![now, note, id],
    )?;
    Ok(())
}

/// `closeAbandonedConsolidations(db, now)`: every one still `running`, failed; how many.
pub fn close_abandoned_consolidations(
    connection: &Connection,
    now: i64,
) -> rusqlite::Result<usize> {
    connection.execute(
        "UPDATE memory_consolidations SET status = 'failed', finished_at = ?1, failure_reason = 'error', \
         note = 'EO stopped while this consolidation was running, so it changed nothing.' \
         WHERE memory_consolidations.status = 'running'",
        rusqlite::params![now],
    )
}

/// A scope's rows as `consolidationState` reads them, newest first.
struct Row {
    id: Value,
    trigger: Value,
    status: String,
    started_at: i64,
    finished_at: Option<i64>,
    restored_at: Option<i64>,
    failure_reason: Value,
    note: Value,
    stuck_noticed: bool,
}

fn integer(value: &Sql) -> Option<i64> {
    match value {
        Sql::Integer(at) => Some(*at),
        Sql::Real(at) => Some(*at as i64),
        _ => None,
    }
}

/// `recentRows(db, scope)`: the newest 200.
fn recent_rows(connection: &Connection, scope: &Value) -> rusqlite::Result<Vec<Row>> {
    Ok(all(
        connection,
        "SELECT id, \"trigger\", status, started_at, finished_at, restored_at, failure_reason, note, stuck_noticed_at \
         FROM memory_consolidations WHERE (memory_consolidations.scope_kind = ?1 AND memory_consolidations.scope_id = ?2) \
         ORDER BY memory_consolidations.started_at DESC, memory_consolidations.id DESC LIMIT ?3",
        &[bind(&scope["kind"]), bind(&scope["id"]), Sql::Integer(200)],
    )?
    .into_iter()
    .map(|row| Row {
        id: js(&row[0]),
        trigger: js(&row[1]),
        status: crate::core::store::sql::text(&row[2]).unwrap_or_default(),
        started_at: integer(&row[3]).unwrap_or(0),
        finished_at: integer(&row[4]),
        restored_at: integer(&row[5]),
        failure_reason: js(&row[6]),
        note: js(&row[7]),
        stuck_noticed: !matches!(row[8], Sql::Null),
    })
    .collect())
}

/// `settledAt(row)`.
fn settled_at(row: &Row) -> Option<i64> {
    match row.status.as_str() {
        "succeeded" => Some(row.started_at),
        "restored" => row.restored_at,
        "skipped" => row.finished_at,
        _ => None,
    }
}

/// `consolidationState(db, scope)`: what the schedule needs to know about a scope.
pub fn consolidation_state(connection: &Connection, scope: &Value) -> rusqlite::Result<Value> {
    let rows = recent_rows(connection, scope)?;
    let mut last_consolidated: Option<i64> = None;
    let mut settled: Option<i64> = None;
    for row in &rows {
        if row.status == "succeeded" || row.status == "restored" {
            let at = row
                .finished_at
                .unwrap_or(row.started_at)
                .max(row.restored_at.unwrap_or(0));
            last_consolidated = Some(last_consolidated.map_or(at, |held| held.max(at)));
        }
        if let Some(at) = settled_at(row)
            && settled.is_none_or(|held| at > held)
        {
            settled = Some(at);
        }
    }
    let mut failures = Vec::new();
    for row in rows.iter().filter(|row| row.status != "running") {
        if row.status != "failed" {
            break;
        }
        failures.push(json!({
            "id": row.id,
            "trigger": row.trigger,
            "finishedAt": row.finished_at.unwrap_or(row.started_at),
            "reason": row.failure_reason,
            "note": row.note,
            "stuckNoticed": row.stuck_noticed,
        }));
    }
    Ok(json!({
        "lastConsolidatedAt": last_consolidated,
        "settled": settled.map(|at| json!({ "at": at })),
        "failuresSince": failures,
        "running": rows.iter().any(|row| row.status == "running"),
    }))
}

/// `consolidationWatermark(db, scope)`: when the last run that completed began.
pub fn consolidation_watermark(
    connection: &Connection,
    scope: &Value,
) -> rusqlite::Result<Option<i64>> {
    Ok(first(
        connection,
        "SELECT max(memory_consolidations.started_at) FROM memory_consolidations \
         WHERE (memory_consolidations.scope_kind = ?1 AND memory_consolidations.scope_id = ?2) AND memory_consolidations.completes_run = 1",
        &[bind(&scope["kind"]), bind(&scope["id"])],
    )?
    .and_then(|row| integer(&row[0])))
}

/// `markConsolidationRunComplete(db, id)`.
pub fn mark_consolidation_run_complete(connection: &Connection, id: &str) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE memory_consolidations SET completes_run = 1 WHERE memory_consolidations.id = ?1",
        rusqlite::params![id],
    )?;
    Ok(())
}

/// `entriesNewSinceConsolidated(db, scope)`: the active agent-written entries written or changed
/// at or after the watermark, oldest first.
pub fn entries_new_since_consolidated(
    connection: &Connection,
    scope: &Value,
) -> rusqlite::Result<Vec<String>> {
    let since = consolidation_watermark(connection, scope)?;
    let mut parameters = vec![bind(&scope["kind"]), bind(&scope["id"])];
    let mut statement =
        "SELECT id FROM memories WHERE memories.scope_kind = ?1 AND memories.scope_id = ?2 \
         AND memories.retired_at IS NULL AND memories.source_kind <> 'person'"
            .to_owned();
    if let Some(since) = since {
        statement.push_str(" AND memories.updated_at >= ?3");
        parameters.push(Sql::Integer(since));
    }
    statement.push_str(" ORDER BY memories.created_at, memories.id");
    Ok(all(connection, &statement, &parameters)?
        .iter()
        .filter_map(|row| crate::core::store::sql::text(&row[0]))
        .collect())
}

/// `lastRestoredAt(db, scope, trigger)`.
pub fn last_restored_at(
    connection: &Connection,
    scope: &Value,
    trigger: &str,
) -> rusqlite::Result<Option<i64>> {
    Ok(first(
        connection,
        "SELECT max(memory_consolidations.restored_at) FROM memory_consolidations \
         WHERE (memory_consolidations.scope_kind = ?1 AND memory_consolidations.scope_id = ?2) \
         AND memory_consolidations.\"trigger\" = ?3 AND memory_consolidations.status = 'restored'",
        &[bind(&scope["kind"]), bind(&scope["id"]), bound(trigger)],
    )?
    .and_then(|row| integer(&row[0])))
}

/// `scopeTallies(db)`: every scope holding an active entry, with what it holds by who wrote it.
pub fn scope_tallies(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    let rows = all(
        connection,
        "select scope_kind, scope_id, source_kind, count(*), coalesce(sum(length(body)), 0), min(created_at) \
         from memories where retired_at is null group by scope_kind, scope_id, source_kind",
        &[],
    )?;
    let mut tallies: Vec<(String, Value)> = Vec::new();
    for row in rows {
        let key = format!(
            "{}:{}",
            crate::core::store::sql::text(&row[0]).unwrap_or_default(),
            crate::core::store::sql::text(&row[1]).unwrap_or_default()
        );
        let index = match tallies.iter().position(|(held, _)| *held == key) {
            Some(index) => index,
            None => {
                tallies.push((
                    key,
                    json!({
                        "scope": { "kind": js(&row[0]), "id": js(&row[1]) },
                        "agentEntries": 0,
                        "agentChars": 0,
                        "personEntries": 0,
                        "personChars": 0,
                        "oldestAgentAt": null,
                    }),
                ));
                tallies.len() - 1
            }
        };
        let tally = &mut tallies[index].1;
        let entries = integer(&row[3]).unwrap_or(0);
        let chars = integer(&row[4]).unwrap_or(0);
        let add = |tally: &mut Value, key: &str, by: i64| {
            tally[key] = json!(tally[key].as_i64().unwrap_or(0) + by);
        };
        if matches!(&row[2], Sql::Text(kind) if kind == "person") {
            add(tally, "personEntries", entries);
            add(tally, "personChars", chars);
        } else {
            add(tally, "agentEntries", entries);
            add(tally, "agentChars", chars);
            let oldest = integer(&row[5]).unwrap_or(0);
            tally["oldestAgentAt"] = json!(
                tally["oldestAgentAt"]
                    .as_i64()
                    .map_or(oldest, |held| held.min(oldest))
            );
        }
    }
    Ok(tallies.into_iter().map(|(_, tally)| tally).collect())
}

/// `runsDeliveredFromScopeSince(db, scope, since)`: how many runs were given an entry of the
/// scope after `since`, by when their `memory_delivered` events were written.
pub fn runs_delivered_from_scope_since(
    connection: &Connection,
    scope: &Value,
    since: &Value,
) -> rusqlite::Result<i64> {
    let statement = format!(
        "with delivered as materialized (
           select run_id, payload from run_events
           where type = '{MEMORY_DELIVERED_EVENT}' and ts > ?1
         )
         select count(distinct e.run_id)
         from delivered e
         join json_each(e.payload, '$.entryIds') given
         join memories m on m.id = given.value
         where m.scope_kind = ?2
           and m.scope_id = ?3"
    );
    Ok(first(
        connection,
        &statement,
        &[bind(since), bind(&scope["kind"]), bind(&scope["id"])],
    )?
    .and_then(|row| integer(&row[0]))
    .unwrap_or(0))
}

/// `applyConsolidation(db, input)`: an answer's operations, all of them or none of them, as one
/// consolidation — `{ ok, consolidation, written }`, or `{ ok: false, problem }` where an entry it
/// was given was edited or retired while it ran. A refusal is answered from inside the
/// transaction, which then commits having written nothing; anything else that fails rolls back.
pub fn apply_consolidation(store: &Store, input: &Value) -> Outcome<Value> {
    let now = input["now"].as_f64().unwrap_or(0.0) as i64;
    let id = input["id"].as_str().unwrap_or_default().to_owned();
    let sent = items(&input["sent"]).to_vec();
    let write_to = input
        .get("writeTo")
        .filter(|to| !to.is_null() && !crate::core::unported::is_undefined(to))
        .cloned();
    let answer = input["answer"].clone();
    let note = input.get("note").cloned().unwrap_or(Value::Null);
    store.write(|c| {
        for entry in &sent {
            let current = get_memory(c, entry["id"].as_str().unwrap_or_default())?;
            let changed = current.is_none_or(|current| {
                !current["retiredAt"].is_null()
                    || current["body"] != entry["body"]
                    || current["updatedAt"].as_f64() != entry["updatedAt"].as_f64()
            });
            if changed {
                return Ok(json!({ "ok": false, "problem": "An entry it was given was edited or retired while it ran, so nothing was changed." }));
            }
        }
        let given = |wanted: &Value| -> rusqlite::Result<Value> {
            sent.iter()
                .find(|entry| entry["id"] == *wanted)
                .cloned()
                .ok_or_else(|| {
                    refuse(format!(
                        "A consolidation names an entry it was not given: {}.",
                        wanted.as_str().unwrap_or_default()
                    ))
                })
        };
        let mut retired_ids: Vec<Value> = Vec::new();
        let mut written_ids: Vec<Value> = Vec::new();
        let mut written_from: Vec<Value> = Vec::new();
        let retire = |entry: &Value, retired_ids: &mut Vec<Value>| -> rusqlite::Result<()> {
            let retired = retire_memory(
                c,
                entry["id"].as_str().unwrap_or_default(),
                &json!({ "reason": "consolidated", "consolidationId": id, "now": now }),
                now,
            )?;
            if retired["ok"] != json!(true) {
                return Err(refuse(retired["problem"].as_str().unwrap_or_default()));
            }
            retired_ids.push(entry["id"].clone());
            Ok(())
        };
        let write = |replaces: &[Value],
                         body: &Value,
                         contradicts: &Value,
                         written_ids: &mut Vec<Value>,
                         written_from: &mut Vec<Value>|
         -> rusqlite::Result<()> {
            // The newest of what it replaces: `sort((a, b) => b.createdAt - a.createdAt)[0]`.
            let newest = replaces
                .iter()
                .reduce(|held, next| {
                    if next["createdAt"].as_f64().unwrap_or(0.0)
                        > held["createdAt"].as_f64().unwrap_or(0.0)
                    {
                        next
                    } else {
                        held
                    }
                })
                .ok_or_else(|| refuse("A consolidation entry replaces no entry it was given."))?;
            let mut added = json!({
                "scope": write_to.clone().unwrap_or_else(|| newest["scope"].clone()),
                "body": body,
                "source": newest["source"],
                "now": now,
                "createdAt": newest["createdAt"],
                "consolidationId": id,
                "contradictsRepositoryFile": contradicts,
            });
            if write_to.is_none()
                && let Some(Some(project)) =
                    memory_entry_project_id(c, newest["id"].as_str().unwrap_or_default())?
            {
                added["projectId"] = json!(project);
            }
            let written = add_memory(c, &added, now, &store.new_id())?;
            if written["ok"] != json!(true) {
                return Err(refuse(written["problem"].as_str().unwrap_or_default()));
            }
            written_ids.push(written["entry"]["id"].clone());
            written_from.push(json!({
                "id": written["entry"]["id"],
                "from": replaces.iter().map(|entry| entry["id"].clone()).collect::<Vec<_>>(),
            }));
            Ok(())
        };
        for operation in items(&answer["retire"]) {
            retire(&given(&operation["id"])?, &mut retired_ids)?;
        }
        for merge in items(&answer["merge"]) {
            let replaces = items(&merge["from"])
                .iter()
                .map(&given)
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for entry in &replaces {
                retire(entry, &mut retired_ids)?;
            }
            write(
                &replaces,
                &merge["body"],
                &merge["contradictsRepositoryFile"],
                &mut written_ids,
                &mut written_from,
            )?;
        }
        for rewrite in items(&answer["rewrite"]) {
            let entry = given(&rewrite["id"])?;
            let same = write_to.is_none()
                && entry["body"].as_str()
                    == Some(crate::ported::js_trim(rewrite["body"].as_str().unwrap_or_default()))
                && entry["contradictsRepositoryFile"] == rewrite["contradictsRepositoryFile"];
            if same {
                continue;
            }
            retire(&entry, &mut retired_ids)?;
            write(
                std::slice::from_ref(&entry),
                &rewrite["body"],
                &rewrite["contradictsRepositoryFile"],
                &mut written_ids,
                &mut written_from,
            )?;
        }
        c.execute(
            "UPDATE memory_consolidations SET status = 'succeeded', finished_at = ?1, retired_ids = ?2, written_ids = ?3, \
             note = ?4, failure_reason = NULL WHERE memory_consolidations.id = ?5",
            rusqlite::params_from_iter([
                Sql::Integer(now),
                json_text(&Value::Array(retired_ids)),
                json_text(&Value::Array(written_ids)),
                bind(&note),
                bound(&id),
            ]),
        )?;
        let consolidation =
            get_consolidation(c, &id)?.ok_or_else(|| refuse("the consolidation is not there"))?;
        Ok(json!({ "ok": true, "consolidation": consolidation, "written": written_from }))
    })
}

/// `similarMemoryNeighbours(db, entries, limit, among)`: for each entry, the others among `among`
/// whose bodies are most like its own by the full-text index, best first, at most `limit`.
pub fn similar_memory_neighbours(
    connection: &Connection,
    entries: &[Value],
    limit: usize,
    among: &[Value],
) -> rusqlite::Result<Vec<(String, Vec<String>)>> {
    let ids = json_text(&Value::Array(
        among.iter().map(|entry| entry["id"].clone()).collect(),
    ));
    let mut neighbours = Vec::new();
    for entry in entries {
        let id = entry["id"].as_str().unwrap_or_default().to_owned();
        let body: Vec<u16> = entry["body"]
            .as_str()
            .unwrap_or_default()
            .encode_utf16()
            .take(NEIGHBOUR_QUERY_CHARS)
            .collect();
        let matching = crate::ported::knowledge::prepare_match(&String::from_utf16_lossy(&body));
        if matching.is_empty() {
            neighbours.push((id, Vec::new()));
            continue;
        }
        let hits = all(
            connection,
            "select id from memories_fts where memories_fts match ?1 \
             and id in (select value from json_each(?2)) and id <> ?3 \
             order by bm25(memories_fts), id limit ?4",
            &[
                Sql::Text(matching),
                ids.clone(),
                bound(&id),
                Sql::Integer(limit as i64),
            ],
        )?;
        neighbours.push((
            id,
            hits.iter()
                .filter_map(|row| crate::core::store::sql::text(&row[0]))
                .collect(),
        ));
    }
    Ok(neighbours)
}
