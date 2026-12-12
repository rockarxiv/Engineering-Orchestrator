//! What an organisation publishes, into this replica (EO-329, EO-476; W7d S12c): a port of
//! `managed/configuration.ts`'s `applySectionDocument` and the writers it reaches, each named for
//! the `db/repos` function it ports:
//!
//! - `publishedSectionsRepo.ts`'s `publishSection`;
//! - `agentsRepo.ts`'s `takesRecordCopy`, `upsertReplicaAgent`, `deleteAgent` and the
//!   `updateAgent` that stands a local agent down;
//! - `agentAttachmentsRepo.ts`'s `getAgentAttachments`, `replaceReplicaAttachments` and
//!   `attachArrivedTools`;
//! - `projectMoveRepo.ts`'s `upsertReplicaProjectAgent`;
//! - the catalogues' replica writers, in [`super::replica_catalogues`].
//!
//! Invariant 11 is what the attachment rules are for, and they are the TypeScript's exactly: an
//! arriving agent's tool surface is *replaced* by the one the record gave it, never merged with
//! what this machine had attached (`replaceReplicaAttachments`); a server or skill this replica
//! does not hold is counted rather than written, and attached later only by `attachArrivedTools`,
//! which attaches nothing the record did not list; a project's own agent is never a `system`
//! agent. Nothing here reads anything an agent wrote. What is attached is the two join tables the
//! dispatch reads for either backend (`resolveAgentAttachments`), so a tool arrives on both
//! (invariant 12).
//!
//! Departures, below anything the drain reads: each skill, module and agent of a document is
//! written in a transaction of its own, where the TypeScript writes statement by statement
//! outside `upsertReplicaSkill`'s and `upsertReplicaProjectAgent`'s; `publishSection`'s answer
//! reads its document's agents as `PublishedAgentSchema` does and carries its skills and modules
//! as stored, where the TypeScript parses those too (a copy it could not read is `null` there).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use super::remote_record::js_text;
use super::replica_catalogues;
use crate::core::store::sql::{all, bind, boolean, bound, first, js, json_column, json_text};
use crate::core::store::{Outcome, Store};
use crate::core::unported::is_undefined;

/// A field as the TypeScript reads it: `undefined` where absent.
pub(crate) fn given(value: &Value, key: &str) -> Option<Value> {
    match value.get(key) {
        Some(found) if !is_undefined(found) => Some(found.clone()),
        _ => None,
    }
}

/// A field, `null` where absent.
pub(crate) fn field(value: &Value, key: &str) -> Value {
    given(value, key).unwrap_or(Value::Null)
}

/// `value ?? fallback`.
pub(crate) fn nullish(value: &Value, key: &str, fallback: Value) -> Value {
    match given(value, key) {
        None | Some(Value::Null) => fallback,
        Some(found) => found,
    }
}

/// A list field's entries; none where it is not a list.
pub(crate) fn list(value: &Value, key: &str) -> Vec<Value> {
    field(value, key).as_array().cloned().unwrap_or_default()
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    list(value, key).iter().map(js_text).collect()
}

/// `id.slice(-6)`.
pub(crate) fn last_six(id: &str) -> String {
    let characters: Vec<char> = id.chars().collect();
    characters[characters.len().saturating_sub(6)..]
        .iter()
        .collect()
}

// ── A published agent, as `PublishedAgentSchema` reads one ──────────

/// `PublishedAgentSchema.parse(value)` (and `RecordAgentSchema`'s, which adds the project): the
/// defaults filled and unknown fields dropped, `None` where it does not parse.
pub(crate) fn published_agent(value: &Value) -> Option<Value> {
    let fields = value.as_object()?;
    let present = |key: &str| fields.get(key).filter(|found| !is_undefined(found));
    let text = |key: &str| present(key).and_then(Value::as_str).map(str::to_owned);
    let number_or_null = |key: &str| -> Option<Value> {
        match present(key) {
            None | Some(Value::Null) => Some(Value::Null),
            Some(found) if found.is_number() => Some(found.clone()),
            Some(_) => None,
        }
    };
    let text_or_null = |key: &str| -> Option<Value> {
        match present(key) {
            None | Some(Value::Null) => Some(Value::Null),
            Some(Value::String(found)) => Some(json!(found)),
            Some(_) => None,
        }
    };
    let ids = |key: &str| -> Option<Value> {
        match present(key) {
            None => Some(json!([])),
            Some(Value::Array(entries)) if entries.iter().all(Value::is_string) => {
                Some(Value::Array(entries.clone()))
            }
            Some(_) => None,
        }
    };
    let config = match present("config") {
        None => json!({}),
        Some(Value::Object(config)) => Value::Object(config.clone()),
        Some(_) => return None,
    };
    let enabled = match present("enabled") {
        None => true,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return None,
    };
    let revision = match present("revision") {
        None => json!(0),
        Some(found) if found.as_f64().is_some_and(|n| n >= 0.0 && n.fract() == 0.0) => {
            found.clone()
        }
        Some(_) => return None,
    };
    Some(json!({
        "id": text("id")?,
        "name": text("name")?,
        "role": text("role")?,
        "instructions": text("instructions")?,
        "config": config,
        "enabled": enabled,
        "archivedAt": number_or_null("archivedAt")?,
        "deletedAt": number_or_null("deletedAt")?,
        "recommendedProvider": text_or_null("recommendedProvider")?,
        "recommendedModel": text_or_null("recommendedModel")?,
        "mcpServerIds": ids("mcpServerIds")?,
        "skillIds": ids("skillIds")?,
        "revision": revision,
    }))
}

/// A published agent as the writers take it: parsed where it parses, else as it came.
fn agent_of(value: &Value) -> Value {
    published_agent(value).unwrap_or_else(|| value.clone())
}

/// `documentOf(raw)`: what `SectionDocumentSchema.safeParse` makes of a stored document, or
/// `null` where it does not parse. The skills and modules are carried as stored (this module's
/// header).
pub(crate) fn document_of(raw: &Value) -> Value {
    let Some(fields) = raw.as_object() else {
        return Value::Null;
    };
    let entries = |key: &str| -> Option<Vec<Value>> {
        match fields.get(key).filter(|found| !is_undefined(found)) {
            None => Some(Vec::new()),
            Some(Value::Array(entries)) => Some(entries.clone()),
            Some(_) => None,
        }
    };
    let (Some(agents), Some(skills), Some(modules)) =
        (entries("agents"), entries("skills"), entries("modules"))
    else {
        return Value::Null;
    };
    let Some(agents) = agents
        .iter()
        .map(published_agent)
        .collect::<Option<Vec<_>>>()
    else {
        return Value::Null;
    };
    json!({ "agents": agents, "skills": skills, "modules": modules })
}

// ── publishedSectionsRepo.ts ─────────────────────────────────────────

/// `publishSection(db, input)`: the row, written or published again, as `toView` reads it.
pub fn publish_section(db: &Store, input: &Value) -> Outcome<Value> {
    db.write(|connection| {
        let row = first(
            connection,
            "INSERT INTO published_sections (section, subject_id, version_id, version_number, published_at, published_by, \
             published_by_name, document) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT (section, subject_id) DO UPDATE SET version_id = ?3, version_number = ?4, published_at = ?5, \
             published_by = ?6, published_by_name = ?7, document = ?8 \
             RETURNING section, subject_id, version_id, version_number, published_at, published_by, published_by_name, document",
            &[
                bind(&field(input, "section")),
                bind(&nullish(input, "subjectId", json!(""))),
                bind(&nullish(input, "versionId", Value::Null)),
                bind(&nullish(input, "versionNumber", Value::Null)),
                bind(&field(input, "publishedAt")),
                bind(&nullish(input, "publishedBy", Value::Null)),
                bind(&nullish(input, "publishedByName", Value::Null)),
                json_text(&nullish(input, "document", Value::Null)),
            ],
        )?
        .unwrap_or_default();
        let column = |index: usize| row.get(index).map_or(Value::Null, js);
        Ok(json!({
            "section": column(0),
            "subjectId": column(1),
            "versionId": column(2),
            "versionNumber": column(3),
            "publishedAt": column(4),
            "publishedBy": column(5),
            "publishedByName": column(6),
            "document": document_of(&json_column(row.get(7).unwrap_or(&Sql::Null), "published_sections.document")?),
        }))
    })
}

/// `publishedSectionRow(db, section) !== undefined`.
pub(crate) fn section_published(connection: &Connection, section: &str) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        "SELECT section FROM published_sections WHERE published_sections.section = ?1 LIMIT 1",
        &[bound(section)],
    )?
    .is_some())
}

// ── agentAttachmentsRepo.ts ──────────────────────────────────────────

fn ids_of(
    connection: &Connection,
    statement: &str,
    agent_id: &str,
) -> rusqlite::Result<Vec<String>> {
    Ok(all(connection, statement, &[bound(agent_id)])?
        .iter()
        .map(|row| js_text(&js(&row[0])))
        .collect())
}

/// `getAgentAttachments(db, agentId)`: the ids attached, each in its catalogue's own order.
pub fn get_agent_attachments(connection: &Connection, agent_id: &str) -> rusqlite::Result<Value> {
    let attached_servers = ids_of(
        connection,
        "SELECT server_id FROM agent_mcp_servers WHERE agent_mcp_servers.agent_id = ?1",
        agent_id,
    )?;
    let attached_skills = ids_of(
        connection,
        "SELECT skill_id FROM agent_skills WHERE agent_skills.agent_id = ?1",
        agent_id,
    )?;
    let in_order = |statement: &str, attached: &[String]| -> rusqlite::Result<Vec<Value>> {
        Ok(all(connection, statement, &[])?
            .iter()
            .map(|row| js_text(&js(&row[0])))
            .filter(|id| attached.contains(id))
            .map(Value::String)
            .collect())
    };
    Ok(json!({
        "agentId": agent_id,
        "mcpServerIds": in_order("SELECT id FROM mcp_servers ORDER BY mcp_servers.name ASC", &attached_servers)?,
        "skillIds": in_order("SELECT id FROM skills ORDER BY skills.slug ASC", &attached_skills)?,
    }))
}

fn exists(connection: &Connection, table: &str, id: &str) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        &format!("SELECT id FROM {table} WHERE {table}.id = ?1"),
        &[bound(id)],
    )?
    .is_some())
}

/// `attachArrivedTools(db, agentId, mcpServerIds, skillIds)`, inside a write: whichever of these
/// this replica holds attached, what is already attached left alone, and the rest counted.
fn attach_arrived_in(
    connection: &Connection,
    agent_id: &str,
    server_ids: &[String],
    skill_ids: &[String],
    at: i64,
) -> rusqlite::Result<Value> {
    let mut missing_servers = Vec::new();
    let mut missing_skills = Vec::new();
    for server_id in server_ids {
        if !exists(connection, "mcp_servers", server_id)? {
            missing_servers.push(json!(server_id));
            continue;
        }
        connection.execute(
            "INSERT INTO agent_mcp_servers (agent_id, server_id, created_at) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
            rusqlite::params_from_iter([bound(agent_id), bound(server_id), Sql::Integer(at)]),
        )?;
    }
    for skill_id in skill_ids {
        if !exists(connection, "skills", skill_id)? {
            missing_skills.push(json!(skill_id));
            continue;
        }
        connection.execute(
            "INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
            rusqlite::params_from_iter([bound(agent_id), bound(skill_id), Sql::Integer(at)]),
        )?;
    }
    let missing = missing_servers.len() + missing_skills.len();
    Ok(json!({
        "missingMcpServerIds": missing_servers,
        "missingSkillIds": missing_skills,
        "missing": missing,
    }))
}

/// `attachArrivedTools(db, agentId, mcpServerIds, skillIds)` (EO-476).
pub fn attach_arrived_tools(
    db: &Store,
    agent_id: &str,
    server_ids: &Value,
    skill_ids: &Value,
) -> Outcome<Value> {
    let at = db.now();
    let servers: Vec<String> = server_ids
        .as_array()
        .map(|ids| ids.iter().map(js_text).collect())
        .unwrap_or_default();
    let skills: Vec<String> = skill_ids
        .as_array()
        .map(|ids| ids.iter().map(js_text).collect())
        .unwrap_or_default();
    db.write(|connection| attach_arrived_in(connection, agent_id, &servers, &skills, at))
}

/// `replaceReplicaAttachments(db, agentId, mcpServerIds, skillIds)`: the surface the record gave
/// the agent, replacing what was attached here (invariant 11).
pub(crate) fn replace_replica_attachments(
    connection: &Connection,
    agent: &Value,
    at: i64,
) -> rusqlite::Result<Value> {
    let agent_id = text_of(agent, "id");
    for table in ["agent_mcp_servers", "agent_skills"] {
        connection.execute(
            &format!("DELETE FROM {table} WHERE {table}.agent_id = ?1"),
            rusqlite::params_from_iter([bound(&agent_id)]),
        )?;
    }
    attach_arrived_in(
        connection,
        &agent_id,
        &strings(agent, "mcpServerIds"),
        &strings(agent, "skillIds"),
        at,
    )
}

// ── agentsRepo.ts ────────────────────────────────────────────────────

fn text_of(value: &Value, key: &str) -> String {
    js_text(&field(value, key))
}

/// The agent's row, as the writers here need it: `(archivedAt, deletedAt)`.
fn agent_here(connection: &Connection, id: &str) -> rusqlite::Result<Option<(Sql, Sql)>> {
    Ok(first(
        connection,
        "SELECT archived_at, deleted_at FROM agents WHERE agents.id = ?1",
        &[bound(id)],
    )?
    .map(|row| (row[0].clone(), row[1].clone())))
}

/// `takesRecordCopy(db, id, stamp)`: whether a copy at the record's revision `stamp` may be
/// written here — no row, a row the record never wrote, or a copy no older than the one here.
fn takes_record_copy(connection: &Connection, id: &str, stamp: &Value) -> rusqlite::Result<bool> {
    let here = first(
        connection,
        "SELECT record_stamp FROM agents WHERE agents.id = ?1",
        &[bound(id)],
    )?;
    Ok(match here.as_deref() {
        None | Some([Sql::Null]) => true,
        Some([held]) => {
            let held = js(held).as_f64().unwrap_or(f64::NAN);
            stamp.as_f64().is_some_and(|stamp| stamp >= held)
        }
        Some(_) => true,
    })
}

/// `upsertReplicaAgent(db, published, { projectId, stamp })`: role, prompt, configuration and
/// state the record's; backend and model this machine's from the first arrival on.
fn upsert_replica_agent(
    connection: &Connection,
    agent: &Value,
    project_id: &Value,
    stamp: &Value,
    now: i64,
) -> rusqlite::Result<()> {
    let id = text_of(agent, "id");
    let common = [
        bound(&id),
        bind(&field(agent, "name")),
        bind(&field(agent, "role")),
        bind(&field(agent, "instructions")),
        json_text(&field(agent, "config")),
        bind(&field(agent, "enabled")),
        bind(&field(agent, "archivedAt")),
        bind(&field(agent, "deletedAt")),
        bind(project_id),
        bind(stamp),
        bind(&field(agent, "revision")),
        Sql::Integer(now),
    ];
    if agent_here(connection, &id)?.is_none() {
        let mut values = common.to_vec();
        values.push(bind(&nullish(agent, "recommendedProvider", json!("fake"))));
        values.push(bind(&field(agent, "recommendedModel")));
        connection.execute(
            "INSERT INTO agents (id, name, role, instructions, config, enabled, archived_at, deleted_at, project_id, \
             record_stamp, revision, updated_at, provider, model, prompt_hash) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, NULL)",
            rusqlite::params_from_iter(values),
        )?;
    } else {
        connection.execute(
            "UPDATE agents SET name = ?2, role = ?3, instructions = ?4, config = ?5, enabled = ?6, archived_at = ?7, \
             deleted_at = ?8, project_id = ?9, record_stamp = ?10, revision = ?11, updated_at = ?12 WHERE agents.id = ?1",
            rusqlite::params_from_iter(common),
        )?;
    }
    if let Some(deleted_at) = given(agent, "deletedAt").filter(|at| !at.is_null()) {
        delete_agent(connection, &id, &deleted_at, now)?;
    }
    Ok(())
}

/// `deleteAgent(db, id, at)`: the tombstone — name and role kept, the rest cleared, the
/// attachments gone (EO-350).
fn delete_agent(connection: &Connection, id: &str, at: &Value, now: i64) -> rusqlite::Result<bool> {
    let Some((archived_at, deleted_at)) = agent_here(connection, id)? else {
        return Ok(false);
    };
    for table in ["agent_mcp_servers", "agent_skills", "agent_cli_tools"] {
        connection.execute(
            &format!("DELETE FROM {table} WHERE {table}.agent_id = ?1"),
            rusqlite::params_from_iter([bound(id)]),
        )?;
    }
    let or_at = |held: Sql| if held == Sql::Null { bind(at) } else { held };
    connection.execute(
        "UPDATE agents SET instructions = '', prompt_hash = NULL, config = '{}', provider = '', model = NULL, enabled = 0, \
         archived_at = ?2, deleted_at = ?3, updated_at = ?4, revision = (agents.revision + 1) WHERE agents.id = ?1",
        rusqlite::params_from_iter([
            bound(id),
            or_at(archived_at),
            or_at(deleted_at),
            Sql::Integer(now),
        ]),
    )?;
    Ok(true)
}

/// `standDownLocalAgents(db, published)`: this machine's own global agents for a role the
/// publication staffs, switched off rather than archived (EO-329, EO-476).
fn stand_down_local_agents(
    connection: &Connection,
    published: &[Value],
    now: i64,
) -> rusqlite::Result<i64> {
    let theirs: Vec<String> = published.iter().map(|agent| text_of(agent, "id")).collect();
    let staffed: Vec<String> = published
        .iter()
        .filter(|agent| {
            field(agent, "enabled") == json!(true) && field(agent, "archivedAt").is_null()
        })
        .map(|agent| text_of(agent, "role"))
        .collect();
    let mut stood = 0;
    for row in all(
        connection,
        "SELECT id, role, project_id, archived_at, enabled FROM agents",
        &[],
    )? {
        let id = js_text(&js(&row[0]));
        if theirs.contains(&id) || row[2] != Sql::Null || row[3] != Sql::Null || !boolean(&row[4]) {
            continue;
        }
        if !staffed.contains(&js_text(&js(&row[1]))) {
            continue;
        }
        connection.execute(
            "UPDATE agents SET enabled = 0, updated_at = ?2, revision = (agents.revision + 1) WHERE agents.id = ?1",
            rusqlite::params_from_iter([bound(&id), Sql::Integer(now)]),
        )?;
        stood += 1;
    }
    Ok(stood)
}

// ── managed/configuration.ts ─────────────────────────────────────────

/// `applySectionDocument(db, document)`: the organisation's configuration into this machine —
/// the catalogues before the agents attached to them — answered with how many rows it wrote.
pub fn apply_section_document(db: &Store, document: &Value) -> Outcome<Value> {
    if document.is_null() || is_undefined(document) {
        return Ok(json!(0));
    }
    let now = db.now();
    let mut written = 0_i64;
    for skill in list(document, "skills") {
        // A lock a person set here keeps the organisation's copy out (EO-714): held, and told by
        // the drain.
        let taken = db.write(|connection| {
            replica_catalogues::upsert_replica_skill_in(db.writer(), connection, &skill, None, now)
        })?;
        if let Err(problem) = taken {
            db.write(|connection| {
                replica_catalogues::hold_skill_copy(connection, &skill, &Value::Null, &problem, now)
            })?;
            continue;
        }
        written += 1;
    }
    for module in list(document, "modules") {
        db.write(|connection| {
            replica_catalogues::upsert_replica_module(db, connection, &module, now)?;
            let module_id = text_of(&module, "id");
            // Absent on a publication from before tests travelled, and absent leaves this
            // replica's cases alone.
            if let Some(Value::Array(tests)) = given(&module, "tests") {
                replica_catalogues::replace_replica_module_tests(connection, &module_id, &tests)?;
            }
            // Its history last, over the version the upsert filed (EO-772).
            if let Some(Value::Array(versions)) = given(&module, "versions") {
                replica_catalogues::replace_replica_module_versions(
                    connection, &module_id, &versions,
                )?;
            }
            Ok(())
        })?;
        written += 1;
    }
    let agents: Vec<Value> = list(document, "agents").iter().map(agent_of).collect();
    for agent in &agents {
        // Global, explicitly (EO-476) — unless this replica holds a newer copy from the record.
        let wrote = db.write(|connection| {
            let id = text_of(agent, "id");
            let revision = field(agent, "revision");
            if !takes_record_copy(connection, &id, &revision)? {
                return Ok(false);
            }
            upsert_replica_agent(connection, agent, &Value::Null, &revision, now)?;
            replace_replica_attachments(connection, agent, now)?;
            Ok(true)
        })?;
        if wrote {
            written += 1;
        }
    }
    if !agents.is_empty() {
        written += db.write(|connection| stand_down_local_agents(connection, &agents, now))?;
    }
    Ok(json!(written))
}

// ── projectMoveRepo.ts ───────────────────────────────────────────────

/// The one role that is never a project's own (EO-474).
const SYSTEM_ROLE: &str = "system";

/// `upsertReplicaProjectAgent(db, agent)`: one of a record-held project's own agents, into this
/// replica (EO-476) — `written`, `waiting` on its project, `kept` while the agents section is
/// unpublished and the row is here, `stale` where a newer copy is here, `refused` for a `system`
/// agent.
pub fn upsert_replica_project_agent(db: &Store, agent: &Value) -> Outcome<Value> {
    let project_id = field(agent, "projectId");
    let agent = {
        let mut parsed = agent_of(agent);
        if let Some(fields) = parsed.as_object_mut() {
            fields.insert("projectId".into(), project_id.clone());
        }
        parsed
    };
    let now = db.now();
    db.write(|connection| {
        if text_of(&agent, "role") == SYSTEM_ROLE {
            return Ok(json!("refused"));
        }
        let id = text_of(&agent, "id");
        let revision = field(&agent, "revision");
        if !takes_record_copy(connection, &id, &revision)? {
            return Ok(json!("stale"));
        }
        if !exists(connection, "projects", &js_text(&project_id))? {
            return Ok(json!("waiting"));
        }
        let here = agent_here(connection, &id)?.is_some();
        if here && !section_published(connection, "agents")? {
            return Ok(json!("kept"));
        }
        upsert_replica_agent(connection, &agent, &project_id, &revision, now)?;
        // A tombstone has no tool surface, and the upsert has just removed what it had.
        if field(&agent, "deletedAt").is_null() {
            replace_replica_attachments(connection, &agent, now)?;
        }
        Ok(json!("written"))
    })
}
