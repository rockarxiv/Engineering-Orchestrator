//! A run's row (`db/repos/runsRepo.ts`): created when the engine dispatches, patched as the run
//! goes, and read back as `Run`.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value};

use super::sql::{all, bind, boolean, bound, first, js, json_column, json_text};
use super::{Outcome, Store, Thrown};

/// How a column of `runs` is written and read: as it is, as JSON text, or as a 0/1 boolean.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    Json,
    Boolean,
}

/// `runs`' columns: the domain's name, the column's, and its kind, in the table's order.
const COLUMNS: [(&str, &str, Kind); 42] = [
    ("id", "id", Kind::Plain),
    ("itemId", "item_id", Kind::Plain),
    ("agentId", "agent_id", Kind::Plain),
    ("action", "action", Kind::Plain),
    ("stepId", "step_id", Kind::Plain),
    ("status", "status", Kind::Plain),
    ("threadId", "thread_id", Kind::Plain),
    ("provider", "provider", Kind::Plain),
    ("runtimeSource", "runtime_source", Kind::Plain),
    ("instructionsHash", "instructions_hash", Kind::Plain),
    (
        "agentAttachmentsHash",
        "agent_attachments_hash",
        Kind::Plain,
    ),
    ("itemFilesHash", "item_files_hash", Kind::Plain),
    ("threadLost", "thread_lost", Kind::Boolean),
    ("interruption", "interruption", Kind::Plain),
    ("cwd", "cwd", Kind::Plain),
    ("dispatchedIn", "dispatched_in", Kind::Json),
    ("dispatchBasis", "dispatch_basis", Kind::Plain),
    ("pid", "pid", Kind::Plain),
    ("initiationId", "initiation_id", Kind::Plain),
    ("attempt", "attempt", Kind::Plain),
    ("result", "result", Kind::Json),
    ("verification", "verification", Kind::Json),
    ("checks", "checks", Kind::Json),
    ("error", "error", Kind::Plain),
    ("tokensIn", "tokens_in", Kind::Plain),
    ("tokensOut", "tokens_out", Kind::Plain),
    ("cacheReadTokens", "cache_read_tokens", Kind::Plain),
    ("cacheWriteTokens", "cache_write_tokens", Kind::Plain),
    ("turns", "turns", Kind::Plain),
    ("turnsScope", "turns_scope", Kind::Plain),
    ("costCents", "cost_cents", Kind::Plain),
    ("sessionTokensIn", "session_tokens_in", Kind::Plain),
    ("sessionTokensOut", "session_tokens_out", Kind::Plain),
    (
        "sessionCacheReadTokens",
        "session_cache_read_tokens",
        Kind::Plain,
    ),
    (
        "sessionCacheWriteTokens",
        "session_cache_write_tokens",
        Kind::Plain,
    ),
    ("sessionCostCents", "session_cost_cents", Kind::Plain),
    ("startedAt", "started_at", Kind::Plain),
    ("endedAt", "ended_at", Kind::Plain),
    ("dryRun", "dry_run", Kind::Boolean),
    ("syncedSeq", "synced_seq", Kind::Plain),
    ("syncedStatus", "synced_status", Kind::Plain),
    ("updatedAt", "updated_at", Kind::Plain),
];

/// What `toDomain` reads, in its order.
const DOMAIN: [&str; 33] = [
    "id",
    "itemId",
    "agentId",
    "action",
    "stepId",
    "status",
    "threadId",
    "provider",
    "runtimeSource",
    "instructionsHash",
    "agentAttachmentsHash",
    "itemFilesHash",
    "threadLost",
    "interruption",
    "cwd",
    "pid",
    "initiationId",
    "attempt",
    "result",
    "verification",
    "checks",
    "error",
    "tokensIn",
    "tokensOut",
    "cacheReadTokens",
    "cacheWriteTokens",
    "turns",
    "turnsScope",
    "costCents",
    "startedAt",
    "endedAt",
    "dryRun",
    "updatedAt",
];

fn column(name: &str) -> Option<(&'static str, Kind)> {
    COLUMNS
        .iter()
        .find(|(domain, _, _)| *domain == name)
        .map(|(_, column, kind)| (*column, *kind))
}

/// A value as drizzle writes it into a column of its kind.
fn written(kind: Kind, value: &Value) -> Sql {
    match kind {
        Kind::Json => json_text(value),
        Kind::Plain | Kind::Boolean => bind(value),
    }
}

/// The columns `toDomain` reads, as a select list.
fn select_list() -> String {
    DOMAIN
        .iter()
        .filter_map(|name| column(name).map(|(column, _)| format!("runs.{column}")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `toDomain(row)`.
fn run_of(row: &[Sql]) -> rusqlite::Result<Value> {
    let mut run = Map::new();
    for (index, name) in DOMAIN.iter().enumerate() {
        let value = match column(name).map(|(_, kind)| kind) {
            Some(Kind::Json) => json_column(&row[index], name)?,
            Some(Kind::Boolean) => Value::Bool(boolean(&row[index])),
            _ => js(&row[index]),
        };
        run.insert((*name).to_owned(), value);
    }
    Ok(Value::Object(run))
}

fn read_run(
    connection: &Connection,
    where_clause: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {} FROM runs WHERE {where_clause}", select_list()),
        parameters,
    )?
    .map(|row| run_of(&row))
    .transpose()
}

/// Every run a statement's tail (`WHERE …`, `ORDER BY …`) answers, as `toDomain` reads each (the
/// repo's run reads, `core::repo::runs`).
pub(crate) fn runs_where(
    connection: &Connection,
    tail: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        &format!("SELECT {} FROM runs {tail}", select_list()),
        parameters,
    )?
    .iter()
    .map(|row| run_of(row))
    .collect()
}

/// `createRun(db, input)`: queued by default, on the item's step unless the input names one, and
/// a dispatch that names its places stamped as such.
pub fn create_run(store: &Store, input: &Value) -> Outcome<Value> {
    let fields = input.as_object().cloned().unwrap_or_default();
    let nullish = |key: &str| fields.get(key).filter(|value| !value.is_null()).cloned();
    store.write(|transaction| {
        let step_id = match fields.get("stepId") {
            Some(step) => step.clone(),
            None => first(
                transaction,
                "SELECT step_id FROM items WHERE id = ?1",
                &[bind(fields.get("itemId").unwrap_or(&Value::Null))],
            )?
            .map_or(Value::Null, |row| js(&row[0])),
        };
        let dispatched_in = fields.get("dispatchedIn").cloned();
        let basis = match fields.get("dispatchBasis") {
            Some(basis) => basis.clone(),
            None if dispatched_in
                .as_ref()
                .is_some_and(|places| !places.is_null()) =>
            {
                Value::String("stamped".into())
            }
            None => Value::Null,
        };
        let id = nullish("id").unwrap_or_else(|| Value::String(store.new_id()));
        let now = store.now();
        let values: Vec<(&str, Sql)> = vec![
            ("id", bind(&id)),
            (
                "item_id",
                bind(fields.get("itemId").unwrap_or(&Value::Null)),
            ),
            (
                "agent_id",
                bind(fields.get("agentId").unwrap_or(&Value::Null)),
            ),
            ("action", bind(fields.get("action").unwrap_or(&Value::Null))),
            ("step_id", bind(&step_id)),
            (
                "status",
                bind(&nullish("status").unwrap_or_else(|| Value::String("queued".into()))),
            ),
            (
                "thread_id",
                bind(&nullish("threadId").unwrap_or(Value::Null)),
            ),
            (
                "provider",
                bind(&nullish("provider").unwrap_or(Value::Null)),
            ),
            (
                "runtime_source",
                bind(&nullish("runtimeSource").unwrap_or(Value::Null)),
            ),
            (
                "instructions_hash",
                bind(&nullish("instructionsHash").unwrap_or(Value::Null)),
            ),
            (
                "agent_attachments_hash",
                bind(&nullish("agentAttachmentsHash").unwrap_or(Value::Null)),
            ),
            (
                "item_files_hash",
                bind(&nullish("itemFilesHash").unwrap_or(Value::Null)),
            ),
            ("cwd", bind(&nullish("cwd").unwrap_or(Value::Null))),
            (
                "dispatched_in",
                json_text(&dispatched_in.unwrap_or(Value::Null)),
            ),
            ("dispatch_basis", bind(&basis)),
            ("pid", bind(&nullish("pid").unwrap_or(Value::Null))),
            (
                "initiation_id",
                bind(&nullish("initiationId").unwrap_or(Value::Null)),
            ),
            (
                "attempt",
                bind(&nullish("attempt").unwrap_or_else(|| Value::from(1))),
            ),
            (
                "dry_run",
                bind(&nullish("dryRun").unwrap_or(Value::Bool(false))),
            ),
            (
                "updated_at",
                bind(&nullish("updatedAt").unwrap_or_else(|| Value::from(now))),
            ),
        ];
        let names: Vec<&str> = values.iter().map(|(name, _)| *name).collect();
        transaction.execute(
            &format!(
                "INSERT INTO runs ({}) VALUES {}",
                names.join(", "),
                super::sql::marks(1, names.len())
            ),
            rusqlite::params_from_iter(values.into_iter().map(|(_, value)| value)),
        )?;
        read_run(transaction, "runs.id = ?1", &[bind(&id)])?
            .ok_or_else(|| super::refuse("createRun: the run vanished"))
    })
}

/// `getRun(db, id)`.
pub fn get_run(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| read_run(connection, "runs.id = ?1", &[bound(id)]))
}

/// `listRunsForItem(db, itemId)`: every run of the item, oldest id first (W7c: what the roles
/// read an item's runs with).
pub fn list_runs_for_item(store: &Store, item_id: &str) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        all(
            connection,
            &format!(
                "SELECT {} FROM runs WHERE runs.item_id = ?1 ORDER BY runs.id ASC",
                select_list()
            ),
            &[bound(item_id)],
        )?
        .iter()
        .map(|row| run_of(row))
        .collect()
    })
}

/// `updateRun(db, id, patch)`: the patch, and `updatedAt` now unless it names one. A run that is
/// not there throws as reading `id` off `undefined` does.
pub fn update_run(store: &Store, id: &str, patch: &Value) -> Outcome<Value> {
    let fields = patch.as_object().cloned().unwrap_or_default();
    let updated = store.write(|transaction| {
        let mut assignments: Vec<(&str, Sql)> = Vec::new();
        for (key, value) in &fields {
            if key == "updatedAt" {
                continue;
            }
            if let Some((name, kind)) = column(key) {
                assignments.push((name, written(kind, value)));
            }
        }
        let updated_at = fields
            .get("updatedAt")
            .filter(|at| !at.is_null())
            .map_or_else(|| Sql::Integer(store.now()), bind);
        assignments.push(("updated_at", updated_at));
        let set: Vec<String> = assignments
            .iter()
            .enumerate()
            .map(|(index, (name, _))| format!("{name} = ?{}", index + 2))
            .collect();
        let mut parameters = vec![bound(id)];
        parameters.extend(assignments.into_iter().map(|(_, value)| value));
        transaction.execute(
            &format!("UPDATE runs SET {} WHERE runs.id = ?1", set.join(", ")),
            rusqlite::params_from_iter(parameters),
        )?;
        read_run(transaction, "runs.id = ?1", &[bound(id)])
    })?;
    updated.ok_or_else(|| Thrown("Cannot read properties of undefined (reading 'id')".into()))
}

/// `attributeMirroredRun(db, runId, agentId)`: a mirrored run with no agent given one; whether it
/// was.
pub fn attribute_mirrored_run(store: &Store, run_id: &str, agent_id: &str) -> Outcome<bool> {
    store.write(|transaction| {
        Ok(transaction.execute(
            "UPDATE runs SET agent_id = ?1 WHERE (runs.id = ?2 AND runs.agent_id IS NULL)",
            [agent_id, run_id],
        )? > 0)
    })
}

/// `activeRunForItem(db, itemId)`: a queued or running run of the item.
pub fn active_run_for_item(store: &Store, item_id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        read_run(
            connection,
            "(runs.item_id = ?1 AND runs.status IN ('queued', 'running')) LIMIT 1",
            &[bound(item_id)],
        )
    })
}

/// `listActiveRuns(db)`: every queued or running run.
pub fn list_active_runs(store: &Store) -> Outcome<Value> {
    store.read(|connection| {
        Ok(Value::Array(
            all(
                connection,
                &format!(
                    "SELECT {} FROM runs WHERE runs.status IN ('queued', 'running')",
                    select_list()
                ),
                &[],
            )?
            .iter()
            .map(|row| run_of(row))
            .collect::<rusqlite::Result<_>>()?,
        ))
    })
}

/// `markRunSynced(db, runId, syncedSeq, syncedStatus)`: how far the record has heard of the run.
pub fn mark_run_synced(
    store: &Store,
    run_id: &str,
    synced_seq: &Value,
    synced_status: &Value,
) -> Outcome<()> {
    store.write(|transaction| {
        transaction.execute(
            "UPDATE runs SET synced_seq = ?1, synced_status = ?2 WHERE runs.id = ?3",
            rusqlite::params_from_iter([bind(synced_seq), bind(synced_status), bound(run_id)]),
        )?;
        Ok(())
    })
}

/// `runSyncBookmark(db, runId)`.
pub fn run_sync_bookmark(store: &Store, run_id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT synced_seq, synced_status FROM runs WHERE runs.id = ?1",
            &[bound(run_id)],
        )?
        .map(|row| serde_json::json!({ "syncedSeq": js(&row[0]), "syncedStatus": js(&row[1]) })))
    })
}
