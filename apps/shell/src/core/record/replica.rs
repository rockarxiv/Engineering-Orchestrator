//! The replica's writers: what the drain (`drain.rs`) and the remote record write into this
//! database when the record says something (EO-324, EO-325, EO-329, EO-456, EO-476, EO-534,
//! EO-702), each a port of the `db/repos` function it is named for:
//!
//! - `projectsRepo.ts`'s `upsertReplicaProject`; `itemTypesRepo.ts`'s `upsertReplicaItemType`,
//!   `getItemType` and `resolveItemType`; `replicaRepo.ts`'s `upsertReplicaItem` (with
//!   `peopleRepo.ts`'s `ensurePerson`, `itemOriginsRepo.ts`'s `keepArrivedOrigin` and
//!   `itemDepsRepo.ts`'s `keepArrivedWaits`) and `setReplicaAssignee`;
//! - `projectMoveRepo.ts`'s `upsertReplicaPipeline` and its versions;
//! - `gallery/templateUpdates.ts`'s `heldByTheRecord` and `retireObsoleteHold`;
//! - `agentsRepo.ts`'s `recordStampOf`; `itemWatchesRepo.ts`'s `mirrorItemWatch`;
//!   `attachmentsRepo.ts`'s removals and `insertAttachments`; `record/memoryReplica.ts`'s
//!   `memoryWaitingFor`; the held skill copies while there are none.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::sql::{all, bind, bound, first, js, json_column, json_text};
use crate::core::store::{Outcome, Store, Thrown};

fn field(value: &Value, key: &str) -> Value {
    match value.get(key) {
        Some(found) if !crate::core::unported::is_undefined(found) => found.clone(),
        _ => Value::Null,
    }
}

fn text(value: &Value, key: &str) -> String {
    super::remote_record::js_text(&field(value, key))
}

fn exists(connection: &Connection, table: &str, id: &str) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        &format!("SELECT id FROM {table} WHERE {table}.id = ?1"),
        &[bound(id)],
    )?
    .is_some())
}

/// `knows(db, table, id)`: the id where the row is here, else null.
fn knows(connection: &Connection, table: &str, id: &Value) -> rusqlite::Result<Value> {
    match id {
        Value::String(id) if exists(connection, table, id)? => Ok(json!(id)),
        _ => Ok(Value::Null),
    }
}

// ── People ──────────────────────────────────────────────────────────

/// `ensurePerson(db, id, name)`: the person, written as `createPerson` writes one where there is
/// none.
fn ensure_person(
    connection: &Connection,
    id: &Value,
    name: &Value,
    now: i64,
) -> rusqlite::Result<()> {
    let Value::String(id) = id else {
        return Ok(());
    };
    if exists(connection, "people", id)? {
        return Ok(());
    }
    connection.execute(
        "INSERT INTO people (id, name, email, created_at, is_admin, invited_at, accepted_at, credential_kind, \
         password_hash, invite_code_hash, invite_expires_at) VALUES (?1, ?2, NULL, ?3, 0, NULL, NULL, NULL, NULL, NULL, NULL)",
        rusqlite::params_from_iter([bound(id), bind(name), Sql::Integer(now)]),
    )?;
    Ok(())
}

// ── Projects ────────────────────────────────────────────────────────

/// `upsertReplicaProject(db, project)`: `inserted`, `updated`, or `skipped` where this desktop
/// already has a newer copy or another project holds its key.
pub fn upsert_replica_project(db: &Store, project: &Value) -> Outcome<Value> {
    let managed_at = match field(project, "managedAt") {
        Value::Null => field(project, "createdAt"),
        at => at,
    };
    db.write(|connection| {
        let existing = first(
            connection,
            "SELECT updated_at FROM projects WHERE projects.id = ?1",
            &[bind(&field(project, "id"))],
        )?;
        let owner_id = knows(connection, "people", &field(project, "ownerId"))?;
        let Some(existing) = existing else {
            let clash = first(
                connection,
                "SELECT id FROM projects WHERE projects.key_prefix = ?1",
                &[bind(&field(project, "keyPrefix"))],
            )?;
            if clash.is_some() {
                return Ok(json!("skipped"));
            }
            connection.execute(
                "INSERT INTO projects (id, name, key_prefix, managed_at, kept_local_at, adopting_at, owner_id, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, NULL, NULL, ?5, ?6, ?7) ON CONFLICT DO NOTHING",
                rusqlite::params_from_iter([
                    bind(&field(project, "id")),
                    bind(&field(project, "name")),
                    bind(&field(project, "keyPrefix")),
                    bind(&managed_at),
                    bind(&owner_id),
                    bind(&field(project, "createdAt")),
                    bind(&field(project, "updatedAt")),
                ]),
            )?;
            return Ok(json!("inserted"));
        };
        if number(&js(&existing[0])) > number(&field(project, "updatedAt")) {
            return Ok(json!("skipped"));
        }
        connection.execute(
            "UPDATE projects SET name = ?1, managed_at = ?2, owner_id = ?3, updated_at = ?4 WHERE projects.id = ?5",
            rusqlite::params_from_iter([
                bind(&field(project, "name")),
                bind(&managed_at),
                bind(&owner_id),
                bind(&field(project, "updatedAt")),
                bind(&field(project, "id")),
            ]),
        )?;
        Ok(json!("updated"))
    })
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::NAN)
}

// ── Item types ──────────────────────────────────────────────────────

const ITEM_TYPE_COLUMNS: &str = "id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at, updated_at";

/// `toDomain` (`itemTypesRepo.ts`), the spec shape and overrides as stored.
fn item_type_of(row: &[Sql]) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": js(&row[0]),
        "projectId": js(&row[1]),
        "packSlug": js(&row[2]),
        "slug": js(&row[3]),
        "label": js(&row[4]),
        "plural": js(&row[5]),
        "container": crate::core::store::sql::boolean(&row[6]),
        "specShape": json_column(&row[7], "item_types.spec_shape")?,
        "actionOverrides": match json_column(&row[8], "item_types.action_overrides")? {
            Value::Null => json!({}),
            overrides => overrides,
        },
        "createdAt": js(&row[9]),
        "updatedAt": js(&row[10]),
    }))
}

/// `getItemType(db, id)`.
pub fn get_item_type(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {ITEM_TYPE_COLUMNS} FROM item_types WHERE item_types.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| item_type_of(&row))
    .transpose()
}

/// `resolveItemType(db, projectId, slug)`'s one answer a replica needs: the type's id where
/// exactly one in the project's scope has the word.
fn resolve_item_type(
    connection: &Connection,
    project_id: &Value,
    slug: &Value,
) -> rusqlite::Result<Option<Value>> {
    let rows = match project_id {
        Value::String(project) => all(
            connection,
            "SELECT id FROM item_types WHERE (item_types.project_id = ?1 AND item_types.slug = ?2) ORDER BY item_types.pack_slug ASC",
            &[bound(project), bind(slug)],
        )?,
        _ => all(
            connection,
            "SELECT id FROM item_types WHERE (item_types.project_id IS NULL AND item_types.slug = ?1) ORDER BY item_types.pack_slug ASC",
            &[bind(slug)],
        )?,
    };
    Ok(match rows.as_slice() {
        [only] => Some(js(&only[0])),
        _ => None,
    })
}

/// `upsertReplicaItemType(db, type)`: written, or `skipped` where its project has not arrived.
pub fn upsert_replica_item_type(db: &Store, kind: &Value) -> Outcome<Value> {
    db.write(|connection| {
        if let Value::String(project) = field(kind, "projectId")
            && !exists(connection, "projects", &project)?
        {
            return Ok(json!("skipped"));
        }
        let updated_at = field(kind, "updatedAt");
        connection.execute(
            "INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) ON CONFLICT DO NOTHING",
            rusqlite::params_from_iter([
                bind(&field(kind, "id")),
                bind(&field(kind, "projectId")),
                bind(&field(kind, "packSlug")),
                bind(&field(kind, "slug")),
                bind(&field(kind, "label")),
                bind(&field(kind, "plural")),
                bind(&field(kind, "container")),
                json_text(&field(kind, "specShape")),
                json_text(&field(kind, "actionOverrides")),
                bind(&field(kind, "createdAt")),
                bind(&updated_at),
            ]),
        )?;
        if !updated_at.is_null() {
            connection.execute(
                "UPDATE item_types SET label = ?1, plural = ?2, container = ?3, spec_shape = ?4, action_overrides = ?5, updated_at = ?6 \
                 WHERE (item_types.id = ?7 AND coalesce(item_types.updated_at, 0) < ?6)",
                rusqlite::params_from_iter([
                    bind(&field(kind, "label")),
                    bind(&field(kind, "plural")),
                    bind(&field(kind, "container")),
                    json_text(&field(kind, "specShape")),
                    json_text(&field(kind, "actionOverrides")),
                    bind(&updated_at),
                    bind(&field(kind, "id")),
                ]),
            )?;
        }
        Ok(json!("written"))
    })
}

// ── Items ───────────────────────────────────────────────────────────

/// `knowsVersion(db, versionId)`.
fn knows_version(connection: &Connection, version_id: &Value) -> rusqlite::Result<Value> {
    knows(connection, "pipeline_versions", version_id)
}

/// `keepArrivedOrigin(db, itemId, origin)` and `upsertItemOrigin`.
fn keep_arrived_origin(
    connection: &Connection,
    item_id: &Value,
    origin: &Value,
) -> rusqlite::Result<()> {
    if origin.is_null() || crate::core::unported::is_undefined(origin) {
        return Ok(());
    }
    let mut origin_item_id = match field(origin, "originItemId") {
        Value::String(id) if exists(connection, "items", &id)? => json!(id),
        _ => Value::Null,
    };
    if let Value::String(origin_item) = &origin_item_id {
        let taken = first(
            connection,
            "SELECT item_id FROM item_origins WHERE (item_origins.origin_item_id = ?1 AND item_origins.idempotency_key = ?2 \
             AND item_origins.item_id <> ?3)",
            &[
                bound(origin_item),
                bind(&field(origin, "idempotencyKey")),
                bind(item_id),
            ],
        )?;
        if taken.is_some() {
            origin_item_id = Value::Null;
        }
    }
    connection.execute(
        "INSERT INTO item_origins (item_id, origin_item_id, run_id, module_id, idempotency_key, generation, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (item_id) DO UPDATE SET origin_item_id = ?2, run_id = ?3, \
         module_id = ?4, idempotency_key = ?5, generation = ?6, created_at = ?7",
        rusqlite::params_from_iter([
            bind(item_id),
            bind(&origin_item_id),
            bind(&field(origin, "runId")),
            bind(&field(origin, "moduleId")),
            bind(&field(origin, "idempotencyKey")),
            bind(&field(origin, "generation")),
            bind(&field(origin, "createdAt")),
        ]),
    )?;
    Ok(())
}

/// `keepArrivedWaits(db, itemId, waits)`: the item's edges as the record holds them; an edge here
/// the record no longer says is dropped only where its other end is the record's too.
fn keep_arrived_waits(
    connection: &Connection,
    item_id: &str,
    waits: &Value,
    is_replica: &dyn Fn(&Connection, &str) -> rusqlite::Result<bool>,
) -> rusqlite::Result<()> {
    if waits.is_null() || crate::core::unported::is_undefined(waits) {
        return Ok(());
    }
    let list =
        |key: &str| -> Vec<Value> { field(waits, key).as_array().cloned().unwrap_or_default() };
    let gates = list("gates");
    let ruled = |from: &str, to: &str| -> (String, String, Value, Value) {
        let gate = gates
            .iter()
            .rev()
            .find(|gate| text(gate, "itemId") == from && text(gate, "dependsOnId") == to);
        match gate {
            Some(gate)
                if !(field(gate, "wait") == json!("reached") && field(gate, "step").is_null()) =>
            {
                let step = if field(gate, "wait") == json!("reached") {
                    field(&field(gate, "step"), "id")
                } else {
                    Value::Null
                };
                (from.to_owned(), to.to_owned(), field(gate, "wait"), step)
            }
            _ => (
                from.to_owned(),
                to.to_owned(),
                json!("finished"),
                Value::Null,
            ),
        }
    };
    let mut wanted = Vec::new();
    for other in list("dependsOn") {
        let other = super::remote_record::js_text(&other);
        if item_id != other {
            wanted.push(ruled(item_id, &other));
        }
    }
    for other in list("blocks") {
        let other = super::remote_record::js_text(&other);
        if other != item_id {
            wanted.push(ruled(&other, item_id));
        }
    }
    let said: Vec<(String, String)> = wanted
        .iter()
        .map(|(a, b, _, _)| (a.clone(), b.clone()))
        .collect();
    let held = all(
        connection,
        "SELECT item_id, depends_on_id FROM item_deps WHERE (item_deps.item_id = ?1 OR item_deps.depends_on_id = ?1)",
        &[bound(item_id)],
    )?;
    for edge in held {
        let from = crate::core::store::sql::text(&edge[0]).unwrap_or_default();
        let to = crate::core::store::sql::text(&edge[1]).unwrap_or_default();
        if said.contains(&(from.clone(), to.clone())) {
            continue;
        }
        let other = if from == item_id { &to } else { &from };
        if !is_replica(connection, other)? {
            continue;
        }
        connection.execute(
            "DELETE FROM item_deps WHERE (item_deps.item_id = ?1 AND item_deps.depends_on_id = ?2)",
            [&from, &to],
        )?;
    }
    for (from, to, wait, step) in wanted {
        let other = if from == item_id { &to } else { &from };
        if !exists(connection, "items", other)? {
            continue;
        }
        connection.execute(
            "INSERT INTO item_deps (item_id, depends_on_id, wait, wait_step_id) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (item_id, depends_on_id) DO UPDATE SET wait = ?3, wait_step_id = ?4",
            rusqlite::params_from_iter([bound(&from), bound(&to), bind(&wait), bind(&step)]),
        )?;
    }
    Ok(())
}

/// `upsertReplicaItem(db, item)`: `inserted`, `updated`, or `skipped` where its type or step is
/// not here, or this replica has a newer copy. Never its step: that moves only through
/// `transitionItem` (invariant 1).
pub fn upsert_replica_item(
    db: &Store,
    item: &Value,
    is_replica: &dyn Fn(&Connection, &str) -> rusqlite::Result<bool>,
) -> Outcome<Value> {
    let now = db.now();
    db.write(|connection| {
        let item_id = text(item, "id");
        let existing = first(
            connection,
            "SELECT project_id, updated_at, pipeline_version_id FROM items WHERE items.id = ?1",
            &[bound(&item_id)],
        )?;
        let project_id = match knows(connection, "projects", &field(item, "projectId"))? {
            Value::Null => existing.as_ref().map_or(Value::Null, |row| js(&row[0])),
            known => known,
        };
        let type_id = match field(item, "typeId") {
            Value::String(id) if exists(connection, "item_types", &id)? => Some(json!(id)),
            _ => resolve_item_type(connection, &project_id, &field(item, "typeSlug"))?,
        };
        let Some(type_id) = type_id else {
            return Ok(json!("skipped"));
        };
        if let Value::String(step) = field(item, "stepId")
            && !exists(connection, "pipeline_steps", &step)?
        {
            return Ok(json!("skipped"));
        }
        let workspace_id = knows(connection, "workspaces", &field(item, "workspaceId"))?;
        let parent_id = knows(connection, "items", &field(item, "parentId"))?;
        if !field(item, "assigneeId").is_null() && !field(item, "assigneeName").is_null() {
            ensure_person(connection, &field(item, "assigneeId"), &field(item, "assigneeName"), now)?;
        }
        let assignee_id = knows(connection, "people", &field(item, "assigneeId"))?;
        let version = knows_version(connection, &field(item, "pipelineVersionId"))?;
        let Some(existing) = existing else {
            connection.execute(
                "INSERT INTO items (id, key, type_id, parent_id, project_id, workspace_id, title, body, pipeline_id, step_id, \
                 priority, archived_at, held_at, preview_at, trial_at, assignee_id, pipeline_version_id, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19) ON CONFLICT DO NOTHING",
                rusqlite::params_from_iter([
                    bound(&item_id),
                    bind(&field(item, "key")),
                    bind(&type_id),
                    bind(&parent_id),
                    bind(&project_id),
                    bind(&workspace_id),
                    bind(&field(item, "title")),
                    bind(&field(item, "body")),
                    bind(&field(item, "pipelineId")),
                    bind(&field(item, "stepId")),
                    bind(&field(item, "priority")),
                    bind(&field(item, "archivedAt")),
                    bind(&field(item, "heldAt")),
                    bind(&field(item, "previewAt")),
                    bind(&field(item, "trialAt")),
                    bind(&assignee_id),
                    bind(&version),
                    bind(&field(item, "createdAt")),
                    bind(&field(item, "updatedAt")),
                ]),
            )?;
            keep_arrived_origin(connection, &json!(item_id), &field(item, "origin"))?;
            keep_arrived_waits(connection, &item_id, &field(item, "waits"), is_replica)?;
            return Ok(json!("inserted"));
        };
        keep_arrived_origin(connection, &json!(item_id), &field(item, "origin"))?;
        if number(&js(&existing[1])) > number(&field(item, "updatedAt")) {
            return Ok(json!("skipped"));
        }
        let version = match version {
            Value::Null => js(&existing[2]),
            known => known,
        };
        connection.execute(
            "UPDATE items SET key = ?1, type_id = ?2, parent_id = ?3, project_id = ?4, workspace_id = ?5, assignee_id = ?6, \
             title = ?7, body = ?8, priority = ?9, archived_at = ?10, held_at = ?11, preview_at = ?12, trial_at = ?13, \
             pipeline_version_id = ?14, updated_at = ?15 WHERE items.id = ?16",
            rusqlite::params_from_iter([
                bind(&field(item, "key")),
                bind(&type_id),
                bind(&parent_id),
                bind(&project_id),
                bind(&workspace_id),
                bind(&assignee_id),
                bind(&field(item, "title")),
                bind(&field(item, "body")),
                bind(&field(item, "priority")),
                bind(&field(item, "archivedAt")),
                bind(&field(item, "heldAt")),
                bind(&field(item, "previewAt")),
                bind(&field(item, "trialAt")),
                bind(&version),
                bind(&field(item, "updatedAt")),
                bound(&item_id),
            ]),
        )?;
        keep_arrived_waits(connection, &item_id, &field(item, "waits"), is_replica)?;
        Ok(json!("updated"))
    })
}

/// `setReplicaAssignee(db, itemId, person)`.
pub fn set_replica_assignee(db: &Store, item_id: &Value, person: &Value) -> Outcome<()> {
    let now = db.now();
    db.write(|connection| {
        if !person.is_null() {
            ensure_person(
                connection,
                &field(person, "id"),
                &field(person, "name"),
                now,
            )?;
        }
        connection.execute(
            "UPDATE items SET assignee_id = ?1 WHERE items.id = ?2",
            rusqlite::params_from_iter([bind(&field(person, "id")), bind(item_id)]),
        )?;
        Ok(())
    })
}

// ── Pipelines ───────────────────────────────────────────────────────

/// `publishedSectionRow(db, section) !== undefined`.
fn section_published(connection: &Connection, section: &str) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        "SELECT section FROM published_sections WHERE published_sections.section = ?1",
        &[bound(section)],
    )?
    .is_some())
}

/// `trialColumnsOf(trial)`: at, conversation, target, plan, step sources, actions.
fn trial_columns(trial: &Value) -> [Sql; 6] {
    if trial.is_null() {
        return [
            Sql::Null,
            Sql::Null,
            Sql::Null,
            Sql::Null,
            Sql::Null,
            Sql::Null,
        ];
    }
    let actions = field(trial, "actions");
    let no_actions = actions.as_array().is_none_or(Vec::is_empty);
    [
        bind(&field(trial, "at")),
        bind(&field(trial, "conversationId")),
        bind(&field(trial, "targetPipelineId")),
        json_text(&field(trial, "plan")),
        json_text(&field(trial, "stepSources")),
        if no_actions {
            Sql::Null
        } else {
            json_text(&actions)
        },
    ]
}

/// `watchColumns(watch)`: every, give up, never.
fn watch_columns(watch: &Value) -> [Sql; 3] {
    [
        bind(&field(watch, "everyMinutes")),
        bind(&field(watch, "giveUpAfterHours")),
        Sql::Integer(i64::from(field(watch, "neverGivesUp") == json!(true))),
    ]
}

/// `storeReplicaVersions(db, pipeline)`: the record's version documents, by its ids; a row here
/// numbered the same under another id gives way, its items rebound.
fn store_replica_versions(connection: &Connection, pipeline: &Value) -> rusqlite::Result<()> {
    let pipeline_id = field(pipeline, "id");
    for version in field(pipeline, "versions")
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let collides = all(
            connection,
            "SELECT id FROM pipeline_versions WHERE (pipeline_versions.pipeline_id = ?1 AND pipeline_versions.number = ?2)",
            &[bind(&pipeline_id), bind(&field(&version, "number"))],
        )?;
        for stale in collides {
            if js(&stale[0]) == field(&version, "id") {
                continue;
            }
            connection.execute(
                "UPDATE items SET pipeline_version_id = ?1 WHERE items.pipeline_version_id = ?2",
                rusqlite::params_from_iter([bind(&field(&version, "id")), stale[0].clone()]),
            )?;
            connection.execute(
                "DELETE FROM pipeline_versions WHERE pipeline_versions.id = ?1",
                rusqlite::params_from_iter([stale[0].clone()]),
            )?;
        }
        connection.execute(
            "INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at, created_by, release_notes) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT DO NOTHING",
            rusqlite::params_from_iter([
                bind(&field(&version, "id")),
                bind(&pipeline_id),
                bind(&field(&version, "number")),
                json_text(&field(&version, "steps")),
                json_text(&field(&version, "routes")),
                bind(&field(&version, "entryStepId")),
                json_text(&field(&version, "entryRules")),
                bind(&field(&version, "createdAt")),
                bind(&field(&version, "createdBy")),
                bind(&field(&version, "releaseNotes")),
            ]),
        )?;
    }
    Ok(())
}

/// `isDiverged(db, pipelineId)`: the organisation's publishes no longer reach this pipeline.
fn is_diverged(connection: &Connection, pipeline_id: &Value) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        "SELECT id FROM pipelines WHERE (pipelines.id = ?1 AND pipelines.diverged_at IS NOT NULL)",
        &[bind(pipeline_id)],
    )?
    .is_some())
}

/// `upsertReplicaPipeline(db, pipeline)`: a record-held project's graph, written in step with
/// the record where the pipelines section is published (`managed`), and otherwise only added to
/// (EO-329, EO-476, EO-584).
pub fn upsert_replica_pipeline(db: &Store, pipeline: &Value) -> Outcome<Value> {
    db.write(|connection| {
        let pipeline_id = field(pipeline, "id");
        let project_id = match field(pipeline, "projectId") {
            Value::String(project) if exists(connection, "projects", &project)? => json!(project),
            _ => Value::Null,
        };
        let published = section_published(connection, "pipelines")?;
        if published && is_diverged(connection, &pipeline_id)? {
            store_replica_versions(connection, pipeline)?;
            connection.execute(
                "UPDATE pipelines SET webhook_unattended = ?1 WHERE pipelines.id = ?2",
                rusqlite::params_from_iter([bind(&field(pipeline, "webhookUnattended")), bind(&pipeline_id)]),
            )?;
            return Ok(json!("skipped"));
        }
        let managed = published;
        let trial = field(pipeline, "trial");
        let [trial_at, trial_conversation, trial_target, trial_plan, trial_sources, trial_actions] =
            trial_columns(&trial);
        let mut values = vec![
            bind(&pipeline_id),
            bind(&project_id),
            bind(&field(pipeline, "name")),
            bind(&field(pipeline, "icon")),
            bind(&field(pipeline, "position")),
            json_text(&field(pipeline, "previewItem")),
            bind(&field(pipeline, "webhookUnattended")),
            json_text(&field(pipeline, "entryRules")),
            trial_at,
            trial_conversation,
            trial_target,
            trial_plan,
            trial_sources,
            trial_actions,
            bind(&field(pipeline, "archivedAt")),
            bind(&field(pipeline, "updatedAt")),
        ];
        let set = if managed {
            "name = ?3, icon = ?4, position = ?5, preview_item = ?6, webhook_unattended = ?7, entry_rules = ?8, \
             trial_at = ?9, trial_conversation_id = ?10, trial_target_pipeline_id = ?11, trial_plan = ?12, \
             trial_step_sources = ?13, trial_actions = ?14, archived_at = ?15, updated_at = ?16"
                .to_owned()
        } else if !trial.is_null() {
            let actions = field(&trial, "actions");
            values.push(json_text(&field(&trial, "plan")));
            values.push(if actions.as_array().is_none_or(Vec::is_empty) {
                Sql::Null
            } else {
                json_text(&actions)
            });
            "trial_plan = ?17, trial_actions = ?18, updated_at = pipelines.updated_at".to_owned()
        } else {
            "updated_at = pipelines.updated_at".to_owned()
        };
        connection.execute(
            &format!(
                "INSERT INTO pipelines (id, project_id, name, icon, entry_step_id, position, preview_item, webhook_unattended, \
                 entry_rules, trial_at, trial_conversation_id, trial_target_pipeline_id, trial_plan, trial_step_sources, \
                 trial_actions, archived_at, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16) \
                 ON CONFLICT (id) DO UPDATE SET {set}"
            ),
            rusqlite::params_from_iter(values.iter()),
        )?;
        for step in field(pipeline, "steps").as_array().cloned().unwrap_or_default() {
            let [every, give_up, never] = watch_columns(&field(&step, "watch"));
            let owner = knows(connection, "people", &field(&step, "ownerPersonId"))?;
            let values = [
                bind(&field(&step, "id")),
                bind(&pipeline_id),
                bind(&field(&step, "position")),
                bind(&field(&step, "name")),
                bind(&field(&step, "type")),
                bind(&field(&step, "agentId")),
                bind(&field(&step, "entryAction")),
                bind(&field(&step, "instructionsSummary")),
                bind(&field(&step, "isTerminal")),
                bind(&field(&step, "planMode")),
                bind(&field(&step, "workspaceMode")),
                bind(&field(&step, "offBoard")),
                json_text(&field(&step, "inputs")),
                bind(&field(&step, "timeoutMs")),
                every,
                give_up,
                never,
                bind(&owner),
                bind(&field(&step, "ownerGroupId")),
                json_text(&field(&step, "results")),
                bind(&field(&step, "moduleVersion")),
                json_text(&field(&step, "brief")),
            ];
            let set = if managed {
                "pipeline_id = ?2, position = ?3, name = ?4, type = ?5, agent_id = ?6, entry_action = ?7, \
                 instructions_summary = ?8, is_terminal = ?9, plan_mode = ?10, workspace_mode = ?11, off_board = ?12, \
                 inputs = ?13, timeout_ms = ?14, watch_every_minutes = ?15, watch_give_up_hours = ?16, \
                 watch_never_gives_up = ?17, owner_person_id = ?18, owner_group_id = ?19, results = ?20, \
                 module_version = ?21, brief = ?22"
            } else {
                "name = pipeline_steps.name"
            };
            connection.execute(
                &format!(
                    "INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, \
                     instructions_summary, is_terminal, plan_mode, workspace_mode, workspace_id, off_board, inputs, \
                     timeout_ms, watch_every_minutes, watch_give_up_hours, watch_never_gives_up, owner_person_id, \
                     owner_group_id, results, module_version, brief) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
                     ?19, ?20, ?21, ?22) ON CONFLICT (id) DO UPDATE SET {set}"
                ),
                rusqlite::params_from_iter(values.iter()),
            )?;
        }
        if managed {
            connection.execute(
                "DELETE FROM step_routes WHERE step_routes.pipeline_id = ?1",
                rusqlite::params_from_iter([bind(&pipeline_id)]),
            )?;
        }
        for route in field(pipeline, "routes").as_array().cloned().unwrap_or_default() {
            connection.execute(
                "INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT DO NOTHING",
                rusqlite::params_from_iter([
                    bind(&field(&route, "id")),
                    bind(&pipeline_id),
                    bind(&field(&route, "fromStepId")),
                    bind(&field(&route, "resultKey")),
                    bind(&field(&route, "label")),
                    bind(&field(&route, "tone")),
                    bind(&field(&route, "target")),
                    bind(&field(&route, "position")),
                    bind(&field(&route, "traversalLimit")),
                ]),
            )?;
        }
        if managed {
            store_replica_versions(connection, pipeline)?;
            if let Value::String(current) = field(pipeline, "currentVersionId")
                && exists(connection, "pipeline_versions", &current)?
            {
                connection.execute(
                    "UPDATE pipelines SET current_version_id = ?1 WHERE pipelines.id = ?2",
                    rusqlite::params_from_iter([bound(&current), bind(&pipeline_id)]),
                )?;
            }
        }
        match field(pipeline, "entryStepId") {
            Value::String(entry) if exists(connection, "pipeline_steps", &entry)? => {
                connection.execute(
                    "UPDATE pipelines SET entry_step_id = ?1, project_id = ?2 WHERE pipelines.id = ?3",
                    rusqlite::params_from_iter([bound(&entry), bind(&project_id), bind(&pipeline_id)]),
                )?;
            }
            _ if !project_id.is_null() => {
                connection.execute(
                    "UPDATE pipelines SET project_id = ?1 WHERE pipelines.id = ?2",
                    rusqlite::params_from_iter([bind(&project_id), bind(&pipeline_id)]),
                )?;
            }
            _ => {}
        }
        Ok(json!("written"))
    })
}

/// `heldByTheRecord(db, pipelineId)`: a pipeline of a moved project, or any where the pipelines
/// section is published.
pub fn held_by_the_record(connection: &Connection, pipeline_id: &str) -> rusqlite::Result<bool> {
    let project = first(
        connection,
        "SELECT project_id FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?;
    if let Some([Sql::Text(project)]) = project.as_deref()
        && super::record_role::project_moved_to_the_record(connection, project)?
    {
        return Ok(true);
    }
    section_published(connection, "pipelines")
}

/// `HELD_BY_THE_RECORD_RESOLUTION`.
const HELD_BY_THE_RECORD_RESOLUTION: &str = "held by the record";

/// `TEMPLATE_CONFLICT_SOURCE`.
const TEMPLATE_CONFLICT_SOURCE: &str = "template_conflict";

/// `retireObsoleteHold(db, pipelineId, now)`: a template update held here, closed now the record
/// holds the pipeline.
pub fn retire_obsolete_hold(db: &Store, pipeline_id: &str, now: &Value) -> Outcome<bool> {
    let obsolete = db.read(|connection| {
        first(
            connection,
            "SELECT id, template_slug, to_version FROM pipeline_update_conflicts \
             WHERE (pipeline_update_conflicts.pipeline_id = ?1 AND pipeline_update_conflicts.resolved_at IS NULL) \
             ORDER BY pipeline_update_conflicts.created_at ASC",
            &[bound(pipeline_id)],
        )
    })?;
    let Some(obsolete) = obsolete else {
        return Ok(false);
    };
    let conflict_id = crate::core::store::sql::text(&obsolete[0]).unwrap_or_default();
    db.begin()?;
    let resolved = (|| -> Outcome<usize> {
        let closed = db.write(|connection| {
            all(
                connection,
                "UPDATE pipeline_update_conflicts SET resolved_at = ?1, resolution = ?2 \
                 WHERE (pipeline_update_conflicts.id = ?3 AND pipeline_update_conflicts.resolved_at IS NULL) RETURNING id",
                &[bind(now), bound(HELD_BY_THE_RECORD_RESOLUTION), bound(&conflict_id)],
            )
        })?;
        let mut resolved = 0;
        for row in closed {
            let id = crate::core::store::sql::text(&row[0]).unwrap_or_default();
            let marked = crate::core::store::messages::mark_messages_about_resolved(
                db,
                TEMPLATE_CONFLICT_SOURCE,
                &id,
                Some(now),
            )?;
            resolved += marked.as_array().map_or(0, Vec::len);
        }
        Ok(resolved)
    })();
    db.end(resolved.is_ok())?;
    if resolved? > 0 {
        db.push("messages:changed", json!({}));
    }
    eprintln!(
        "[eo] the {} {} update held here for pipeline {pipeline_id} was closed: your organisation's record holds that pipeline now, and holds its updates.",
        super::remote_record::js_text(&js(&obsolete[1])),
        super::remote_record::js_text(&js(&obsolete[2]))
    );
    Ok(true)
}

// ── Agents, watches, files, memory, skills ──────────────────────────

/// `recordStampOf(db, id)`.
pub fn record_stamp_of(connection: &Connection, id: &str) -> rusqlite::Result<Value> {
    Ok(first(
        connection,
        "SELECT record_stamp FROM agents WHERE agents.id = ?1",
        &[bound(id)],
    )?
    .map_or(Value::Null, |row| js(&row[0])))
}

/// `mirrorItemWatch(db, incoming)`: where a watch stands on the record, written here at the
/// record's stamp.
pub fn mirror_item_watch(db: &Store, incoming: &Value) -> Outcome<bool> {
    let id = db.new_id();
    db.write(|connection| {
        connection.execute(
            "INSERT INTO item_watches (id, item_id, step_id, initiation_id, started_at, last_checked_at, next_check_at, checks, \
             consecutive_failures, last_error, posted_news_ids, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
             ON CONFLICT (item_id, step_id) DO UPDATE SET initiation_id = ?4, started_at = ?5, last_checked_at = ?6, \
             next_check_at = ?7, checks = ?8, consecutive_failures = ?9, last_error = ?10, posted_news_ids = ?11, updated_at = ?12",
            rusqlite::params_from_iter([
                bound(&id),
                bind(&field(incoming, "itemId")),
                bind(&field(incoming, "stepId")),
                bind(&field(incoming, "initiationId")),
                bind(&field(incoming, "startedAt")),
                bind(&field(incoming, "lastCheckedAt")),
                bind(&field(incoming, "nextCheckAt")),
                bind(&field(incoming, "checks")),
                bind(&field(incoming, "consecutiveFailures")),
                bind(&field(incoming, "lastError")),
                json_text(&field(incoming, "postedNewsIds")),
                bind(&field(incoming, "updatedAt")),
            ]),
        )?;
        Ok(true)
    })
}

/// `attachmentWasRemoved(db, attachmentId)`.
pub fn attachment_was_removed(connection: &Connection, id: &str) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        "SELECT attachment_id FROM attachment_removals WHERE attachment_removals.attachment_id = ?1",
        &[bound(id)],
    )?
    .is_some())
}

/// `forgetAttachmentRemoval(db, attachmentId)`.
pub fn forget_attachment_removal(db: &Store, id: &str) -> Outcome<()> {
    db.write(|connection| {
        connection.execute(
            "DELETE FROM attachment_removals WHERE attachment_removals.attachment_id = ?1",
            [id],
        )?;
        Ok(())
    })
}

fn note_removed(
    connection: &Connection,
    id: &Value,
    item_id: &Value,
    at: &Value,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO attachment_removals (attachment_id, item_id, removed_at) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
        rusqlite::params_from_iter([bind(id), bind(item_id), bind(at)]),
    )?;
    Ok(())
}

/// `noteAttachmentRemoved(db, attachmentId, itemId, removedAt)`.
pub fn note_attachment_removed(db: &Store, id: &Value, item_id: &Value, at: &Value) -> Outcome<()> {
    db.write(|connection| note_removed(connection, id, item_id, at))
}

/// `removeItemAttachment(db, id, { announce: false, tellJira: false, now? })`, the form the drain
/// uses: an item's own file taken off it, its removal noted; the record of it, or `undefined`.
pub fn remove_item_attachment(db: &Store, id: &str, options: &Value) -> Outcome<Value> {
    if field(options, "tellJira") != json!(false) || field(options, "announce") != json!(false) {
        return Err(Thrown(
            "removeItemAttachment is ported for the record's pull alone (announce and tellJira false)".into(),
        ));
    }
    let now = match field(options, "now") {
        Value::Null => json!(db.now()),
        at => at,
    };
    db.write(|connection| {
        let Some(record) = crate::core::repo::attachments::get_attachment(connection, id)? else {
            return Ok(eo_js::undefined_value());
        };
        if !record["commentId"].is_null() {
            return Ok(eo_js::undefined_value());
        }
        connection.execute("DELETE FROM attachments WHERE attachments.id = ?1", [id])?;
        note_removed(connection, &json!(id), &record["itemId"], &now)?;
        Ok(record)
    })
}

/// `insertAttachments(db, records)`: the files, as `CreateAttachmentRecord`s.
pub fn insert_attachments(db: &Store, records: &Value) -> Outcome<()> {
    let records = records.as_array().cloned().unwrap_or_default();
    if records.is_empty() {
        return Ok(());
    }
    let now = db.now();
    db.write(|connection| {
        for record in &records {
            let managed = match field(record, "managed") {
                Value::Null => json!(true),
                managed => managed,
            };
            let created_at = match field(record, "createdAt") {
                Value::Null => json!(now),
                at => at,
            };
            connection.execute(
                "INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, jira_sync_error, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                rusqlite::params_from_iter([
                    bind(&field(record, "id")),
                    bind(&field(record, "itemId")),
                    bind(&field(record, "commentId")),
                    bind(&field(record, "storagePath")),
                    bind(&field(record, "name")),
                    bind(&field(record, "mimeType")),
                    bind(&field(record, "size")),
                    bind(&managed),
                    bind(&field(record, "jiraSyncError")),
                    bind(&created_at),
                ]),
            )?;
        }
        for record in &records {
            let jira = field(record, "jiraAttachmentId");
            if jira.is_null() {
                continue;
            }
            connection.execute(
                "INSERT INTO jira_attachment_links (attachment_id, jira_attachment_id) VALUES (?1, ?2)",
                rusqlite::params_from_iter([bind(&field(record, "id")), bind(&jira)]),
            )?;
        }
        Ok(())
    })
}

/// `memoryWaitingFor(db, entry)`: what a memory entry from a run waits for, or null.
pub fn memory_waiting_for(db: &Store, entry: &Value) -> Outcome<Value> {
    let source = field(entry, "source");
    if field(&source, "type") != json!("run") {
        return Ok(Value::Null);
    }
    if let Value::String(item) = field(&source, "itemId")
        && db
            .read(|connection| crate::core::store::items::get_item(connection, &item))?
            .is_none()
    {
        return Ok(json!(format!("item {item}")));
    }
    if let Value::String(run) = field(&source, "runId")
        && crate::core::store::runs::get_run(db, &run)?.is_none()
    {
        return Ok(json!(format!("run {run}")));
    }
    Ok(Value::Null)
}

/// Whether any skill copy is held back by a lock (`listHeldSkillCopies(db).length > 0`).
fn skill_copies_held(connection: &Connection) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        "SELECT skill_id FROM held_skill_copies LIMIT 1",
        &[],
    )?
    .is_some())
}

/// `releaseHeldSkillCopies(db)`, while no copy is held: nothing released. A held copy is the
/// skills repository's to write (S10b), and is said rather than dropped.
pub fn release_held_skill_copies(db: &Store) -> Outcome<Value> {
    if db.read(skill_copies_held)? {
        return Err(Thrown(
            "releaseHeldSkillCopies: a held skill copy is the skills repository's to write, which is not ported yet (rust/W7D.md, S10b)".into(),
        ));
    }
    Ok(json!([]))
}

/// `tellHeldSkillCopies(db, at)`, while no copy is held: nobody told.
pub fn tell_held_skill_copies(db: &Store) -> Outcome<Value> {
    if db.read(skill_copies_held)? {
        return Err(Thrown(
            "tellHeldSkillCopies: a held skill copy is the skills repository's to tell of, which is not ported yet (rust/W7D.md, S10b)".into(),
        ));
    }
    Ok(json!(0))
}
