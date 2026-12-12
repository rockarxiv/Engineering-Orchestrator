//! The catalogues an organisation's publication carries, into this replica (EO-329, EO-355,
//! EO-714, EO-728, EO-772; W7d S12c): what `applySectionDocument` ([`super::configuration`])
//! writes for the packs section's skills and the pipelines section's modules, each a port of the
//! `db/repos` function it is named for:
//!
//! - `skillsRepo.ts`'s `upsertReplicaSkill` (with `standAside`, `slugHolder`, `sameSkill`,
//!   `copyLockRefusal`, `projectOfScope`, `versionCopy` and `appendVersion`) and `holdSkillCopy`;
//! - `modulesRepo.ts`'s `upsertReplicaModule`, with `moduleVersionsRepo.ts`'s
//!   `recordModuleVersion` (`refreshCurrentSnapshot`, `insertVersion`, `pruneModuleVersions`,
//!   `pinnedModuleVersions`, `moduleVersionsToKeep`) and `replaceReplicaModuleVersions`;
//! - `moduleTestsRepo.ts`'s `replaceReplicaModuleTests`.
//!
//! The names the drain asks of the skills repository for a moved project's own skills
//! (`upsertReplicaSkill`, `holdSkillCopy`, `getSkill`) stay S10b's to answer; these are the same
//! writers, called here directly. One departure: a held copy is read back as held where its
//! `updatedAt` is a number, where the TypeScript parses it whole with `SkillCopySchema`.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use super::configuration::{field, given, last_six, list};
use super::remote_record::js_text;
use crate::core::store::Store;
use crate::core::store::sql::{all, bind, boolean, bound, first, js, json_column, json_text};
use crate::ported::agents_writes::js_stringify;
use crate::ported::write::Writer;

// ── Skills ───────────────────────────────────────────────────────────

/// `toFiles(value)`: the `{ path, content }` entries, anything else dropped.
pub(crate) fn to_files(value: &Value) -> Value {
    Value::Array(
        value
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| {
                        let path = entry.get("path")?.as_str()?;
                        let content = entry.get("content")?.as_str()?;
                        Some(json!({ "path": path, "content": content }))
                    })
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// `toScope(scope, scopeId)`.
fn to_scope(scope: &str, scope_id: Option<String>) -> Value {
    match scope {
        "global" => json!({ "kind": "global" }),
        "project" => json!({ "kind": "project", "projectId": scope_id.unwrap_or_default() }),
        "workspace" => json!({ "kind": "workspace", "workspaceId": scope_id.unwrap_or_default() }),
        _ => json!({ "kind": "project", "projectId": "" }),
    }
}

/// The `skills` columns [`skill_of`] reads, in its order, `project_id` last.
pub(crate) const SKILL_COLUMNS: &str = "skills.id, skills.slug, skills.name, skills.description, skills.body, skills.files, \
     skills.disable_model_invocation, skills.enabled, skills.scope, skills.scope_id, skills.created_at, skills.updated_at, \
     skills.archived_at, skills.created_by, skills.locked, skills.project_id";

/// `toSkill(row)` of a row read by [`SKILL_COLUMNS`].
pub(crate) fn skill_of(row: &[Sql]) -> rusqlite::Result<Value> {
    let text = |index: usize| crate::core::store::sql::text(&row[index]);
    Ok(json!({
        "id": js(&row[0]),
        "slug": js(&row[1]),
        "name": js(&row[2]),
        "description": js(&row[3]),
        "body": js(&row[4]),
        "files": to_files(&json_column(&row[5], "skills.files")?),
        "disableModelInvocation": boolean(&row[6]),
        "enabled": boolean(&row[7]),
        "scope": to_scope(&text(8).unwrap_or_default(), text(9)),
        "createdAt": js(&row[10]),
        "updatedAt": js(&row[11]),
        "archivedAt": js(&row[12]),
        "createdBy": if text(13).as_deref() == Some("agent") { "agent" } else { "person" },
        "locked": boolean(&row[14]),
    }))
}

/// `getSkill(db, id)`, with the row's `project_id` beside it (`projectColumnOf`).
pub(crate) fn skill_here(
    connection: &Connection,
    id: &str,
) -> rusqlite::Result<Option<(Value, Value)>> {
    let Some(row) = first(
        connection,
        &format!("SELECT {SKILL_COLUMNS} FROM skills WHERE skills.id = ?1"),
        &[bound(id)],
    )?
    else {
        return Ok(None);
    };
    Ok(Some((skill_of(&row)?, js(&row[15]))))
}

/// `scopeColumns(scope)`.
pub(crate) fn scope_columns(scope: &Value) -> (Value, Value) {
    match field(scope, "kind").as_str() {
        Some("project") => (json!("project"), field(scope, "projectId")),
        Some("workspace") => (json!("workspace"), field(scope, "workspaceId")),
        _ => (json!("global"), Value::Null),
    }
}

/// A copy's scope, `GLOBAL_SKILL_SCOPE` where it gave none.
pub(crate) fn scope_of(skill: &Value) -> Value {
    given(skill, "scope").unwrap_or_else(|| json!({ "kind": "global" }))
}

/// `projectOfScope(db, scope, existing)` (EO-513).
pub(crate) fn project_of_scope(
    connection: &Connection,
    scope: &Value,
    existing: Option<(&Value, &Value)>,
) -> rusqlite::Result<Value> {
    match field(scope, "kind").as_str() {
        Some("project") => Ok(field(scope, "projectId")),
        Some("workspace") => {
            let workspace_id = js_text(&field(scope, "workspaceId"));
            if let Some(row) = first(
                connection,
                "SELECT project_id FROM workspaces WHERE workspaces.id = ?1",
                &[bound(&workspace_id)],
            )? {
                return Ok(js(&row[0]));
            }
            Ok(match existing {
                Some((existing_scope, project))
                    if field(existing_scope, "kind") == json!("workspace")
                        && js_text(&field(existing_scope, "workspaceId")) == workspace_id =>
                {
                    project.clone()
                }
                _ => Value::Null,
            })
        }
        _ => Ok(Value::Null),
    }
}

/// `JSON.stringify(a) === JSON.stringify(b)`.
pub(crate) fn same_json(a: &Value, b: &Value) -> bool {
    js_stringify(a) == js_stringify(b)
}

/// `sameSkill(a, b)`: the same in every column a copy writes that a person could see change.
fn same_skill(a: &Value, b: &Value) -> bool {
    ["slug", "name", "description", "body"]
        .iter()
        .all(|key| field(a, key) == field(b, key))
        && same_json(&field(a, "files"), &field(b, "files"))
        && field(a, "disableModelInvocation") == field(b, "disableModelInvocation")
        && field(a, "enabled") == field(b, "enabled")
        && same_json(&scope_of(a), &scope_of(b))
        && same_number(&field(a, "archivedAt"), &field(b, "archivedAt"))
        && field(a, "createdBy") == copy_created_by(b)
        && field(a, "locked") == copy_locked(b)
}

/// `a === b` for two numbers or nulls.
pub(crate) fn same_number(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

/// A copy's `createdBy`, `"person"` where it gave none (`SkillSchema`).
fn copy_created_by(skill: &Value) -> Value {
    given(skill, "createdBy").unwrap_or_else(|| json!("person"))
}

/// A copy's `locked`, `false` where it gave none (`SkillSchema`).
fn copy_locked(skill: &Value) -> Value {
    given(skill, "locked").unwrap_or(Value::Bool(false))
}

/// `authorIdOf(author)`.
pub(crate) fn author_id_of(author: &Value) -> Value {
    match field(author, "kind").as_str() {
        Some("run") => field(author, "runId"),
        Some("consolidation") => field(author, "consolidationId"),
        Some("agent") => field(author, "agentId"),
        _ => Value::Null,
    }
}

/// `appendVersion(db, skill, action, { kind: "record" }, at)`: one version filed.
fn append_record_version(
    writer: &Writer,
    connection: &Connection,
    skill: &Value,
    action: &str,
    at: i64,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, \
         restored_from, report, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'record', NULL, NULL, NULL, ?7)",
        rusqlite::params_from_iter([
            bound(&writer.new_id()),
            bind(&field(skill, "id")),
            bound(action),
            bind(&field(skill, "description")),
            bind(&field(skill, "body")),
            json_text(&field(skill, "files")),
            Sql::Integer(at),
        ]),
    )?;
    Ok(())
}

/// `standAside(db, takenId, slug)`: a local skill of the arriving slug renamed, switched off and
/// archived, which its history says.
fn stand_aside(
    writer: &Writer,
    connection: &Connection,
    taken_id: &str,
    slug: &str,
    at: i64,
) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE skills SET slug = ?2, enabled = 0, archived_at = ?3, updated_at = ?3, local_changed_at = ?3 WHERE skills.id = ?1",
        rusqlite::params_from_iter([
            bound(taken_id),
            Sql::Text(format!("{slug}-local-{}", last_six(taken_id))),
            Sql::Integer(at),
        ]),
    )?;
    if let Some((archived, _)) = skill_here(connection, taken_id)? {
        append_record_version(writer, connection, &archived, "archive", at)?;
    }
    Ok(())
}

/// `slugHolder(db, id, slug)`: the other skill holding this slug, as `(id, locked)`.
fn slug_holder(
    connection: &Connection,
    id: &str,
    slug: &Value,
) -> rusqlite::Result<Option<(String, bool)>> {
    let taken = first(
        connection,
        "SELECT id, locked FROM skills WHERE skills.slug = ?1",
        &[bind(slug)],
    )?;
    Ok(taken
        .map(|row| (js_text(&js(&row[0])), boolean(&row[1])))
        .filter(|(taken, _)| taken != id))
}

/// `versionCopy(db, before, copy)`: the versions the copy carries filed under their own ids, and
/// a `sync` version where the copy changed anything a person reads.
fn version_copy(
    writer: &Writer,
    connection: &Connection,
    before: Option<&Value>,
    copy: &Value,
    now: i64,
) -> rusqlite::Result<()> {
    let id = js_text(&field(copy, "id"));
    let Some((after, _)) = skill_here(connection, &id)? else {
        return Ok(());
    };
    for version in list(copy, "versions") {
        if js_text(&field(&version, "skillId")) != id {
            continue;
        }
        let author = field(&version, "author");
        connection.execute(
            "INSERT INTO skill_versions (id, skill_id, action, description, body, files, author_kind, author_id, \
             restored_from, report, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) ON CONFLICT DO NOTHING",
            rusqlite::params_from_iter([
                bind(&field(&version, "id")),
                bound(&id),
                bind(&field(&version, "action")),
                bind(&field(&version, "description")),
                bind(&field(&version, "body")),
                json_text(&field(&version, "files")),
                bind(&field(&author, "kind")),
                bind(&author_id_of(&author)),
                bind(&field(&version, "restoredFrom")),
                json_text(&field(&version, "report")),
                bind(&field(&version, "createdAt")),
            ]),
        )?;
    }
    if before.is_none_or(|before| !same_skill(before, &after)) {
        append_record_version(writer, connection, &after, "sync", now)?;
    }
    Ok(())
}

/// `upsertReplicaSkillIn(db, skill, projectId)`: a copy from the record written by its own id —
/// or, where a person's lock stands in its way, the sentence saying why nothing was (EO-714).
/// `project_id` is the record's word for the project where it gave one (`None` is `undefined`).
///
/// The one writer of a copy (F1b): the core's sync and drain (`repo/skills.rs`,
/// `configuration.rs`) and the shell's own `skills:setLocked`/`skills:save` release
/// (`ported/agents_writes.rs`) all write through it. It takes the [`Writer`] rather than the
/// core's `Store` because only the writer's ids are read, and the shell's ported writes have no
/// `Store`.
pub(crate) fn upsert_replica_skill_in(
    writer: &Writer,
    connection: &Connection,
    skill: &Value,
    project_id: Option<&Value>,
    now: i64,
) -> rusqlite::Result<Result<(), String>> {
    let id = js_text(&field(skill, "id"));
    let here = skill_here(connection, &id)?;
    let forget_held = |connection: &Connection| {
        connection.execute(
            "DELETE FROM held_skill_copies WHERE held_skill_copies.skill_id = ?1",
            rusqlite::params_from_iter([bound(&id)]),
        )
    };
    if let Some((held, _)) = &here
        && field(held, "locked") == json!(true)
    {
        // The same copy again changes nothing a lock protects, so it is neither written nor
        // refused.
        if same_skill(held, skill) {
            forget_held(connection)?;
            return Ok(Ok(()));
        }
        return Ok(Err(format!(
            "EO did not write your organisation's newer copy of the skill \"{}\" over this machine's: a person locked it here, \
             so nothing was written. The newer copy is held here, and replaces yours as soon as you unlock it on the Skills screen.",
            js_text(&field(held, "slug"))
        )));
    }
    let slug = field(skill, "slug");
    match slug_holder(connection, &id, &slug)? {
        Some((_, true)) => {
            let slug = js_text(&slug);
            return Ok(Err(format!(
                "EO did not take your organisation's skill \"{slug}\" onto this machine: a person locked this machine's own skill \"{slug}\", \
                 so it was not archived to make room, and nothing was written. The organisation's skill is held here, and arrives as soon as you \
                 unlock or rename yours on the Skills screen."
            )));
        }
        Some((taken, false)) => stand_aside(writer, connection, &taken, &js_text(&slug), now)?,
        None => {}
    }
    let scope = scope_of(skill);
    let project = match project_id {
        Some(project) => project.clone(),
        None => project_of_scope(
            connection,
            &scope,
            here.as_ref()
                .map(|(held, project)| (&held["scope"], project)),
        )?,
    };
    let (scope_kind, scope_id) = scope_columns(&scope);
    connection.execute(
        "INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, scope, scope_id, \
         project_id, created_at, updated_at, local_changed_at, archived_at, created_by, locked) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17) \
         ON CONFLICT (id) DO UPDATE SET slug = ?2, name = ?3, description = ?4, body = ?5, files = ?6, \
         disable_model_invocation = ?7, enabled = ?8, scope = ?9, scope_id = ?10, project_id = ?11, updated_at = ?13, \
         local_changed_at = ?14, archived_at = ?15, created_by = ?16, locked = ?17",
        rusqlite::params_from_iter([
            bound(&id),
            bind(&slug),
            bind(&field(skill, "name")),
            bind(&field(skill, "description")),
            bind(&field(skill, "body")),
            json_text(&field(skill, "files")),
            bind(&field(skill, "disableModelInvocation")),
            bind(&field(skill, "enabled")),
            bind(&scope_kind),
            bind(&scope_id),
            bind(&project),
            bind(&field(skill, "createdAt")),
            bind(&field(skill, "updatedAt")),
            Sql::Integer(now),
            bind(&field(skill, "archivedAt")),
            bind(&copy_created_by(skill)),
            bind(&copy_locked(skill)),
        ]),
    )?;
    version_copy(
        writer,
        connection,
        here.as_ref().map(|(held, _)| held),
        skill,
        now,
    )?;
    // Whatever was held for it is spent: this copy is the newest.
    forget_held(connection)?;
    Ok(Ok(()))
}

/// `writeMovedSkill(db, skill, projectId)` (EO-325, rust/W8.md LB-1): a project's skill as a move
/// carried it to the record, by the sender's id with every column as it arrived and the project as
/// the record's own. Not through [`upsert_replica_skill_in`]: that archives whatever holds the
/// slug, which a move may not do to the organisation's own skill; the caller refuses a clash by
/// name first. A person's lock refuses the copy, unless it is the same copy again.
pub(crate) fn write_moved_skill(
    writer: &Writer,
    connection: &Connection,
    skill: &Value,
    project_id: &str,
    now: i64,
) -> rusqlite::Result<Result<(), String>> {
    let id = js_text(&field(skill, "id"));
    let before = skill_here(connection, &id)?.map(|(held, _)| held);
    if let Some(held) = &before
        && field(held, "locked") == json!(true)
    {
        if same_skill(held, skill) {
            return Ok(Ok(()));
        }
        return Ok(Err(format!(
            "a person locked the skill \"{}\" on this record, so the moved copy was not written over it; unlock it there and move \
             the project again",
            js_text(&field(skill, "slug"))
        )));
    }
    let (scope_kind, scope_id) = scope_columns(&scope_of(skill));
    connection.execute(
        "INSERT INTO skills (id, slug, name, description, body, files, disable_model_invocation, enabled, scope, scope_id, \
         project_id, created_at, updated_at, local_changed_at, archived_at, created_by, locked) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17) \
         ON CONFLICT (id) DO UPDATE SET slug = ?2, name = ?3, description = ?4, body = ?5, files = ?6, \
         disable_model_invocation = ?7, enabled = ?8, scope = ?9, scope_id = ?10, project_id = ?11, updated_at = ?13, \
         local_changed_at = ?14, archived_at = ?15, created_by = ?16, locked = ?17",
        rusqlite::params_from_iter([
            bound(&id),
            bind(&field(skill, "slug")),
            bind(&field(skill, "name")),
            bind(&field(skill, "description")),
            bind(&field(skill, "body")),
            json_text(&field(skill, "files")),
            bind(&field(skill, "disableModelInvocation")),
            bind(&field(skill, "enabled")),
            bind(&scope_kind),
            bind(&scope_id),
            bound(project_id),
            bind(&field(skill, "createdAt")),
            bind(&field(skill, "updatedAt")),
            Sql::Integer(now),
            bind(&field(skill, "archivedAt")),
            bind(&field(skill, "createdBy")),
            bind(&field(skill, "locked")),
        ]),
    )?;
    version_copy(writer, connection, before.as_ref(), skill, now)?;
    Ok(Ok(()))
}

/// `holdSkillCopy(db, skill, projectId, problem, at)`: a copy the lock refused, kept to write
/// once the lock no longer stands in its way — unless a newer one is held already.
pub(crate) fn hold_skill_copy(
    connection: &Connection,
    skill: &Value,
    project_id: &Value,
    problem: &str,
    at: i64,
) -> rusqlite::Result<()> {
    let id = js_text(&field(skill, "id"));
    if let Some(held) = first(
        connection,
        "SELECT copy FROM held_skill_copies WHERE held_skill_copies.skill_id = ?1",
        &[bound(&id)],
    )? {
        let copy = json_column(&held[0], "held_skill_copies.copy")?;
        if let (Some(held), Some(arriving)) = (
            copy.get("updatedAt").and_then(Value::as_f64),
            field(skill, "updatedAt").as_f64(),
        ) && held > arriving
        {
            return Ok(());
        }
    }
    connection.execute(
        "INSERT INTO held_skill_copies (skill_id, copy, project_id, problem, held_at, told_at) VALUES (?1, ?2, ?3, ?4, ?5, NULL) \
         ON CONFLICT (skill_id) DO UPDATE SET copy = ?2, project_id = ?3, problem = ?4",
        rusqlite::params_from_iter([
            bound(&id),
            json_text(skill),
            bind(project_id),
            bound(problem),
            Sql::Integer(at),
        ]),
    )?;
    Ok(())
}

// ── Modules ──────────────────────────────────────────────────────────

/// `MODULE_VERSIONS_TO_KEEP_KEY`.
const MODULE_VERSIONS_TO_KEEP_KEY: &str = "modules.versionsToKeep";
/// `DEFAULT_MODULE_VERSIONS_TO_KEEP`.
const DEFAULT_MODULE_VERSIONS_TO_KEEP: f64 = 20.0;
/// `MODULE_ENTRY_RULE_KIND`.
const MODULE_ENTRY_RULE_KIND: &str = "module";

/// `upsertReplicaModule(db, published)`: the organisation's module, code and approval included,
/// a local module of its slug standing aside, and a version filed for its code (EO-329, EO-360).
pub(crate) fn upsert_replica_module(
    db: &Store,
    connection: &Connection,
    module: &Value,
    now: i64,
) -> rusqlite::Result<()> {
    let id = js_text(&field(module, "id"));
    let slug = field(module, "slug");
    if let Some(taken) = first(
        connection,
        "SELECT id FROM modules WHERE modules.slug = ?1",
        &[bind(&slug)],
    )? {
        let taken = js_text(&js(&taken[0]));
        if taken != id {
            connection.execute(
                "UPDATE modules SET slug = ?2, archived_at = ?3, updated_at = ?3 WHERE modules.id = ?1",
                rusqlite::params_from_iter([
                    bound(&taken),
                    Sql::Text(format!("{}-local-{}", js_text(&slug), last_six(&taken))),
                    Sql::Integer(now),
                ]),
            )?;
        }
    }
    let source = given(module, "source").unwrap_or_else(|| json!("user"));
    connection.execute(
        "INSERT INTO modules (id, slug, name, description, code, manifest, original_script, source, approved_at, created_at, \
         updated_at, archived_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
         ON CONFLICT (id) DO UPDATE SET slug = ?2, name = ?3, description = ?4, code = ?5, manifest = ?6, original_script = ?7, \
         source = ?8, approved_at = ?9, updated_at = ?11, archived_at = ?12",
        rusqlite::params_from_iter([
            bound(&id),
            bind(&slug),
            bind(&field(module, "name")),
            bind(&field(module, "description")),
            bind(&field(module, "code")),
            json_text(&field(module, "manifest")),
            bind(&field(module, "originalScript")),
            bind(&source),
            bind(&field(module, "approvedAt")),
            bind(&field(module, "createdAt")),
            bind(&field(module, "updatedAt")),
            bind(&field(module, "archivedAt")),
        ]),
    )?;
    record_module_version(db, connection, &id, &field(module, "updatedAt"))
}

/// `liveTests(db, moduleId)`: the module's cases, as a version holds them.
pub(crate) fn live_tests(connection: &Connection, module_id: &str) -> rusqlite::Result<Value> {
    Ok(Value::Array(
        all(
            connection,
            "SELECT id, description, source, created_at, updated_at FROM module_tests WHERE module_tests.module_id = ?1 \
             ORDER BY module_tests.created_at ASC, module_tests.id ASC",
            &[bound(module_id)],
        )?
        .iter()
        .map(|row| {
            json!({
                "id": js(&row[0]),
                "description": js(&row[1]),
                "source": js(&row[2]),
                "createdAt": js(&row[3]),
                "updatedAt": js(&row[4]),
            })
        })
        .collect(),
    ))
}

/// `versionRows(db, moduleId)`: `(id, number, code, manifest, approved_at)`, oldest first.
pub(crate) fn version_rows(
    connection: &Connection,
    module_id: &str,
) -> rusqlite::Result<Vec<Vec<Sql>>> {
    all(
        connection,
        "SELECT id, number, code, manifest, approved_at FROM module_versions WHERE module_versions.module_id = ?1 \
         ORDER BY module_versions.number ASC",
        &[bound(module_id)],
    )
}

/// `recordModuleVersion(db, moduleId, now)`: a new version where the code or manifest moved on,
/// else the current version's approval brought up to the module's.
pub(crate) fn record_module_version(
    db: &Store,
    connection: &Connection,
    module_id: &str,
    now: &Value,
) -> rusqlite::Result<()> {
    let Some(module) = first(
        connection,
        "SELECT name, description, code, manifest, approved_at FROM modules WHERE modules.id = ?1",
        &[bound(module_id)],
    )?
    else {
        return Ok(());
    };
    let manifest = json_column(&module[3], "modules.manifest")?;
    let rows = version_rows(connection, module_id)?;
    let current = rows.last();
    let moved_on = current.is_none_or(|current| {
        current[2] != module[2]
            || json_column(&current[3], "module_versions.manifest")
                .map_or(true, |held| !same_json(&held, &manifest))
    });
    if moved_on {
        // The outgoing version keeps the cases that went with its code.
        if let Some(current) = current {
            connection.execute(
                "UPDATE module_versions SET tests = ?2 WHERE module_versions.id = ?1",
                rusqlite::params_from_iter([
                    current[0].clone(),
                    json_text(&live_tests(connection, module_id)?),
                ]),
            )?;
        }
        let number = current.map_or(0.0, |current| js(&current[1]).as_f64().unwrap_or(0.0)) + 1.0;
        connection.execute(
            "INSERT INTO module_versions (id, module_id, number, name, description, code, manifest, tests, approved_at, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params_from_iter([
                bound(&db.new_id()),
                bound(module_id),
                bind(&crate::ported::js::number(number)),
                module[0].clone(),
                module[1].clone(),
                module[2].clone(),
                json_text(&manifest),
                json_text(&live_tests(connection, module_id)?),
                module[4].clone(),
                bind(now),
            ]),
        )?;
        let keep = module_versions_to_keep(connection)?;
        prune_module_versions(connection, module_id, keep)?;
        return Ok(());
    }
    if let Some(current) = current
        && module[4] != Sql::Null
        && !same_number(&js(&current[4]), &js(&module[4]))
    {
        connection.execute(
            "UPDATE module_versions SET approved_at = ?2 WHERE module_versions.id = ?1",
            rusqlite::params_from_iter([current[0].clone(), module[4].clone()]),
        )?;
    }
    Ok(())
}

/// `moduleVersionsToKeep(db)`: the setting where it is a whole number of one or more, else 20.
pub(crate) fn module_versions_to_keep(connection: &Connection) -> rusqlite::Result<f64> {
    let stored = crate::core::repo::settings::get_setting(
        connection,
        MODULE_VERSIONS_TO_KEEP_KEY,
        &json!({ "count": DEFAULT_MODULE_VERSIONS_TO_KEEP }),
    )?;
    Ok(stored
        .get("count")
        .and_then(Value::as_f64)
        .filter(|count| {
            count.fract() == 0.0 && *count >= 1.0 && count.abs() <= 9_007_199_254_740_991.0
        })
        .unwrap_or(DEFAULT_MODULE_VERSIONS_TO_KEEP))
}

/// `pinnedModuleVersions(db, moduleId)`: the numbers a step, an entry rule or a kept pipeline
/// version pins (EO-770).
fn pinned_module_versions(connection: &Connection, module_id: &str) -> rusqlite::Result<Vec<f64>> {
    Ok(all(
        connection,
        "select module_version as version from pipeline_steps \
           where type = 'module' and entry_action = ?1 and module_version is not null \
         union \
         select json_extract(r.value, '$.moduleVersion') from pipelines, json_each(pipelines.entry_rules) r \
           where json_valid(pipelines.entry_rules) and json_type(pipelines.entry_rules) = 'array' \
             and json_extract(r.value, '$.kind') = ?2 and json_extract(r.value, '$.module') = ?3 \
         union \
         select json_extract(r.value, '$.moduleVersion') from pipeline_versions, json_each(pipeline_versions.entry_rules) r \
           where json_valid(pipeline_versions.entry_rules) and json_type(pipeline_versions.entry_rules) = 'array' \
             and json_extract(r.value, '$.kind') = ?4 and json_extract(r.value, '$.module') = ?5 \
         union \
         select json_extract(s.value, '$.moduleVersion') from pipeline_versions, json_each(pipeline_versions.steps) s \
           where json_valid(pipeline_versions.steps) and json_type(pipeline_versions.steps) = 'array' \
             and json_extract(s.value, '$.type') = 'module' and json_extract(s.value, '$.entryAction') = ?6",
        &[
            bound(module_id),
            bound(MODULE_ENTRY_RULE_KIND),
            bound(module_id),
            bound(MODULE_ENTRY_RULE_KIND),
            bound(module_id),
            bound(module_id),
        ],
    )?
    .iter()
    .filter_map(|row| match &row[0] {
        Sql::Integer(number) => Some(*number as f64),
        Sql::Real(number) => Some(*number),
        _ => None,
    })
    .collect())
}

/// `pruneModuleVersions(db, moduleId, keep)`: the oldest versions beyond `keep` deleted, never
/// the current one nor one something pins.
pub(crate) fn prune_module_versions(
    connection: &Connection,
    module_id: &str,
    keep: f64,
) -> rusqlite::Result<()> {
    let limit = keep.floor().max(1.0) as usize;
    let rows = version_rows(connection, module_id)?;
    if rows.len() <= limit {
        return Ok(());
    }
    let pinned = pinned_module_versions(connection, module_id)?;
    let newest = rows.last().map(|row| row[0].clone());
    for row in &rows[..rows.len() - limit] {
        let number = js(&row[1]).as_f64().unwrap_or(f64::NAN);
        if Some(&row[0]) == newest.as_ref() || pinned.contains(&number) {
            continue;
        }
        connection.execute(
            "DELETE FROM module_versions WHERE module_versions.id = ?1",
            rusqlite::params_from_iter([row[0].clone()]),
        )?;
    }
    Ok(())
}

/// `replaceReplicaModuleTests(db, moduleId, cases)`: the module's cases exactly the ones
/// published, under the record's ids (EO-355).
pub(crate) fn replace_replica_module_tests(
    connection: &Connection,
    module_id: &str,
    cases: &[Value],
) -> rusqlite::Result<()> {
    let keep: Vec<String> = cases
        .iter()
        .map(|each| js_text(&field(each, "id")))
        .collect();
    for existing in all(
        connection,
        "SELECT id FROM module_tests WHERE module_tests.module_id = ?1 ORDER BY module_tests.created_at ASC, module_tests.id ASC",
        &[bound(module_id)],
    )? {
        if !keep.contains(&js_text(&js(&existing[0]))) {
            connection.execute(
                "DELETE FROM module_tests WHERE module_tests.id = ?1",
                rusqlite::params_from_iter([existing[0].clone()]),
            )?;
        }
    }
    for each in cases {
        connection.execute(
            "INSERT INTO module_tests (id, module_id, description, source, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT (id) DO UPDATE SET module_id = ?2, description = ?3, source = ?4, created_at = ?5, updated_at = ?6",
            rusqlite::params_from_iter([
                bind(&field(each, "id")),
                bound(module_id),
                bind(&field(each, "description")),
                bind(&field(each, "source")),
                bind(&field(each, "createdAt")),
                bind(&field(each, "updatedAt")),
            ]),
        )?;
    }
    Ok(())
}

/// `replaceReplicaModuleVersions(db, moduleId, versions)`: the replica's history of the module
/// becomes the record's, under its ids and numbers (EO-772).
pub(crate) fn replace_replica_module_versions(
    connection: &Connection,
    module_id: &str,
    versions: &[Value],
) -> rusqlite::Result<()> {
    connection.execute(
        "DELETE FROM module_versions WHERE module_versions.module_id = ?1",
        rusqlite::params_from_iter([bound(module_id)]),
    )?;
    for version in versions {
        connection.execute(
            "INSERT INTO module_versions (id, module_id, number, name, description, code, manifest, tests, approved_at, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params_from_iter([
                bind(&field(version, "id")),
                bound(module_id),
                bind(&field(version, "number")),
                bind(&field(version, "name")),
                bind(&field(version, "description")),
                bind(&field(version, "code")),
                json_text(&field(version, "manifest")),
                json_text(&field(version, "tests")),
                bind(&field(version, "approvedAt")),
                bind(&field(version, "createdAt")),
            ]),
        )?;
    }
    Ok(())
}
