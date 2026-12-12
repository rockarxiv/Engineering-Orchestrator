//! A person's memory writes and the reads around them (`ipc/memoryCommands.ts`, EO-478, EO-482,
//! EO-545): `memory:add`, `memory:edit`, `memory:retire`, `memory:restore`, `memory:get` and
//! `memory:restoreConsolidation`.
//!
//! Each write goes to the record that holds the scope's project (`recordHoldingMemoryOf`,
//! `record/deviceRecord.ts`): the organisation's for a project somebody moved there, asked
//! through the device record the supervisor installed; this database for anything else, as the
//! local record's `applyMemoryWrite(db, request, A_PERSON)`, a throw there answered as the
//! sentence the local record answers it with. Reading is always from this database.

use serde_json::{Map, Value, json};

use crate::core::channels::checks::Checked;
use crate::core::repo;
use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::{expected, js_trim, object};

/// `MEMORY_SCOPE_KINDS`.
const SCOPE_KINDS: [&str; 3] = ["project", "workspace", "container"];

/// `MAX_MEMORY_ENTRY_CHARS`.
const MAX_MEMORY_ENTRY_CHARS: usize = 4_000;

/// `A_PERSON`: nobody in particular, on a solo installation.
fn a_person() -> Value {
    json!({ "type": "person", "personId": null })
}

/// `z.string().min(1)`, its issue pushed.
fn id_field(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(id)) if id.is_empty() => {
            issues.push("Too small: expected string to have >=1 characters".into());
            None
        }
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `MemoryScopeSchema`: `{ kind, id }`, nothing else kept.
fn scope_field(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<Value> {
    let Some(Value::Object(scope)) = fields.get("scope") else {
        issues.push(expected("object", fields.get("scope")));
        return None;
    };
    let kind = match scope.get("kind") {
        Some(Value::String(kind)) if SCOPE_KINDS.contains(&kind.as_str()) => Some(kind.clone()),
        _ => {
            issues.push(
                "Invalid option: expected one of \"project\"|\"workspace\"|\"container\"".into(),
            );
            None
        }
    };
    let id = id_field(scope, "id", issues);
    kind.zip(id)
        .map(|(kind, id)| json!({ "kind": kind, "id": id }))
}

/// `MemoryBodySchema`: `z.string().trim().min(1).max(4000)`, trimmed.
fn body_field(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<String> {
    let Some(Value::String(body)) = fields.get("body") else {
        issues.push(expected("string", fields.get("body")));
        return None;
    };
    let trimmed = js_trim(body);
    let length = trimmed.encode_utf16().count();
    if length < 1 {
        issues.push("Too small: expected string to have >=1 characters".into());
        return None;
    }
    if length > MAX_MEMORY_ENTRY_CHARS {
        issues.push(format!(
            "Too big: expected string to have <={MAX_MEMORY_ENTRY_CHARS} characters"
        ));
        return None;
    }
    Some(trimmed.to_owned())
}

fn checked<T>(value: Option<T>, issues: Vec<String>) -> Checked<T> {
    match value {
        Some(value) if issues.is_empty() => Ok(value),
        _ => Err(issues),
    }
}

/// `MemoryAddRequestSchema`: the write it asks for.
pub fn add_request(payload: Option<&Value>) -> Checked<Value> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let scope = scope_field(fields, &mut issues);
    let body = body_field(fields, &mut issues);
    checked(
        scope
            .zip(body)
            .map(|(scope, body)| json!({ "op": "add", "scope": scope, "body": body })),
        issues,
    )
}

/// `MemoryEditRequestSchema`.
pub fn edit_request(payload: Option<&Value>) -> Checked<Value> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = id_field(fields, "id", &mut issues);
    let body = body_field(fields, &mut issues);
    checked(
        id.zip(body)
            .map(|(id, body)| json!({ "op": "edit", "id": id, "body": body })),
        issues,
    )
}

/// `MemoryEntryRequestSchema`, for `op`.
pub fn entry_request(payload: Option<&Value>, op: &str) -> Checked<Value> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = id_field(fields, "id", &mut issues);
    checked(id.map(|id| json!({ "op": op, "id": id })), issues)
}

/// `memory:get`'s `{ id }`.
pub fn get_request(payload: Option<&Value>) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = id_field(fields, "id", &mut issues);
    checked(id, issues)
}

/// `MemoryRestoreConsolidationRequestSchema`.
pub fn restore_consolidation_request(payload: Option<&Value>) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = id_field(fields, "consolidationId", &mut issues);
    checked(id, issues)
}

/// `projectMovedToTheRecord(db, projectId)`: a project somebody moved to an organisation's record.
fn moved_to_the_record(store: &Store, project_id: &Value) -> Outcome<bool> {
    let Value::String(project_id) = project_id else {
        return Ok(false);
    };
    Ok(store
        .read(|connection| repo::projects::get_project(connection, project_id))?
        .is_some_and(|project| !project["managedAt"].is_null()))
}

/// `recordHoldingMemoryOf(projectId)`: the device record where the organisation's holds it, none
/// where this database does.
fn remote_holding(
    store: &Store,
    project_id: &Value,
) -> Outcome<Option<crate::core::record::device_record::CoreDeviceRecord>> {
    let Some(record) = crate::core::record::device_record::installed() else {
        return Ok(None);
    };
    if record.is_the_record() || !moved_to_the_record(store, project_id)? {
        return Ok(None);
    }
    Ok(Some(record))
}

/// `projectOfWrite(request)`: the scope's project for an add, the entry's for the rest.
fn project_of_write(store: &Store, request: &Value) -> Outcome<Value> {
    store.read(|connection| {
        let project = if request["op"] == "add" {
            repo::memories::memory_scope_project_id(connection, &request["scope"])?
        } else {
            repo::memories::memory_entry_project_id(
                connection,
                request["id"].as_str().unwrap_or_default(),
            )?
            .flatten()
        };
        Ok(project.map_or(Value::Null, Value::String))
    })
}

/// `applyMemoryWrite(db, request, A_PERSON)` in one transaction, as the local record makes it.
fn apply_locally(store: &Store, request: &Value) -> Outcome<Value> {
    let now = store.now();
    let id = request["id"].as_str().unwrap_or_default().to_owned();
    let written = match request["op"].as_str() {
        Some("add") => {
            let new_id = store.new_id();
            let input =
                json!({ "scope": request["scope"], "body": request["body"], "source": a_person() });
            store.write(|connection| repo::memories::add_memory(connection, &input, now, &new_id))
        }
        Some("edit") => {
            let new_id = store.new_id();
            let body = request["body"].as_str().unwrap_or_default().to_owned();
            store.write(|connection| {
                repo::memories::edit_memory(connection, &id, &body, &a_person(), now, &new_id)
            })
        }
        Some("retire") => store.write(|connection| {
            repo::memories::retire_memory(connection, &id, &json!({ "reason": "retired" }), now)
        }),
        _ => store.write(|connection| repo::memories::restore_memory(connection, &id, now)),
    };
    Ok(written.unwrap_or_else(|Thrown(error)| {
        json!({ "ok": false, "problem": format!("EO could not write that memory entry: {error}") })
    }))
}

/// `record.writeMemory(request)`: on the record holding the entry's project.
pub async fn write(store: &Store, request: Value) -> Outcome<Value> {
    let project = project_of_write(store, &request)?;
    match remote_holding(store, &project)? {
        Some(record) => record.write_memory(&request).await,
        None => apply_locally(store, &request),
    }
}

/// `getMemoryCommand(db, record, { id })`: the entry with its history, and the consolidations of
/// its scope that wrote and retired it.
pub async fn get(
    store: &Store,
    doors: &dyn crate::core::channels::live::Doors,
    id: String,
) -> Outcome<Value> {
    let history = store
        .read(|connection| {
            Ok(crate::ported::knowledge::memory_entry_history(
                connection, &id,
            ))
        })?
        .map_err(Thrown)?;
    let Some((entry, replaced, superseded)) = history else {
        return Ok(
            json!({ "ok": false, "problem": format!("No memory entry has the id \"{id}\".") }),
        );
    };
    let scope = json!({ "kind": entry["scope"]["kind"], "id": entry["scope"]["id"] });
    let consolidations =
        crate::core::channels::commands::scope_consolidations(store, doors, &scope).await?;
    let holds = |list: &str, consolidation: &Value| {
        consolidation[list]
            .as_array()
            .is_some_and(|ids| ids.contains(&entry["id"]))
    };
    let produced_by = consolidations
        .iter()
        .find(|consolidation| holds("writtenIds", consolidation))
        .cloned()
        .unwrap_or(Value::Null);
    let retired_by = consolidations
        .iter()
        .find(|consolidation| holds("retiredIds", consolidation))
        .cloned()
        .unwrap_or(Value::Null);
    Ok(json!({
        "ok": true,
        "entry": entry,
        "replaced": replaced,
        "superseded": superseded,
        "producedBy": produced_by,
        "retiredBy": retired_by,
    }))
}

/// `restoreConsolidation(db, id)` (EO-480): what it retired active again (and what a skill it
/// proposed took), what it wrote retired, in one transaction.
fn restore_consolidation_locally(store: &Store, id: &str) -> Outcome<Value> {
    let now = store.now();
    store.write(|connection| {
        let refused = |problem: &str| json!({ "ok": false, "problem": problem });
        let Some(consolidation) = repo::consolidations::get_consolidation(connection, id)? else {
            return Ok(refused(&format!("No consolidation has the id \"{id}\".")));
        };
        match consolidation["status"].as_str() {
            Some("restored") => return Ok(refused("That consolidation has already been restored.")),
            Some("succeeded") => {}
            _ => {
                return Ok(refused(
                    "That consolidation changed nothing, so there is nothing to restore.",
                ));
            }
        }
        let ids = |list: &str| -> Vec<String> {
            consolidation[list]
                .as_array()
                .map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default()
        };
        let mut restored = 0;
        let mut retired = 0;
        let mut changed: Vec<String> = Vec::new();
        for entry_id in ids("retiredIds") {
            let entry = repo::memories::get_memory(connection, &entry_id)?;
            let Some(entry) = entry else { continue };
            if entry["retiredAt"].is_null() || entry["retiredReason"] != "consolidated" {
                continue;
            }
            if repo::memories::restore_memory(connection, &entry_id, now)?["ok"] == true {
                restored += 1;
                changed.push(entry_id);
            }
        }
        let wrote = ids("writtenIds");
        let moved: Vec<String> = {
            let mut statement = connection.prepare(
                "SELECT memories.id FROM memories WHERE (memories.consolidation_id = ?1 AND memories.retired_reason = 'moved_to_skill')",
            )?;
            let rows = statement.query_map([id], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for entry_id in moved {
            if wrote.contains(&entry_id) {
                continue;
            }
            if repo::memories::restore_memory(connection, &entry_id, now)?["ok"] == true {
                restored += 1;
                changed.push(entry_id);
            }
        }
        for entry_id in wrote {
            let Some(entry) = repo::memories::get_memory(connection, &entry_id)? else {
                continue;
            };
            if !entry["retiredAt"].is_null() {
                continue;
            }
            let options = json!({ "reason": "retired" });
            if repo::memories::retire_memory(connection, &entry_id, &options, now)?["ok"] == true {
                retired += 1;
                changed.push(entry_id);
            }
        }
        connection.execute(
            "UPDATE memory_consolidations SET status = 'restored', restored_at = ?1 WHERE memory_consolidations.id = ?2",
            rusqlite::params![now, id],
        )?;
        let consolidation = repo::consolidations::get_consolidation(connection, id)?;
        Ok(json!({
            "ok": true,
            "consolidation": consolidation,
            "restored": restored,
            "retired": retired,
            "changedIds": changed,
        }))
    })
}

/// `record.restoreMemoryConsolidation(consolidationId)`: a consolidation this database holds on
/// the record holding its scope's project; any other on the organisation's record where this
/// desktop has one.
pub async fn restore_consolidation(store: &Store, id: String) -> Outcome<Value> {
    let held = store.read(|connection| repo::consolidations::get_consolidation(connection, &id))?;
    let record = crate::core::record::device_record::installed();
    let remote = match &held {
        Some(held) => {
            let project = store.read(|connection| {
                repo::memories::memory_scope_project_id(connection, &held["scope"])
            })?;
            remote_holding(store, &project.map_or(Value::Null, Value::String))?
        }
        None => record.filter(|record| !record.is_the_record() && record.linked()),
    };
    match remote {
        Some(record) => record.restore_memory_consolidation(&json!(id)).await,
        None => restore_consolidation_locally(store, &id),
    }
}
