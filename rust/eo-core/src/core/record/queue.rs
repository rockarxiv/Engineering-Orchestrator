//! The device's three durable lists about its record (EO-324, EO-325):
//!
//! - `record_commands` (`db/repos/recordCommandsRepo.ts`): what this device did, on its way to
//!   the record, replayed oldest first by the drain.
//! - `record_pending` (`db/repos/recordPendingRepo.ts`): what the record said that could not be
//!   written down yet, keyed `kind:key`, retried each pass.
//! - `record_backfills` (`db/repos/recordBackfillsRepo.ts`): the history of a project this device
//!   has only just heard of, read a few pages a pass.

use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::sql::{all, bind, bound, first, js, json_column, json_text, marks};
use crate::core::store::{Outcome, Store};

/// The kinds `RecordCommandSchema` discriminates on.
const COMMAND_KINDS: [&str; 15] = [
    "pin",
    "mention",
    "attachment",
    "attachmentRemoval",
    "transition",
    "comment",
    "run",
    "runEvents",
    "claim",
    "assign",
    "takeover",
    "watch",
    "sideCall",
    "rebind",
    "sendMessage",
];

/// `RecordCommandSchema.safeParse(payload).success`, as far as this version reads one: an object
/// of a kind it knows, with its own id. (A command this version wrote always parses; what this
/// tells apart is one written by a version whose kinds this one does not have.)
fn readable(payload: &Value) -> bool {
    payload.get("id").is_some_and(Value::is_string)
        && payload
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|kind| COMMAND_KINDS.contains(&kind))
}

// ── record_commands ─────────────────────────────────────────────────

/// `enqueueCommand(db, command, itemId, now)`.
pub fn enqueue_command(db: &Store, command: &Value, item_id: &str, now: i64) -> Outcome<()> {
    db.write(|connection| {
        connection.execute(
            "INSERT INTO record_commands (id, kind, item_id, payload, created_at, attempts, last_error) \
             VALUES (?1, ?2, ?3, ?4, ?5, 0, NULL) ON CONFLICT DO NOTHING",
            rusqlite::params_from_iter([
                bind(&command["id"]),
                bind(&command["kind"]),
                bound(item_id),
                json_text(command),
                Sql::Integer(now),
            ]),
        )?;
        Ok(())
    })
}

/// The `watch` commands queued for an item, with their ids.
fn queued_watches(
    connection: &rusqlite::Connection,
    item_id: &str,
) -> rusqlite::Result<Vec<(Sql, Value)>> {
    all(
        connection,
        "SELECT id, payload FROM record_commands WHERE (record_commands.item_id = ?1 AND record_commands.kind = ?2)",
        &[bound(item_id), bound("watch")],
    )?
    .into_iter()
    .map(|row| Ok((row[0].clone(), json_column(&row[1], "record_commands.payload")?)))
    .collect()
}

/// `enqueueWatchCommand(db, command, itemId, now)`: where a watch stands, replacing any report on
/// the same step still queued.
pub fn enqueue_watch_command(db: &Store, command: &Value, item_id: &str, now: i64) -> Outcome<()> {
    db.write(|connection| {
        for (id, queued) in queued_watches(connection, item_id)? {
            if readable(&queued)
                && queued["kind"] == json!("watch")
                && queued.get("stepId") == command.get("stepId")
            {
                connection.execute(
                    "DELETE FROM record_commands WHERE record_commands.id = ?1",
                    [id],
                )?;
            }
        }
        connection.execute(
            "INSERT INTO record_commands (id, kind, item_id, payload, created_at, attempts, last_error) \
             VALUES (?1, ?2, ?3, ?4, ?5, 0, NULL) ON CONFLICT DO NOTHING",
            rusqlite::params_from_iter([
                bind(&command["id"]),
                bind(&command["kind"]),
                bound(item_id),
                json_text(command),
                Sql::Integer(now),
            ]),
        )?;
        Ok(())
    })
}

/// `hasQueuedWatch(db, itemId, stepId)`.
pub fn has_queued_watch(db: &Store, item_id: &str, step_id: &Value) -> Outcome<bool> {
    db.read(|connection| {
        Ok(queued_watches(connection, item_id)?
            .iter()
            .any(|(_, queued)| {
                readable(queued)
                    && queued["kind"] == json!("watch")
                    && queued.get("stepId") == Some(step_id)
            }))
    })
}

/// A queued command's payload, as drizzle's JSON column reads it.
fn payload_of(value: &Sql) -> Outcome<Value> {
    json_column(value, "record_commands.payload")
        .map_err(|error| crate::core::store::Thrown(error.to_string()))
}

/// The queue's first rows, oldest id first.
fn queue_page(db: &Store, limit: &Value) -> Outcome<Vec<Vec<Sql>>> {
    db.read(|connection| {
        all(
            connection,
            "SELECT id, kind, item_id, payload, created_at, attempts, last_error FROM record_commands \
             ORDER BY record_commands.id ASC LIMIT ?1",
            &[bind(limit)],
        )
    })
}

/// `pendingCommands(db, limit = 200)`: the queue, oldest first, as `QueuedCommand`s; a row this
/// version cannot read is left out.
pub fn pending_commands(db: &Store, limit: &Value) -> Outcome<Value> {
    let mut out = Vec::new();
    for row in queue_page(db, limit)? {
        let payload = payload_of(&row[3])?;
        if !readable(&payload) {
            continue;
        }
        out.push(json!({
            "id": js(&row[0]),
            "kind": payload["kind"],
            "itemId": js(&row[2]),
            "command": payload,
            "createdAt": js(&row[4]),
            "attempts": js(&row[5]),
            "lastError": js(&row[6]),
        }));
    }
    Ok(Value::Array(out))
}

/// `unreadableCommandIds(db, limit = 200)`.
pub fn unreadable_command_ids(db: &Store, limit: &Value) -> Outcome<Value> {
    let mut out = Vec::new();
    for row in queue_page(db, limit)? {
        if !readable(&payload_of(&row[3])?) {
            out.push(js(&row[0]));
        }
    }
    Ok(Value::Array(out))
}

/// `itemOfCommand(db, id)`.
pub fn item_of_command(db: &Store, id: &str) -> Outcome<Value> {
    db.read(|connection| {
        Ok(first(
            connection,
            "SELECT item_id FROM record_commands WHERE record_commands.id = ?1",
            &[bound(id)],
        )?
        .map_or(Value::Null, |row| js(&row[0])))
    })
}

fn listed(ids: &Value) -> Vec<Sql> {
    ids.as_array()
        .map(|ids| ids.iter().map(bind).collect())
        .unwrap_or_default()
}

/// `forgetCommands(db, ids)`.
pub fn forget_commands(db: &Store, ids: &Value) -> Outcome<()> {
    let ids = listed(ids);
    if ids.is_empty() {
        return Ok(());
    }
    db.write(|connection| {
        connection.execute(
            &format!(
                "DELETE FROM record_commands WHERE record_commands.id IN {}",
                marks(1, ids.len())
            ),
            rusqlite::params_from_iter(ids.iter()),
        )?;
        Ok(())
    })
}

/// `recordSendFailure(db, ids, error)`.
pub fn record_send_failure(db: &Store, ids: &Value, error: &Value) -> Outcome<()> {
    let ids = listed(ids);
    if ids.is_empty() {
        return Ok(());
    }
    let mut parameters = vec![bind(error)];
    parameters.extend(ids.iter().cloned());
    db.write(|connection| {
        connection.execute(
            &format!(
                "UPDATE record_commands SET attempts = record_commands.attempts + 1, last_error = ?1 \
                 WHERE record_commands.id IN {}",
                marks(2, ids.len())
            ),
            rusqlite::params_from_iter(parameters.iter()),
        )?;
        Ok(())
    })
}

// ── record_pending ──────────────────────────────────────────────────

/// `remember(db, kind, key, payload, waitingFor, now)`: kept, unless something is already kept
/// under the key.
pub fn remember(
    db: &Store,
    kind: &str,
    key: &Value,
    payload: &Value,
    waiting_for: &Value,
    now: &Value,
) -> Outcome<()> {
    db.write(|connection| {
        connection.execute(
            "INSERT INTO record_pending (id, kind, payload, waiting_for, created_at, attempts) \
             VALUES (?1, ?2, ?3, ?4, ?5, 0) ON CONFLICT DO NOTHING",
            rusqlite::params_from_iter([
                Sql::Text(format!("{kind}:{}", super::remote_record::js_text(key))),
                bound(kind),
                json_text(payload),
                bind(waiting_for),
                bind(now),
            ]),
        )?;
        Ok(())
    })
}

/// `rememberLatest(db, kind, key, payload, waitingFor, now)`: the newest copy kept.
pub fn remember_latest(
    db: &Store,
    kind: &str,
    key: &Value,
    payload: &Value,
    waiting_for: &Value,
    now: &Value,
) -> Outcome<()> {
    db.write(|connection| {
        connection.execute(
            "INSERT INTO record_pending (id, kind, payload, waiting_for, created_at, attempts) \
             VALUES (?1, ?2, ?3, ?4, ?5, 0) \
             ON CONFLICT (id) DO UPDATE SET payload = ?3, waiting_for = ?4",
            rusqlite::params_from_iter([
                Sql::Text(format!("{kind}:{}", super::remote_record::js_text(key))),
                bound(kind),
                json_text(payload),
                bind(waiting_for),
                bind(now),
            ]),
        )?;
        Ok(())
    })
}

fn pending_rows(db: &Store, statement: &str, parameters: &[Sql]) -> Outcome<Value> {
    db.read(|connection| {
        Ok(Value::Array(
            all(connection, statement, parameters)?
                .iter()
                .map(|row| {
                    Ok(json!({
                        "id": js(&row[0]),
                        "kind": js(&row[1]),
                        "payload": json_column(&row[2], "record_pending.payload")?,
                        "waitingFor": js(&row[3]),
                        "createdAt": js(&row[4]),
                        "attempts": js(&row[5]),
                    }))
                })
                .collect::<rusqlite::Result<Vec<_>>>()?,
        ))
    })
}

/// `pending(db, kind, limit = 200)`: least-tried first.
pub fn pending(db: &Store, kind: &str, limit: &Value) -> Outcome<Value> {
    pending_rows(
        db,
        "SELECT id, kind, payload, waiting_for, created_at, attempts FROM record_pending \
         WHERE record_pending.kind = ?1 ORDER BY record_pending.attempts ASC, record_pending.id ASC LIMIT ?2",
        &[bound(kind), bind(limit)],
    )
}

/// `pendingWithKeyPrefix(db, kind, keyPrefix)`.
pub fn pending_with_key_prefix(db: &Store, kind: &str, key_prefix: &str) -> Outcome<Value> {
    let from = format!("{kind}:{key_prefix}");
    pending_rows(
        db,
        "SELECT id, kind, payload, waiting_for, created_at, attempts FROM record_pending \
         WHERE (record_pending.kind = ?1 AND record_pending.id >= ?2 AND record_pending.id < ?3) \
         ORDER BY record_pending.id ASC",
        &[
            bound(kind),
            bound(&from),
            Sql::Text(format!("{from}\u{ffff}")),
        ],
    )
}

/// `forgetPendingMessagesOf(db, recipientId)`: how many went.
pub fn forget_pending_messages_of(db: &Store, recipient_id: &Value) -> Outcome<Value> {
    db.write(|connection| {
        connection
            .execute(
                "DELETE FROM record_pending WHERE (record_pending.kind = ?1 \
                 AND json_extract(record_pending.payload, '$.recipientId') = ?2)",
                rusqlite::params_from_iter([bound("message"), bind(recipient_id)]),
            )
            .map(Value::from)
    })
}

/// `settled(db, ids)`.
pub fn settled(db: &Store, ids: &Value) -> Outcome<()> {
    let ids = listed(ids);
    if ids.is_empty() {
        return Ok(());
    }
    db.write(|connection| {
        connection.execute(
            &format!(
                "DELETE FROM record_pending WHERE record_pending.id IN {}",
                marks(1, ids.len())
            ),
            rusqlite::params_from_iter(ids.iter()),
        )?;
        Ok(())
    })
}

/// `triedAgain(db, ids)`.
pub fn tried_again(db: &Store, ids: &Value) -> Outcome<()> {
    let ids = listed(ids);
    if ids.is_empty() {
        return Ok(());
    }
    db.write(|connection| {
        connection.execute(
            &format!(
                "UPDATE record_pending SET attempts = record_pending.attempts + 1 WHERE record_pending.id IN {}",
                marks(1, ids.len())
            ),
            rusqlite::params_from_iter(ids.iter()),
        )?;
        Ok(())
    })
}

// ── record_backfills ────────────────────────────────────────────────

/// `wantBackfill(db, projectId, cursors, now)`.
pub fn want_backfill(db: &Store, project_id: &Value, cursors: &Value, now: &Value) -> Outcome<()> {
    db.write(|connection| {
        connection.execute(
            "INSERT INTO record_backfills (project_id, cursors, created_at, done_at) VALUES (?1, ?2, ?3, NULL) \
             ON CONFLICT DO NOTHING",
            rusqlite::params_from_iter([bind(project_id), json_text(cursors), bind(now)]),
        )?;
        Ok(())
    })
}

/// `backfillsOutstanding(db, limit = 20)`.
pub fn backfills_outstanding(db: &Store, limit: &Value) -> Outcome<Value> {
    db.read(|connection| {
        Ok(Value::Array(
            all(
                connection,
                "SELECT project_id, cursors FROM record_backfills WHERE record_backfills.done_at IS NULL \
                 ORDER BY record_backfills.created_at ASC, record_backfills.project_id ASC LIMIT ?1",
                &[bind(limit)],
            )?
            .iter()
            .map(|row| {
                Ok(json!({
                    "projectId": js(&row[0]),
                    "cursors": json_column(&row[1], "record_backfills.cursors")?,
                }))
            })
            .collect::<rusqlite::Result<Vec<_>>>()?,
        ))
    })
}

/// `rememberBackfill(db, projectId, cursors)`.
pub fn remember_backfill(db: &Store, project_id: &Value, cursors: &Value) -> Outcome<()> {
    db.write(|connection| {
        connection.execute(
            "UPDATE record_backfills SET cursors = ?1 WHERE record_backfills.project_id = ?2",
            rusqlite::params_from_iter([json_text(cursors), bind(project_id)]),
        )?;
        Ok(())
    })
}

/// `backfillDone(db, projectId, now)`.
pub fn backfill_done(db: &Store, project_id: &Value, now: &Value) -> Outcome<()> {
    db.write(|connection| {
        connection.execute(
            "UPDATE record_backfills SET done_at = ?1 WHERE (record_backfills.project_id = ?2 AND record_backfills.done_at IS NULL)",
            rusqlite::params_from_iter([bind(now), bind(project_id)]),
        )?;
        Ok(())
    })
}
