//! What answers a module's reads on fd 6 (`modules/moduleItemRead.ts`'s `moduleItemReader`),
//! from the store, with the views `ipc/domainQueries.ts` builds: `ctx.runs()`
//! (`moduleRunsView`), `ctx.transitions()` (`moduleTransitionsView`), `ctx.readAttachment()`
//! and `ctx.commentOn()`'s check that a key names an item.
//!
//! Two reads are not answered here yet, and say so: `ctx.itemByKey()` (`moduleItemView`, which
//! is the item page's whole read, with the developer pack's pull-request target asked of the
//! forge) and `ctx.items()` (`moduleItemSummaries`, the board's read). The host hands a module
//! an `unavailable` answer as the failed read it is, so the module's own code decides what to do
//! without one; nothing is guessed. A run's `resultKey` is the result it reported: the developer
//! pack's reading of its own actions' answers (a review's verdict) is the pack's, and W5's.

use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine as _;
use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use super::context::js_number;
use super::rows::{Fallible, all, as_number, as_text, one, text};
use super::run_module::ItemReads;
use super::versions::{json_column, stored_snapshot};
use crate::ported::store::Store;

/// What `ctx.itemByKey()` and `ctx.items()` are told while this core cannot build their views.
const NOT_HERE: &str = "this read is not answered by EO's Rust core yet";

/// `moduleItemReader(db)`.
pub struct StoreReads {
    store: Arc<Store>,
}

impl StoreReads {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

/// The item a key names: its id, pipeline and version (`getItemByKey`).
struct Keyed {
    id: String,
    pipeline_id: Option<String>,
    version_id: Option<String>,
}

fn by_key(connection: &Connection, key: &str) -> Fallible<Option<Keyed>> {
    Ok(one(
        connection,
        "SELECT id, pipeline_id, pipeline_version_id FROM items WHERE key = ?1",
        &[text(key)],
    )?
    .map(|row| Keyed {
        id: as_text(&row[0]).unwrap_or_default(),
        pipeline_id: as_text(&row[1]),
        version_id: as_text(&row[2]),
    }))
}

/// `agentIndex(db)`: every agent's name by id.
fn agent_names(connection: &Connection) -> Fallible<HashMap<String, String>> {
    Ok(all(connection, "SELECT id, name FROM agents", &[])?
        .into_iter()
        .filter_map(|row| Some((as_text(&row[0])?, as_text(&row[1])?)))
        .collect())
}

/// `moduleStepNamer(db, item)`: a step id named as the item's own version names it, else as
/// the live row does, else null.
fn step_namer(
    connection: &Connection,
    item: &Keyed,
) -> Fallible<impl Fn(&Connection, &str) -> Fallible<Value>> {
    let mut bound: Option<Vec<serde_json::Map<String, Value>>> = None;
    if let (Some(pipeline), Some(version)) = (&item.pipeline_id, &item.version_id) {
        let current = one(
            connection,
            "SELECT current_version_id FROM pipelines WHERE id = ?1",
            &[text(pipeline)],
        )?
        .and_then(|row| as_text(&row[0]));
        if current.as_deref() != Some(version.as_str()) {
            bound = stored_snapshot(connection, &Sql::Text(version.clone()))?
                .map(|snapshot| snapshot.steps);
        }
    }
    Ok(
        move |connection: &Connection, id: &str| -> Fallible<Value> {
            let from_version = bound.as_ref().and_then(|steps| {
                steps
                    .iter()
                    .find(|step| step.get("id").and_then(Value::as_str) == Some(id))
                    .map(|step| step.get("name").cloned().unwrap_or(Value::Null))
            });
            let name = match from_version {
                Some(name) => name,
                None => one(
                    connection,
                    "SELECT name FROM pipeline_steps WHERE id = ?1",
                    &[text(id)],
                )?
                .and_then(|row| as_text(&row[0]))
                .map_or(Value::Null, Value::String),
            };
            Ok(json!({ "id": id, "name": name }))
        },
    )
}

fn number_or_null(value: &Sql) -> Value {
    as_number(value).map_or(Value::Null, js_number)
}

/// `reportedRunResultKey(run)`: the `result` the run answered with, or null.
fn reported_result_key(parsed: &Value) -> Value {
    match parsed.get("result") {
        Some(Value::String(key)) => Value::String(key.clone()),
        _ => Value::Null,
    }
}

impl ItemReads for StoreReads {
    fn read(&self, key: &str) -> Result<Value, String> {
        let _ = key;
        Err(NOT_HERE.to_owned())
    }

    fn exists(&self, key: &str) -> Result<bool, String> {
        self.store
            .read(|c| by_key(c, key).map(|item| item.is_some()))
    }

    fn runs(&self, key: &str) -> Result<Value, String> {
        self.store.read(|c| {
            let Some(item) = by_key(c, key)? else {
                return Ok(Value::Null);
            };
            let agents = agent_names(c)?;
            let name_step = step_namer(c, &item)?;
            let mut runs = Vec::new();
            for row in all(
                c,
                "SELECT id, step_id, action, agent_id, status, result, error, attempt, started_at, ended_at, cost_cents \
                 FROM runs WHERE item_id = ?1 ORDER BY id ASC",
                &[text(&item.id)],
            )? {
                let result = match &row[5] {
                    Sql::Null => Value::Null,
                    stored => json_column(stored)?,
                };
                // `parsedResultOf(run.result)`.
                let parsed = match &result {
                    Value::Object(fields) if fields.contains_key("parsed") => fields["parsed"].clone(),
                    other => other.clone(),
                };
                runs.push(json!({
                    "id": as_text(&row[0]),
                    "step": match as_text(&row[1]) { None => Value::Null, Some(step) => name_step(c, &step)? },
                    "action": as_text(&row[2]),
                    "agentName": match as_text(&row[3]) {
                        None => "EO".to_owned(),
                        Some(agent) => agents.get(&agent).cloned().unwrap_or_else(|| "unknown agent".to_owned()),
                    },
                    "status": as_text(&row[4]),
                    "resultKey": if result.is_null() { Value::Null } else { reported_result_key(&parsed) },
                    "answer": parsed,
                    "error": as_text(&row[6]),
                    "attempt": number_or_null(&row[7]),
                    "startedAt": number_or_null(&row[8]),
                    "endedAt": number_or_null(&row[9]),
                    "costCents": number_or_null(&row[10]),
                }));
            }
            Ok(Value::Array(runs))
        })
    }

    fn transitions(&self, key: &str) -> Result<Value, String> {
        self.store.read(|c| {
            let Some(item) = by_key(c, key)? else {
                return Ok(Value::Null);
            };
            let agents = agent_names(c)?;
            let name_step = step_namer(c, &item)?;
            let mut moves = Vec::new();
            for row in all(
                c,
                "SELECT from_step_id, to_step_id, actor, reason, ts FROM transitions WHERE item_id = ?1 ORDER BY ts ASC, id ASC",
                &[text(&item.id)],
            )? {
                let actor = as_text(&row[2]).unwrap_or_default();
                moves.push(json!({
                    "from": match as_text(&row[0]) { None => Value::Null, Some(step) => name_step(c, &step)? },
                    "to": name_step(c, &as_text(&row[1]).unwrap_or_default())?,
                    "actor": agents.get(&actor).cloned().unwrap_or(actor),
                    "reason": as_text(&row[3]),
                    "at": number_or_null(&row[4]),
                }));
            }
            Ok(Value::Array(moves))
        })
    }

    fn items(&self, project: Option<&str>, filter: &Value) -> Result<Value, String> {
        let _ = (project, filter);
        Err(NOT_HERE.to_owned())
    }

    fn attachment(&self, id: &str) -> Result<Value, String> {
        let found = self.store.read(|c| {
            one(
                c,
                "SELECT id, storage_path, name, mime_type FROM attachments WHERE id = ?1",
                &[text(id)],
            )
        })?;
        let Some(row) = found else {
            return Ok(json!({ "attachment": null }));
        };
        let name = as_text(&row[2]).unwrap_or_default();
        let Ok(content) = std::fs::read(as_text(&row[1]).unwrap_or_default()) else {
            return Ok(
                json!({ "refused": format!("{name} can no longer be read from this machine.") }),
            );
        };
        Ok(json!({
            "attachment": {
                "id": as_text(&row[0]),
                "name": name,
                "mimeType": as_text(&row[3]),
                "size": content.len(),
                "content": base64::engine::general_purpose::STANDARD.encode(&content),
            },
        }))
    }
}
