//! `memoriesRepo.ts` (EO-478): the one module that writes `memories`, and the reads the core's
//! memory asks of it. Every write keeps what was there before it: an edit retires the old row and
//! inserts a new one, a retirement only stamps `retired_at`, a restore only clears it, and a note
//! that replaces entries retires them as `superseded` in the transaction that writes it (EO-594).
//! Nothing here deletes a row. The full-text index follows the table by its own triggers.
//!
//! The organisation's halves (`recordMemories`, `listMemoriesUpdatedSince`, `readProjectMemories`,
//! `writeArrivedMemory`) and `unwrittenReviewNotes` (S10b's quiet chats) stay Node's.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::sql::{all, bind, boolean, bound, first, js, json_text, marks};
use crate::core::store::{Outcome, Store, refuse};

use super::{arg, or_undefined, text};

/// `MEMORY_SCOPE_KINDS`, in their order.
const SCOPE_KINDS: [&str; 3] = ["project", "workspace", "container"];

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getMemory" => store.read(|c| get_memory(c, text(args, 0)).map(or_undefined)),
        "listMemories" => store.read(|c| {
            let include = arg(args, 1)["includeRetired"].as_bool() == Some(true);
            list_memories(c, arg(args, 0), include).map(Value::Array)
        }),
        "activeMemoriesIn" => store.read(|c| active_memories_in(c, arg(args, 0)).map(Value::Array)),
        "countActiveMemories" => store.read(|c| count_active_memories(c, arg(args, 0))),
        "containerScopeProjectId" => store.read(|c| {
            container_scope_project_id(c, text(args, 0))
                .map(|found| or_undefined(found.map(|id| id.map_or(Value::Null, Value::String))))
        }),
        "memoryScopeProjectId" => store.read(|c| {
            memory_scope_project_id(c, arg(args, 0)).map(|id| id.map_or(Value::Null, Value::String))
        }),
        "memoryEntryProjectId" => store.read(|c| {
            memory_entry_project_id(c, text(args, 0))
                .map(|found| or_undefined(found.map(|id| id.map_or(Value::Null, Value::String))))
        }),
        "addMemory" => {
            let input = arg(args, 0).clone();
            let now = store.now();
            let id = store.new_id();
            store.write(|c| add_memory(c, &input, now, &id))
        }
        "supersedeProblem" => store.read(|c| {
            let ids: Vec<String> = strings(arg(args, 0));
            supersede_problem(c, &ids, arg(args, 1))
                .map(|problem| problem.map_or(Value::Null, Value::String))
        }),
        "noteMemory" => note_memory(store, arg(args, 0)),
        "editMemory" => {
            let now = args
                .get(3)
                .and_then(Value::as_i64)
                .unwrap_or_else(|| store.now());
            let id = store.new_id();
            let (entry, body, source) = (
                text(args, 0).to_owned(),
                text(args, 1).to_owned(),
                arg(args, 2).clone(),
            );
            store.write(|c| edit_memory(c, &entry, &body, &source, now, &id))
        }
        "retireMemory" => {
            let options = arg(args, 1).clone();
            let now = options["now"].as_i64().unwrap_or_else(|| store.now());
            let id = text(args, 0).to_owned();
            store.write(|c| retire_memory(c, &id, &options, now))
        }
        "restoreMemory" => {
            let now = args
                .get(1)
                .and_then(Value::as_i64)
                .unwrap_or_else(|| store.now());
            let id = text(args, 0).to_owned();
            store.write(|c| restore_memory(c, &id, now))
        }
        "lastDeliveredAt" => {
            store.read(|c| last_delivered_at(c, &strings(arg(args, 0)), text(args, 1)))
        }
        _ => return None,
    })
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

const COLUMNS: &str = "memories.id, memories.scope_kind, memories.scope_id, memories.body, memories.source_kind, \
     memories.source_person_id, memories.source_run_id, memories.source_item_id, memories.created_at, \
     memories.updated_at, memories.retired_at, memories.retired_reason, memories.consolidation_id, \
     memories.extracted, memories.contradicts_repository_file, memories.project_id, memories.replaces_id, \
     memories.superseded_ids";

/// `toView(row)`: a `MemoryEntryView`.
fn view_of(row: &[Sql]) -> Value {
    let source = if matches!(&row[4], Sql::Text(kind) if kind == "run") {
        let mut source = json!({ "type": "run", "runId": js(&row[6]), "itemId": js(&row[7]) });
        if boolean(&row[13]) {
            source["extracted"] = json!(true);
        }
        source
    } else {
        json!({ "type": "person", "personId": js(&row[5]) })
    };
    json!({
        "id": js(&row[0]),
        "scope": { "kind": js(&row[1]), "id": js(&row[2]) },
        "body": js(&row[3]),
        "source": source,
        "createdAt": js(&row[8]),
        "updatedAt": js(&row[9]),
        "retiredAt": js(&row[10]),
        "retiredReason": js(&row[11]),
        "consolidationId": js(&row[12]),
        "contradictsRepositoryFile": boolean(&row[14]),
    })
}

fn views(connection: &Connection, rest: &str, parameters: &[Sql]) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        &format!("SELECT {COLUMNS} FROM memories {rest}"),
        parameters,
    )?
    .iter()
    .map(|row| view_of(row))
    .collect())
}

/// `getMemory(db, id)`.
pub fn get_memory(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    Ok(first(
        connection,
        &format!("SELECT {COLUMNS} FROM memories WHERE memories.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| view_of(&row)))
}

fn scope_parts(scope: &Value) -> (Sql, Sql) {
    (bind(&scope["kind"]), bind(&scope["id"]))
}

/// `listMemories(db, scope, { includeRetired })`: the active entries newest first, then the
/// retired ones most recently retired first.
pub fn list_memories(
    connection: &Connection,
    scope: &Value,
    include_retired: bool,
) -> rusqlite::Result<Vec<Value>> {
    let (kind, id) = scope_parts(scope);
    let mut found = views(
        connection,
        "WHERE (memories.scope_kind = ?1 AND memories.scope_id = ?2) AND memories.retired_at IS NULL \
         ORDER BY memories.created_at DESC, memories.id DESC",
        &[kind.clone(), id.clone()],
    )?;
    if include_retired {
        found.extend(views(
            connection,
            "WHERE (memories.scope_kind = ?1 AND memories.scope_id = ?2) AND memories.retired_at IS NOT NULL \
             ORDER BY memories.retired_at DESC, memories.id DESC",
            &[kind, id],
        )?);
    }
    Ok(found)
}

/// `activeMemoriesIn(db, scopes)`: the active entries of several scopes, newest first.
pub fn active_memories_in(connection: &Connection, scopes: &Value) -> rusqlite::Result<Vec<Value>> {
    let scopes = scopes.as_array().cloned().unwrap_or_default();
    if scopes.is_empty() {
        return Ok(Vec::new());
    }
    let mut clauses = Vec::new();
    let mut parameters = Vec::new();
    for kind in SCOPE_KINDS {
        let ids: Vec<Sql> = scopes
            .iter()
            .filter(|scope| scope["kind"].as_str() == Some(kind))
            .map(|scope| bind(&scope["id"]))
            .collect();
        if ids.is_empty() {
            continue;
        }
        parameters.push(bound(kind));
        let at = parameters.len();
        let count = ids.len();
        parameters.extend(ids);
        clauses.push(format!(
            "(memories.scope_kind = ?{at} AND memories.scope_id IN {})",
            marks(at + 1, count)
        ));
    }
    if clauses.is_empty() {
        // drizzle's `or()` of nothing leaves the retired filter alone.
        return views(
            connection,
            "WHERE memories.retired_at IS NULL ORDER BY memories.created_at DESC, memories.id DESC",
            &[],
        );
    }
    views(
        connection,
        &format!(
            "WHERE (memories.retired_at IS NULL AND ({})) ORDER BY memories.created_at DESC, memories.id DESC",
            clauses.join(" OR ")
        ),
        &parameters,
    )
}

/// `countActiveMemories(db, scope)`.
pub fn count_active_memories(connection: &Connection, scope: &Value) -> rusqlite::Result<Value> {
    let (kind, id) = scope_parts(scope);
    let row = first(
        connection,
        "SELECT count(*) FROM memories WHERE (memories.scope_kind = ?1 AND memories.scope_id = ?2) AND memories.retired_at IS NULL",
        &[kind, id],
    )?;
    Ok(row.map_or(json!(0), |row| js(&row[0])))
}

fn project_exists(connection: &Connection, project_id: &str) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        "SELECT id FROM projects WHERE projects.id = ?1",
        &[bound(project_id)],
    )?
    .is_some())
}

/// `containerScopeProjectId(db, containerId)`: `None` where no container item has the id, else
/// its project (`None` inside for none).
pub fn container_scope_project_id(
    connection: &Connection,
    container_id: &str,
) -> rusqlite::Result<Option<Option<String>>> {
    let Some(row) = first(
        connection,
        "SELECT items.project_id, item_types.container FROM items INNER JOIN item_types ON item_types.id = items.type_id \
         WHERE items.id = ?1",
        &[bound(container_id)],
    )?
    else {
        return Ok(None);
    };
    if !boolean(&row[1]) {
        return Ok(None);
    }
    Ok(Some(crate::core::store::sql::text(&row[0])))
}

fn scope_exists(
    connection: &Connection,
    scope: &Value,
    project_id: Option<&str>,
) -> rusqlite::Result<bool> {
    let id = scope["id"].as_str().unwrap_or_default();
    match scope["kind"].as_str() {
        Some("project") => project_exists(connection, id),
        Some("container") => Ok(container_scope_project_id(connection, id)?.is_some()),
        _ => {
            if first(
                connection,
                "SELECT id FROM workspaces WHERE workspaces.id = ?1",
                &[bound(id)],
            )?
            .is_some()
            {
                return Ok(true);
            }
            match project_id {
                Some(project) => project_exists(connection, project),
                None => Ok(false),
            }
        }
    }
}

/// `memoryScopeProjectId(db, scope)`.
pub fn memory_scope_project_id(
    connection: &Connection,
    scope: &Value,
) -> rusqlite::Result<Option<String>> {
    let id = scope["id"].as_str().unwrap_or_default();
    match scope["kind"].as_str() {
        Some("project") => return Ok(Some(id.to_owned())),
        Some("container") => return Ok(container_scope_project_id(connection, id)?.flatten()),
        _ => {}
    }
    if let Some(row) = first(
        connection,
        "SELECT project_id FROM workspaces WHERE workspaces.id = ?1",
        &[bound(id)],
    )? {
        return Ok(crate::core::store::sql::text(&row[0]));
    }
    let (kind, id) = scope_parts(scope);
    Ok(first(
        connection,
        "SELECT project_id FROM memories WHERE (memories.scope_kind = ?1 AND memories.scope_id = ?2) \
         AND memories.project_id IS NOT NULL LIMIT 1",
        &[kind, id],
    )?
    .and_then(|row| crate::core::store::sql::text(&row[0])))
}

/// `memoryEntryProjectId(db, id)`: `None` where there is no such entry.
pub fn memory_entry_project_id(
    connection: &Connection,
    id: &str,
) -> rusqlite::Result<Option<Option<String>>> {
    let Some(row) = first(
        connection,
        "SELECT scope_kind, scope_id, project_id FROM memories WHERE memories.id = ?1",
        &[bound(id)],
    )?
    else {
        return Ok(None);
    };
    let scope_id = crate::core::store::sql::text(&row[1]).unwrap_or_default();
    let project = crate::core::store::sql::text(&row[2]);
    match crate::core::store::sql::text(&row[0]).as_deref() {
        Some("project") => Ok(Some(Some(scope_id))),
        Some("container") => Ok(Some(
            container_scope_project_id(connection, &scope_id)?
                .flatten()
                .or(project),
        )),
        _ => match first(
            connection,
            "SELECT project_id FROM workspaces WHERE workspaces.id = ?1",
            &[bound(&scope_id)],
        )? {
            Some(workspace) => Ok(Some(crate::core::store::sql::text(&workspace[0]))),
            None => Ok(Some(project)),
        },
    }
}

/// `body.trim()`, as JavaScript trims.
fn js_trim(body: &str) -> &str {
    crate::ported::js_trim(body)
}

fn refused(problem: impl Into<String>) -> Value {
    json!({ "ok": false, "problem": problem.into() })
}

/// The source's four columns and `extracted` (`sourceColumns`).
fn source_columns(source: &Value) -> [Sql; 5] {
    if source["type"].as_str() == Some("run") {
        [
            bound("run"),
            Sql::Null,
            bind(&source["runId"]),
            bind(&source["itemId"]),
            Sql::Integer(i64::from(source["extracted"] == json!(true))),
        ]
    } else {
        [
            bound("person"),
            bind(&source["personId"]),
            Sql::Null,
            Sql::Null,
            Sql::Integer(0),
        ]
    }
}

/// `writeArrivedMemory(db, entry)` (EO-482), answered by name from `record::answers` (W8 C1;
/// held to the TypeScript by `ported-device-record.json`): an entry as another database holds it, the same row
/// by id with every column as it arrived. Newer wins — a row already here that changed later than
/// the one arriving is kept — and which version an edit replaced, and the entries a note
/// superseded, are kept where the arriving row does not say (EO-545, EO-594).
pub fn write_arrived_memory(connection: &Connection, entry: &Value) -> rusqlite::Result<()> {
    let [kind, person, run, item, extracted] = source_columns(&entry["source"]);
    let replaces = entry
        .get("replacesId")
        .filter(|id| !crate::core::unported::is_undefined(id))
        .map_or(Sql::Null, bind);
    let superseded = Value::Array(
        entry
            .get("supersededIds")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
    );
    connection.execute(
        "INSERT INTO memories (id, scope_kind, scope_id, body, source_kind, source_person_id, source_run_id, \
         source_item_id, created_at, updated_at, retired_at, retired_reason, consolidation_id, extracted, \
         contradicts_repository_file, project_id, replaces_id, superseded_ids) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18) \
         ON CONFLICT (id) DO UPDATE SET scope_kind = excluded.scope_kind, scope_id = excluded.scope_id, \
         body = excluded.body, source_kind = excluded.source_kind, source_person_id = excluded.source_person_id, \
         source_run_id = excluded.source_run_id, source_item_id = excluded.source_item_id, \
         created_at = excluded.created_at, updated_at = excluded.updated_at, retired_at = excluded.retired_at, \
         retired_reason = excluded.retired_reason, consolidation_id = excluded.consolidation_id, \
         extracted = excluded.extracted, contradicts_repository_file = excluded.contradicts_repository_file, \
         project_id = excluded.project_id, replaces_id = coalesce(excluded.replaces_id, memories.replaces_id), \
         superseded_ids = case when excluded.superseded_ids = '[]' then memories.superseded_ids \
         else excluded.superseded_ids end WHERE excluded.updated_at >= memories.updated_at",
        rusqlite::params_from_iter([
            bind(&entry["id"]),
            bind(&entry["scope"]["kind"]),
            bind(&entry["scope"]["id"]),
            bind(&entry["body"]),
            kind,
            person,
            run,
            item,
            bind(&entry["createdAt"]),
            bind(&entry["updatedAt"]),
            bind(&entry["retiredAt"]),
            bind(&entry["retiredReason"]),
            bind(&entry["consolidationId"]),
            extracted,
            Sql::Integer(i64::from(entry["contradictsRepositoryFile"] == json!(true))),
            bind(&entry["projectId"]),
            replaces,
            json_text(&superseded),
        ]),
    )?;
    Ok(())
}

/// A JavaScript number given as a column value.
fn at_of(value: &Value) -> Option<i64> {
    value.as_f64().map(|number| number as i64)
}

/// `addMemory(db, input)`: one active entry written, or why not. `now` and `id` stand in for
/// `Date.now()` and `uuidv7()` where the input names neither.
pub fn add_memory(
    connection: &Connection,
    input: &Value,
    now: i64,
    id: &str,
) -> rusqlite::Result<Value> {
    let body = js_trim(input["body"].as_str().unwrap_or_default()).to_owned();
    if body.is_empty() {
        return Ok(refused("A memory entry needs something to say."));
    }
    let scope = &input["scope"];
    let project_given = input["projectId"].as_str();
    if !scope_exists(connection, scope, project_given)? {
        return Ok(refused(format!(
            "No {} has the id \"{}\".",
            scope["kind"].as_str().unwrap_or_default(),
            scope["id"].as_str().unwrap_or_default()
        )));
    }
    if let Some(chosen) = input["id"].as_str()
        && get_memory(connection, chosen)?.is_some()
    {
        return Ok(refused(format!(
            "A memory entry already has the id \"{chosen}\", so nothing was written."
        )));
    }
    let at = input.get("now").and_then(at_of).unwrap_or(now);
    let id = input["id"].as_str().unwrap_or(id).to_owned();
    let created = input.get("createdAt").and_then(at_of).unwrap_or(at).min(at);
    let project_id = match project_given {
        Some(project) => Some(project.to_owned()),
        None => memory_scope_project_id(connection, scope)?,
    };
    let superseded = Value::Array(
        strings(&input["supersededIds"])
            .into_iter()
            .map(Value::String)
            .collect(),
    );
    let [kind, person, run, item, extracted] = source_columns(&input["source"]);
    connection.execute(
        "INSERT INTO memories (id, scope_kind, scope_id, body, source_kind, source_person_id, source_run_id, \
         source_item_id, created_at, updated_at, retired_at, retired_reason, consolidation_id, extracted, \
         contradicts_repository_file, project_id, replaces_id, superseded_ids) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, NULL, ?11, ?12, ?13, ?14, NULL, ?15)",
        rusqlite::params_from_iter([
            bound(&id),
            bind(&scope["kind"]),
            bind(&scope["id"]),
            bound(&body),
            kind,
            person,
            run,
            item,
            Sql::Integer(created),
            Sql::Integer(at),
            bind(&input["consolidationId"]),
            extracted,
            Sql::Integer(i64::from(input["contradictsRepositoryFile"] == json!(true))),
            project_id.map_or(Sql::Null, Sql::Text),
            json_text(&superseded),
        ]),
    )?;
    let entry = get_memory(connection, &id)?
        .ok_or_else(|| refuse("the entry just written is not there"))?;
    Ok(json!({ "ok": true, "entry": entry }))
}

/// `supersedeProblem(db, ids, scopes)`.
pub fn supersede_problem(
    connection: &Connection,
    ids: &[String],
    scopes: &Value,
) -> rusqlite::Result<Option<String>> {
    let scopes = scopes.as_array().cloned().unwrap_or_default();
    for id in ids {
        let Some(row) = first(
            connection,
            &format!("SELECT {COLUMNS} FROM memories WHERE memories.id = ?1"),
            &[bound(id)],
        )?
        else {
            return Ok(Some(format!(
                "No memory entry has the id \"{id}\", so the note naming it was not written."
            )));
        };
        if !matches!(row[10], Sql::Null) {
            return Ok(Some(format!(
                "The memory entry \"{id}\" is already retired, so there is nothing for the note to replace. The note was not written."
            )));
        }
        if !matches!(&row[4], Sql::Text(kind) if kind == "run") {
            return Ok(Some(format!(
                "The memory entry \"{id}\" was written by a person, and a note never replaces a person's entry. The note was not written; leave it out of `replaces`, and say in the note's text what is true now."
            )));
        }
        let (kind, scope_id) = (js(&row[1]), js(&row[2]));
        if !scopes
            .iter()
            .any(|scope| scope["kind"] == kind && scope["id"] == scope_id)
        {
            return Ok(Some(format!(
                "The memory entry \"{id}\" is not in a scope this run works in, so the note may not replace it. The note was not written."
            )));
        }
    }
    Ok(None)
}

/// `noteMemory(db, input)`: an agent's note, retiring the entries it replaces in one transaction.
pub fn note_memory(store: &Store, input: &Value) -> Outcome<Value> {
    let now = store.now();
    let id = store.new_id();
    let replaces = strings(&input["replaces"]);
    if replaces.is_empty() {
        return store.write(|c| add_memory(c, input, now, &id));
    }
    store.write(|c| {
        if let Some(problem) = supersede_problem(c, &replaces, &input["scopes"])? {
            return Ok(refused(problem));
        }
        let mut with = input.clone();
        with["supersededIds"] = Value::Array(replaces.iter().cloned().map(Value::String).collect());
        let written = add_memory(c, &with, now, &id)?;
        if written["ok"] != json!(true) {
            return Ok(written);
        }
        let at = written["entry"]["updatedAt"].as_i64().unwrap_or(now);
        let parameters: Vec<Sql> = std::iter::once(Sql::Integer(at))
            .chain(replaces.iter().map(|id| bound(id)))
            .collect();
        c.execute(
            &format!(
                "UPDATE memories SET retired_at = ?1, retired_reason = 'superseded', updated_at = ?1 WHERE memories.id IN {}",
                marks(2, replaces.len())
            ),
            rusqlite::params_from_iter(parameters),
        )?;
        Ok(written)
    })
}

/// `editMemory(db, id, body, source, now)`.
pub fn edit_memory(
    connection: &Connection,
    id: &str,
    body: &str,
    source: &Value,
    now: i64,
    new_id: &str,
) -> rusqlite::Result<Value> {
    let trimmed = js_trim(body);
    if trimmed.is_empty() {
        return Ok(refused("A memory entry needs something to say."));
    }
    let Some(current) = first(
        connection,
        &format!("SELECT {COLUMNS} FROM memories WHERE memories.id = ?1"),
        &[bound(id)],
    )?
    else {
        return Ok(refused(format!("No memory entry has the id \"{id}\".")));
    };
    if !matches!(current[10], Sql::Null) {
        return Ok(refused(
            "That entry is retired. Restore it before editing it.",
        ));
    }
    connection.execute(
        "UPDATE memories SET retired_at = ?1, retired_reason = 'edited', updated_at = ?1 WHERE memories.id = ?2",
        rusqlite::params![now, id],
    )?;
    let [kind, person, run, item, extracted] = source_columns(source);
    connection.execute(
        "INSERT INTO memories (id, scope_kind, scope_id, body, source_kind, source_person_id, source_run_id, \
         source_item_id, created_at, updated_at, retired_at, retired_reason, consolidation_id, extracted, \
         contradicts_repository_file, project_id, replaces_id, superseded_ids) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, NULL, NULL, NULL, ?10, 0, ?11, ?12, '[]')",
        rusqlite::params_from_iter([
            bound(new_id),
            current[1].clone(),
            current[2].clone(),
            bound(trimmed),
            kind,
            person,
            run,
            item,
            Sql::Integer(now),
            extracted,
            current[15].clone(),
            bound(id),
        ]),
    )?;
    let entry = get_memory(connection, new_id)?
        .ok_or_else(|| refuse("the entry just written is not there"))?;
    Ok(json!({ "ok": true, "entry": entry }))
}

/// `retireMemory(db, id, { reason, consolidationId, now })`.
pub fn retire_memory(
    connection: &Connection,
    id: &str,
    options: &Value,
    now: i64,
) -> rusqlite::Result<Value> {
    let Some(current) = get_memory(connection, id)? else {
        return Ok(refused(format!("No memory entry has the id \"{id}\".")));
    };
    if !current["retiredAt"].is_null() {
        return Ok(refused("That entry is already retired."));
    }
    let reason = options["reason"].as_str().unwrap_or("retired");
    if options
        .get("consolidationId")
        .is_some_and(|given| !crate::core::unported::is_undefined(given))
    {
        connection.execute(
            "UPDATE memories SET retired_at = ?1, retired_reason = ?2, updated_at = ?1, consolidation_id = ?3 WHERE memories.id = ?4",
            rusqlite::params_from_iter([Sql::Integer(now), bound(reason), bind(&options["consolidationId"]), bound(id)]),
        )?;
    } else {
        connection.execute(
            "UPDATE memories SET retired_at = ?1, retired_reason = ?2, updated_at = ?1 WHERE memories.id = ?3",
            rusqlite::params![now, reason, id],
        )?;
    }
    let entry =
        get_memory(connection, id)?.ok_or_else(|| refuse("the entry just retired is not there"))?;
    Ok(json!({ "ok": true, "entry": entry }))
}

/// `restoreMemory(db, id, now)`.
pub fn restore_memory(connection: &Connection, id: &str, now: i64) -> rusqlite::Result<Value> {
    let Some(current) = get_memory(connection, id)? else {
        return Ok(refused(format!("No memory entry has the id \"{id}\".")));
    };
    if current["retiredAt"].is_null() {
        return Ok(refused("That entry is not retired."));
    }
    connection.execute(
        "UPDATE memories SET retired_at = NULL, retired_reason = NULL, updated_at = ?1 WHERE memories.id = ?2",
        rusqlite::params![now, id],
    )?;
    let entry = get_memory(connection, id)?
        .ok_or_else(|| refuse("the entry just restored is not there"))?;
    Ok(json!({ "ok": true, "entry": entry }))
}

/// `lastDeliveredAt(db, entryIds, runId)` (`memoryUseRepo.ts`): when each entry was last given to
/// a run other than this one, as a `Map` marker.
pub fn last_delivered_at(
    connection: &Connection,
    entry_ids: &[String],
    run_id: &str,
) -> rusqlite::Result<Value> {
    if entry_ids.is_empty() {
        return Ok(json!({ "$map": [] }));
    }
    let given = Value::Array(entry_ids.iter().cloned().map(Value::String).collect()).to_string();
    let rows = all(
        connection,
        "with events as materialized (
      select run_id, ts, payload from run_events where type = 'memory_delivered'
    )
    select given.value as \"id\", max(e.ts) as \"at\"
    from events e
    join json_each(e.payload, '$.entryIds') given
    where e.run_id <> ?1
      and given.value in (select value from json_each(?2))
    group by given.value",
        &[bound(run_id), bound(&given)],
    )?;
    Ok(
        json!({ "$map": rows.iter().map(|row| json!([js(&row[0]), js(&row[1])])).collect::<Vec<_>>() }),
    )
}
