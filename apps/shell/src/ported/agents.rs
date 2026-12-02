//! Agents and what they are given: the catalogue reads that are only the database.
//!
//! Ported, each over the tables its TypeScript reads and nothing else:
//!
//! - `agents:list` — `listAgentViews` (`ipc/domainQueries.ts`) over `listAgents`: every row of
//!   `agents`, archived and deleted ones included, in the table's own order.
//! - `skills:list` — `listSkillsCommand` (`ipc/skillCommands.ts`): `listSkills`, each skill's
//!   usage from `run_events` (`skillUsageById`, `db/repos/skillUsageRepo.ts`), where it stands
//!   against the stale guardrail (`readGuards`, `skillState`) and, archived, the version that
//!   archived it (`skillArchiveOf`).
//! - `skills:versions` — `listSkillVersionsCommand`: `getSkill`, then `listSkillVersions`.
//! - `agentAttachments:list` — `listAgentAttachmentsCommand` over `getAgentAttachments` and
//!   `listAgentAttachments` (`db/repos/agentAttachmentsRepo.ts`): ids only, in catalogue order.
//! - `cliTools:list` and `agentCliTools:list` — `cliToolCommands.ts` over `cliToolsRepo.ts`.
//!
//! - `agents:listDetailed` — `listAgentDetails` (`ipc/configCommands.ts`): every agent but a
//!   deleted one, whether the registry ships its role (`isBuiltinRole`, `super::registry`), the
//!   prompt this build ships for it (`loadRolePrompt`: the role's file in the prompts directory,
//!   trimmed), and the steps naming it (`stepsNamingAgents`, on the current graph and every older
//!   version unfinished work is on). The prompts directory is the backend's `promptsDir`, which
//!   the shell knows only from the backend it starts, so the channel is registered by
//!   [`register_detailed`] with that directory handed in ([`DETAILED_CHANNELS`], recorded in
//!   `ported-agents-detailed.json` against a prompts directory of the recording's own).
//!
//! Nothing here answers more than the TypeScript does (invariant 11): ids for attachments, never
//! a server's definition, and no secret, since none of these tables holds one.
//!
//! Left with the backend, because each needs what only the backend holds:
//!
//! - `mcpServers:list` and `connectors:list` have moved to `connectors.rs`, on the ported secret
//!   store and the connectors fold in `registry.rs`.
//! - `jiraConnections:list` — `credentialsConfigured` is `hasToken(credentials, …)`, asked of the
//!   Jira credential store rather than the database.
//!
//! A row the TypeScript could not read — JSON that does not parse, a value its response schema
//! refuses — is an error here as it is there (`super::answer`). Those are not recorded: an
//! unpackaged backend words them in V8's own messages.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use super::store::Store;
use super::{check_void, received};
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 6] = [
    "agents:list",
    "skills:list",
    "skills:versions",
    "agentAttachments:list",
    "cliTools:list",
    "agentCliTools:list",
];

/// `GUARDS_KEY` (`ipc/configCommands.ts`).
const GUARDS_KEY: &str = "engine.guards";
/// `DEFAULT_SKILL_STALE_AFTER_RUNS` (`packages/core/src/schemas/skills.ts`).
const DEFAULT_SKILL_STALE_AFTER_RUNS: f64 = 20.0;

/// The channel the registry unblocked, registered with the prompts directory it reads
/// ([`register_detailed`]) and recorded on its own (`ported-agents-detailed.json`).
pub const DETAILED_CHANNELS: [&str; 1] = ["agents:listDetailed"];

/// `agents:listDetailed`, reading the role prompts from `prompts` — the directory the backend's
/// `promptsDir` is (`super::registry::development_prompts_dir` for the backend the shell starts).
pub fn register_detailed(router: Router, store: Arc<Store>, prompts: PathBuf) -> Router {
    router.with("agents:listDetailed", move |request: Request| -> Answer {
        super::answer(&request, check_void, |()| {
            let agents =
                store.read(|connection| Ok(list_agent_details(connection, &prompts)))??;
            Ok(json!({ "agents": agents }))
        })
    })
}

pub fn register(router: Router, store: Arc<Store>) -> Router {
    let agents = Arc::clone(&store);
    let skills = Arc::clone(&store);
    let versions = Arc::clone(&store);
    let attachments = Arc::clone(&store);
    let tools = Arc::clone(&store);
    router
        .with("agents:list", move |request: Request| -> Answer {
            super::answer(&request, check_void, |()| {
                let agents = agents.read(list_agents)??;
                Ok(json!({ "agents": agents }))
            })
        })
        .with("skills:list", move |request: Request| -> Answer {
            super::answer(&request, include_archived, |include| {
                let threshold = stale_after_runs(skills.setting(GUARDS_KEY)?);
                let listed =
                    skills.read(|connection| Ok(list_skills(connection, include, threshold)))??;
                Ok(json!({ "skills": listed }))
            })
        })
        .with("skills:versions", move |request: Request| -> Answer {
            super::answer(&request, skill_id, |id| {
                versions.read(|connection| Ok(skill_versions(connection, &id)))?
            })
        })
        .with("agentAttachments:list", move |request: Request| -> Answer {
            super::answer(&request, agent_id, |agent| {
                attachments
                    .read(|connection| Ok(agent_attachments(connection, agent.as_deref())))?
            })
        })
        .with("cliTools:list", move |request: Request| -> Answer {
            super::answer(&request, include_archived, |include| {
                let rows = tools.read(|connection| Ok(cli_tools(connection, include)))??;
                Ok(json!({ "cliTools": rows }))
            })
        })
        .with("agentCliTools:list", move |request: Request| -> Answer {
            super::answer(&request, agent_id, |agent| {
                store.read(|connection| Ok(agent_cli_tools(connection, agent.as_deref())))?
            })
        })
}

// ── Payloads ────────────────────────────────────────────────────────

/// `z.object({ … })`: anything but an object is refused before its fields are read.
fn object(payload: Option<&Value>) -> Result<&Map<String, Value>, Vec<String>> {
    match payload {
        Some(Value::Object(fields)) => Ok(fields),
        _ => Err(vec![format!(
            "Invalid input: expected object, received {}",
            received(payload)
        )]),
    }
}

/// `z.object({ includeArchived: z.boolean().optional() })`, as `includeArchived ?? false`.
fn include_archived(payload: Option<&Value>) -> Result<bool, Vec<String>> {
    match object(payload)?.get("includeArchived") {
        None => Ok(false),
        Some(Value::Bool(include)) => Ok(*include),
        other => Err(vec![format!(
            "Invalid input: expected boolean, received {}",
            received(other)
        )]),
    }
}

/// `z.object({ agentId: z.string().optional() })`.
fn agent_id(payload: Option<&Value>) -> Result<Option<String>, Vec<String>> {
    match object(payload)?.get("agentId") {
        None => Ok(None),
        Some(Value::String(id)) => Ok(Some(id.clone())),
        other => Err(vec![format!(
            "Invalid input: expected string, received {}",
            received(other)
        )]),
    }
}

/// `z.object({ id: z.string() })`.
fn skill_id(payload: Option<&Value>) -> Result<String, Vec<String>> {
    match object(payload)?.get("id") {
        Some(Value::String(id)) => Ok(id.clone()),
        other => Err(vec![format!(
            "Invalid input: expected string, received {}",
            received(other)
        )]),
    }
}

// ── Agents ──────────────────────────────────────────────────────────

/// `listAgentViews`. `listAgents` is a select with no order, which SQLite answers in rowid order.
/// Every column is mapped as it is read, so a `config` that is not JSON fails the whole list.
fn list_agents(connection: &Connection) -> rusqlite::Result<Result<Vec<Value>, String>> {
    let mut statement = connection.prepare_cached(
        "SELECT id, name, role, provider, model, config, enabled, archived_at, deleted_at, project_id
         FROM agents ORDER BY rowid",
    )?;
    let rows = statement.query_map([], |row| {
        (0..10)
            .map(|index| row.get::<_, Sql>(index))
            .collect::<rusqlite::Result<Vec<Sql>>>()
    })?;
    let mut agents = Vec::new();
    for row in rows {
        let row = row?;
        let agent = (|| {
            json_column(&row[5], "agents.config")?;
            Ok(json!({
                "id": text(&row[0], "agents.id")?,
                "name": text(&row[1], "agents.name")?,
                "role": text(&row[2], "agents.role")?,
                "provider": text(&row[3], "agents.provider")?,
                "model": text_or_null(&row[4], "agents.model")?,
                "enabled": flag(&row[6]),
                "archivedAt": number_or_null(&row[7], "agents.archived_at")?,
                "deletedAt": number_or_null(&row[8], "agents.deleted_at")?,
                "projectId": text_or_null(&row[9], "agents.project_id")?,
            }))
        })();
        match agent {
            Ok(agent) => agents.push(agent),
            Err(error) => return Ok(Err(error)),
        }
    }
    Ok(Ok(agents))
}

/// `listAgentDetails` (`ipc/configCommands.ts`): every agent but a deleted one, in the table's
/// order, with what this build ships for its role (`loadRolePrompt`, read from `prompts` for each
/// agent as the TypeScript reads it), whether the registry ships the role (`isBuiltinRole`), and
/// the steps that name it (`stepsNamingAgents`).
fn list_agent_details(connection: &Connection, prompts: &Path) -> Result<Vec<Value>, String> {
    let naming = steps_naming_agents(connection)?;
    let mut statement = connection
        .prepare_cached(
            "SELECT id, name, role, provider, model, config, enabled, archived_at, deleted_at, project_id, instructions
             FROM agents ORDER BY rowid",
        )
        .map_err(|error| error.to_string())?;
    let rows: Vec<Vec<Sql>> = statement
        .query_map([], |row| {
            (0..11)
                .map(|index| row.get::<_, Sql>(index))
                .collect::<rusqlite::Result<Vec<Sql>>>()
        })
        .and_then(Iterator::collect)
        .map_err(|error| error.to_string())?;
    let mut agents = Vec::new();
    for row in rows {
        let config = json_column(&row[5], "agents.config")?;
        if row[8] != Sql::Null {
            continue;
        }
        let id = text(&row[0], "agents.id")?;
        let role = text(&row[2], "agents.role")?;
        // `z.record(z.string(), z.unknown())`: anything but an object fails the answer.
        if !config.is_object() {
            return Err("agents.config is not an object".into());
        }
        let steps = naming.get(&id).cloned().unwrap_or_default();
        let mut pipelines: Vec<&Value> = Vec::new();
        for step in &steps {
            if !pipelines.contains(&&step["pipelineId"]) {
                pipelines.push(&step["pipelineId"]);
            }
        }
        let pipeline_count = pipelines.len();
        agents.push(json!({
            "id": id,
            "name": text(&row[1], "agents.name")?,
            "role": role,
            "provider": text(&row[3], "agents.provider")?,
            "model": text_or_null(&row[4], "agents.model")?,
            "enabled": flag(&row[6]),
            "archivedAt": number_or_null(&row[7], "agents.archived_at")?,
            "instructions": text(&row[10], "agents.instructions")?,
            "defaultInstructions": super::registry::load_role_prompt(prompts, &role)?,
            "builtin": super::registry::is_builtin_role(&role),
            "config": config,
            "projectId": text_or_null(&row[9], "agents.project_id")?,
            "pipelineCount": pipeline_count,
            "steps": steps,
        }));
    }
    Ok(agents)
}

/// `stepsNamingAgents`: every agent step of every pipeline but a trial's, archived ones
/// included, on the current graph and on every older version unfinished work still runs on, by
/// the agent it names.
fn steps_naming_agents(connection: &Connection) -> Result<HashMap<String, Vec<Value>>, String> {
    use super::items;
    let columns = super::pipelines::PIPELINE_JSON.join(", ");
    let pipelines = items::all(
        connection,
        &format!(
            "SELECT id, name, {columns} FROM pipelines WHERE trial_at IS NULL ORDER BY position ASC, id ASC"
        ),
        &[],
    )?;
    let mut by_agent: HashMap<String, Vec<Value>> = HashMap::new();
    let mut seen: Vec<String> = Vec::new();
    let mut names: HashMap<String, String> = HashMap::new();
    for mut row in pipelines {
        for (index, column) in super::pipelines::PIPELINE_JSON.iter().enumerate() {
            items::json_column(&row[2 + index], column)?;
        }
        let id = items::text(items::take(&mut row, 0), "pipelines.id")?;
        let name = items::text(items::take(&mut row, 1), "pipelines.name")?;
        // `new Map(…)`: a second row under one id keeps the first one's place, the last name.
        if !names.contains_key(&id) {
            seen.push(id.clone());
        }
        names.insert(id, name);
    }
    let mut add = |step: &items::Step, pipeline_id: &str, name: &str, version: Value| {
        if step.kind != "agent" {
            return;
        }
        let Some(agent) = &step.agent_id else {
            return;
        };
        by_agent.entry(agent.clone()).or_default().push(json!({
            "stepId": step.id,
            "stepName": step.name,
            "pipelineId": pipeline_id,
            "pipelineName": name,
            "version": version,
        }));
    };
    for pipeline_id in &seen {
        let name = names.get(pipeline_id).cloned().unwrap_or_default();
        let steps = items::all(
            connection,
            &format!(
                "SELECT {} FROM pipeline_steps WHERE pipeline_id = ?1 AND retired_version IS NULL ORDER BY position ASC",
                items::STEP_COLUMNS
            ),
            &[Sql::Text(pipeline_id.clone())],
        )?;
        for step in steps {
            add(&items::live_step(step)?, pipeline_id, &name, Value::Null);
        }
        for (number, steps, _) in super::knowledge::older_versions_in_use(connection, pipeline_id)?
        {
            for step in &steps {
                add(step, pipeline_id, &name, number.clone());
            }
        }
    }
    Ok(by_agent)
}

// ── Skills ──────────────────────────────────────────────────────────

/// `readGuards(db).skillStaleAfterRuns`: the saved guardrails spread over the defaults, so only
/// an object's own key replaces the default, whatever it holds. `skillState` compares with `>=`,
/// which makes a number of whatever is there ([`js_number`]).
fn stale_after_runs(guards: Option<Value>) -> f64 {
    match guards {
        Some(Value::Object(saved)) => saved
            .get("skillStaleAfterRuns")
            .map_or(DEFAULT_SKILL_STALE_AFTER_RUNS, js_number),
        _ => DEFAULT_SKILL_STALE_AFTER_RUNS,
    }
}

/// One skill's usage as `skillUsageById` builds it, the two times still as SQLite answered them.
#[derive(Clone)]
pub(crate) struct Usage {
    runs_delivered: i64,
    runs_loaded: i64,
    last_loaded_at: Sql,
    deliveries_since_load: i64,
}

impl Usage {
    /// `SkillUsage`, as `skillDueForArchive` reads it.
    pub(crate) fn to_json(&self) -> Value {
        serde_json::json!({
            "runsDelivered": self.runs_delivered,
            "runsLoaded": self.runs_loaded,
            "lastLoadedAt": crate::core::store::sql::js(&self.last_loaded_at),
            "deliveriesSinceLoad": self.deliveries_since_load,
        })
    }

    /// `usage.deliveriesSinceLoad`.
    pub(crate) fn deliveries_since_load(&self) -> i64 {
        self.deliveries_since_load
    }
}

impl Default for Usage {
    /// `NO_SKILL_USAGE`.
    fn default() -> Self {
        Self {
            runs_delivered: 0,
            runs_loaded: 0,
            last_loaded_at: Sql::Null,
            deliveries_since_load: 0,
        }
    }
}

/// `skillLoadsQuery` (`db/repos/skillUsageRepo.ts`), as it is.
const SKILL_LOADS: &str = "
    with loads as materialized (
      select run_id, ts, payload from run_events where type = 'skill_loaded'
    )
    select json_extract(payload, '$.skillId') as \"id\", count(distinct run_id) as \"runs\", max(ts) as \"at\"
    from loads
    group by 1";

/// `skillDeliveriesQuery`, as it is.
const SKILL_DELIVERIES: &str = "
    with deliveries as materialized (
      select run_id, ts, payload from run_events where type = 'skills_delivered'
    ),
    loads as materialized (
      select ts, payload from run_events where type = 'skill_loaded'
    ),
    settled as materialized (
      select run_id from run_events where type = 'skills_settled'
    ),
    restores as (
      select skill_versions.skill_id as id, skill_versions.created_at as at from skill_versions where skill_versions.action = 'restore'
    ),
    newest as (
      select id, max(at) as at from (
        select json_extract(payload, '$.skillId') as id, ts as at from loads
        union all
        select id, at from restores
      ) group by 1
    )
    select given.value as \"id\",
      count(distinct d.run_id) as \"runs\",
      count(distinct case when (newest.at is null or d.ts > newest.at) and d.run_id in (select run_id from settled) then d.run_id end) as \"since\"
    from deliveries d
    join json_each(d.payload, '$.skillIds') given
    left join newest on newest.id = given.value
    group by given.value";

/// `skillUsageById`. A JavaScript `Map` keyed by what SQLite answered: only a text key can be a
/// skill's id, so no other is kept.
pub(crate) fn skill_usage(connection: &Connection) -> rusqlite::Result<HashMap<String, Usage>> {
    let mut usage: HashMap<String, Usage> = HashMap::new();
    let mut loads = connection.prepare_cached(SKILL_LOADS)?;
    let rows = loads.query_map([], |row| {
        Ok((
            row.get::<_, Sql>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, Sql>(2)?,
        ))
    })?;
    for row in rows {
        let (id, runs, at) = row?;
        if let Sql::Text(id) = id {
            usage.insert(
                id,
                Usage {
                    runs_loaded: runs,
                    last_loaded_at: at,
                    ..Usage::default()
                },
            );
        }
    }
    let mut deliveries = connection.prepare_cached(SKILL_DELIVERIES)?;
    let rows = deliveries.query_map([], |row| {
        Ok((
            row.get::<_, Sql>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (id, runs, since) = row?;
        if let Sql::Text(id) = id {
            let entry = usage.entry(id).or_default();
            entry.runs_delivered = runs;
            entry.deliveries_since_load = since;
        }
    }
    Ok(usage)
}

/// `listSkillsCommand`: every skill by slug, each with its usage, its state and its archive.
fn list_skills(
    connection: &Connection,
    include_archived: bool,
    stale_after_runs: f64,
) -> Result<Vec<Value>, String> {
    let sql = |error: rusqlite::Error| error.to_string();
    let usage = skill_usage(connection).map_err(sql)?;
    let rows = skill_rows(connection).map_err(sql)?;
    let mut listed = Vec::new();
    for row in rows {
        // `listSkills` maps every row, archived or not, before it filters.
        let files = json_column(&row.files, "skills.files")?;
        if !include_archived && !matches!(row.archived_at, Sql::Null) {
            continue;
        }
        let used = match &row.id {
            Sql::Text(id) => usage.get(id).cloned().unwrap_or_default(),
            _ => Usage::default(),
        };
        let created_by = created_by(&row.created_by);
        let locked = flag(&row.locked);
        let state = if !matches!(row.archived_at, Sql::Null) {
            "archived"
        } else if created_by == "agent"
            && !locked
            && (used.deliveries_since_load as f64) >= stale_after_runs
        {
            "stale"
        } else {
            "active"
        };
        let archive = if matches!(row.archived_at, Sql::Null) {
            Value::Null
        } else {
            skill_archive(connection, &row.id)?
        };
        let mut skill = skill_view(&row, &files, created_by, locked)?;
        skill.insert(
            "usage".into(),
            json!({
                "runsDelivered": used.runs_delivered,
                "runsLoaded": used.runs_loaded,
                "lastLoadedAt": number_or_null(&used.last_loaded_at, "skill_loaded.ts")?,
                "deliveriesSinceLoad": used.deliveries_since_load,
            }),
        );
        skill.insert("state".into(), json!(state));
        skill.insert("archive".into(), archive);
        listed.push(Value::Object(skill));
    }
    Ok(listed)
}

/// One `skills` row, as SQLite holds it.
struct SkillRow {
    id: Sql,
    slug: Sql,
    name: Sql,
    description: Sql,
    body: Sql,
    files: Sql,
    disable_model_invocation: Sql,
    enabled: Sql,
    scope: Sql,
    scope_id: Sql,
    created_at: Sql,
    updated_at: Sql,
    archived_at: Sql,
    created_by: Sql,
    locked: Sql,
}

/// `listSkills`' select: every row, by slug.
fn skill_rows(connection: &Connection) -> rusqlite::Result<Vec<SkillRow>> {
    let mut statement = connection.prepare_cached(
        "SELECT id, slug, name, description, body, files, disable_model_invocation, enabled, scope,
                scope_id, created_at, updated_at, archived_at, created_by, locked
         FROM skills ORDER BY slug ASC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(SkillRow {
            id: row.get(0)?,
            slug: row.get(1)?,
            name: row.get(2)?,
            description: row.get(3)?,
            body: row.get(4)?,
            files: row.get(5)?,
            disable_model_invocation: row.get(6)?,
            enabled: row.get(7)?,
            scope: row.get(8)?,
            scope_id: row.get(9)?,
            created_at: row.get(10)?,
            updated_at: row.get(11)?,
            archived_at: row.get(12)?,
            created_by: row.get(13)?,
            locked: row.get(14)?,
        })
    })?;
    rows.collect()
}

/// `toSkill`, as `SkillSchema` lets it through.
fn skill_view(
    row: &SkillRow,
    files: &Value,
    created_by: &str,
    locked: bool,
) -> Result<Map<String, Value>, String> {
    let fields = json!({
        "id": text(&row.id, "skills.id")?,
        "slug": text(&row.slug, "skills.slug")?,
        "name": text(&row.name, "skills.name")?,
        "description": text(&row.description, "skills.description")?,
        "body": text(&row.body, "skills.body")?,
        "files": skill_files(files),
        "disableModelInvocation": flag(&row.disable_model_invocation),
        "enabled": flag(&row.enabled),
        "scope": skill_scope(&row.scope, &row.scope_id)?,
        "createdAt": number(&row.created_at, "skills.created_at")?,
        "updatedAt": number(&row.updated_at, "skills.updated_at")?,
        "archivedAt": number_or_null(&row.archived_at, "skills.archived_at")?,
        "createdBy": created_by,
        "locked": locked,
    });
    match fields {
        Value::Object(fields) => Ok(fields),
        _ => Err("a skill is an object".into()),
    }
}

/// `row.createdBy === "agent" ? "agent" : "person"`.
fn created_by(value: &Sql) -> &'static str {
    match value {
        Sql::Text(by) if by == "agent" => "agent",
        _ => "person",
    }
}

/// `toScope`, then `SkillScopeSchema`: a project or workspace scope with no id is `""`, which
/// the schema's `min(1)` refuses, and so is a kind this build does not know.
fn skill_scope(scope: &Sql, scope_id: &Sql) -> Result<Value, String> {
    let id = || match scope_id {
        Sql::Text(id) if !id.is_empty() => Ok(id.clone()),
        _ => Err(format!("skills.scope_id {scope_id:?} is not a scope's id")),
    };
    match scope {
        Sql::Text(kind) if kind == "global" => Ok(json!({ "kind": "global" })),
        Sql::Text(kind) if kind == "project" => {
            Ok(json!({ "kind": "project", "projectId": id()? }))
        }
        Sql::Text(kind) if kind == "workspace" => {
            Ok(json!({ "kind": "workspace", "workspaceId": id()? }))
        }
        _ => Err(format!("skills.scope {scope:?} is not a scope")),
    }
}

/// `toFiles`: the entries of a list that are objects with a string `path` and `content`.
fn skill_files(value: &Value) -> Value {
    let Value::Array(entries) = value else {
        return json!([]);
    };
    Value::Array(
        entries
            .iter()
            .filter_map(|entry| match (entry.get("path"), entry.get("content")) {
                (Some(Value::String(path)), Some(Value::String(content))) if entry.is_object() => {
                    Some(json!({ "path": path, "content": content }))
                }
                _ => None,
            })
            .collect(),
    )
}

/// `skillArchiveOf` for an archived skill: its newest `archive` version, or null.
fn skill_archive(connection: &Connection, skill: &Sql) -> Result<Value, String> {
    let row = connection
        .prepare_cached(
            "SELECT id, files, author_kind, author_id, report FROM skill_versions
             WHERE skill_id = ?1 AND action = 'archive'
             ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .and_then(|mut statement| {
            statement
                .query_row([skill], |row| {
                    Ok((
                        row.get::<_, Sql>(0)?,
                        row.get::<_, Sql>(1)?,
                        row.get::<_, Sql>(2)?,
                        row.get::<_, Sql>(3)?,
                        row.get::<_, Sql>(4)?,
                    ))
                })
                .optional()
        })
        .map_err(|error| error.to_string())?;
    let Some((id, files, author_kind, author_id, report)) = row else {
        return Ok(Value::Null);
    };
    // `toVersion` maps the whole row.
    json_column(&files, "skill_versions.files")?;
    let report = version_report(&report)?;
    let runs_without_load = match &report {
        Value::Object(report) if report.get("kind") == Some(&json!("unused")) => report
            .get("runsWithoutLoad")
            .cloned()
            .unwrap_or(Value::Null),
        _ => Value::Null,
    };
    Ok(json!({
        "versionId": text(&id, "skill_versions.id")?,
        "author": author(&author_kind, &author_id)?,
        "runsWithoutLoad": runs_without_load,
    }))
}

/// `listSkillVersionsCommand`.
fn skill_versions(connection: &Connection, id: &str) -> Result<Value, String> {
    let sql = |error: rusqlite::Error| error.to_string();
    let files: Option<Sql> = connection
        .prepare_cached("SELECT files FROM skills WHERE id = ?1")
        .and_then(|mut statement| statement.query_row([id], |row| row.get(0)).optional())
        .map_err(sql)?;
    let Some(files) = files else {
        return Ok(json!({ "versions": [], "problem": "That skill no longer exists." }));
    };
    // `getSkill` maps the row it finds.
    json_column(&files, "skills.files")?;
    let mut statement = connection
        .prepare_cached(
            "SELECT id, skill_id, action, description, body, files, author_kind, author_id,
                    restored_from, report, created_at
             FROM skill_versions WHERE skill_id = ?1
             ORDER BY created_at DESC, id DESC",
        )
        .map_err(sql)?;
    let rows = statement
        .query_map([id], |row| {
            (0..11)
                .map(|index| row.get::<_, Sql>(index))
                .collect::<rusqlite::Result<Vec<Sql>>>()
        })
        .map_err(sql)?;
    let mut versions = Vec::new();
    for row in rows {
        let row = row.map_err(sql)?;
        let files = json_column(&row[5], "skill_versions.files")?;
        versions.push(json!({
            "id": text(&row[0], "skill_versions.id")?,
            "skillId": text(&row[1], "skill_versions.skill_id")?,
            "action": version_action(&row[2]),
            "description": text(&row[3], "skill_versions.description")?,
            "body": text(&row[4], "skill_versions.body")?,
            "files": skill_files(&files),
            "author": author(&row[6], &row[7])?,
            "restoredFrom": text_or_null(&row[8], "skill_versions.restored_from")?,
            "report": version_report(&row[9])?,
            "createdAt": number(&row[10], "skill_versions.created_at")?,
        }));
    }
    Ok(json!({ "versions": versions, "problem": null }))
}

/// `SkillVersionActionSchema.safeParse(row.action)`, `edit` where it fails.
fn version_action(action: &Sql) -> &str {
    const ACTIONS: [&str; 9] = [
        "create", "edit", "enable", "disable", "archive", "restore", "lock", "unlock", "sync",
    ];
    match action {
        Sql::Text(action) => ACTIONS
            .iter()
            .find(|known| **known == action.as_str())
            .copied()
            .unwrap_or("edit"),
        _ => "edit",
    }
}

/// `toAuthor`: a kind this build does not know, or one that needs an id and has none, is the
/// record's.
fn author(kind: &Sql, id: &Sql) -> Result<Value, String> {
    let Sql::Text(kind) = kind else {
        return Ok(json!({ "kind": "record" }));
    };
    let with_id = |key: &str| -> Result<Value, String> {
        Ok(json!({ "kind": kind, key: text(id, "skill_versions.author_id")? }))
    };
    match (kind.as_str(), id) {
        ("person", _) => Ok(json!({ "kind": "person" })),
        ("run", id) if !matches!(id, Sql::Null) => with_id("runId"),
        ("consolidation", id) if !matches!(id, Sql::Null) => with_id("consolidationId"),
        ("agent", id) if !matches!(id, Sql::Null) => with_id("agentId"),
        ("eo", _) => Ok(json!({ "kind": "eo" })),
        _ => Ok(json!({ "kind": "record" })),
    }
}

/// `SkillVersionReportSchema.safeParse(row.report).data ?? null`, after drizzle's `JSON.parse`.
fn version_report(column: &Sql) -> Result<Value, String> {
    let report = json_column(column, "skill_versions.report")?;
    Ok(report_of(&report).unwrap_or(Value::Null))
}

/// `SkillVersionReportSchema`'s output: the union's member, its unknown keys dropped.
fn report_of(report: &Value) -> Option<Value> {
    let report = report.as_object()?;
    match report.get("kind")?.as_str()? {
        "consolidation" => {
            let evidence = report
                .get("evidence")?
                .as_array()?
                .iter()
                .map(|entry| {
                    let entry = entry.as_object()?;
                    Some(json!({
                        "entryId": entry.get("entryId")?.as_str()?,
                        "body": string_or_null(entry.get("body")?)?,
                        "itemKey": string_or_null(entry.get("itemKey")?)?,
                    }))
                })
                .collect::<Option<Vec<Value>>>()?;
            let item_keys = report
                .get("itemKeys")?
                .as_array()?
                .iter()
                .map(|key| key.as_str().map(|key| json!(key)))
                .collect::<Option<Vec<Value>>>()?;
            let diff = string_or_null(report.get("diff")?)?;
            Some(json!({
                "kind": "consolidation",
                "evidence": evidence,
                "itemKeys": item_keys,
                "diff": diff,
            }))
        }
        "unused" => {
            // `z.number().int().nonnegative()`: zod's `int` is a safe integer.
            let runs = report.get("runsWithoutLoad")?.as_f64()?;
            let safe = runs.fract() == 0.0 && runs.abs() <= 9_007_199_254_740_991.0;
            (safe && runs >= 0.0)
                .then(|| json!({ "kind": "unused", "runsWithoutLoad": js_number_value(runs) }))
        }
        _ => None,
    }
}

/// `z.string().nullable()`.
fn string_or_null(value: &Value) -> Option<Value> {
    match value {
        Value::Null | Value::String(_) => Some(value.clone()),
        _ => None,
    }
}

// ── Attachments ─────────────────────────────────────────────────────

/// `listMcpServers(db, true)`'s ids, by name. Each row is mapped as it is read, so JSON that
/// does not parse in any of its four JSON columns fails the answer.
fn server_order(connection: &Connection) -> Result<Vec<Sql>, String> {
    let mut statement = connection
        .prepare_cached(
            "SELECT id, args, headers, env_names, connector FROM mcp_servers ORDER BY name ASC",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            (0..5)
                .map(|index| row.get::<_, Sql>(index))
                .collect::<rusqlite::Result<Vec<Sql>>>()
        })
        .map_err(|error| error.to_string())?;
    let mut ids = Vec::new();
    for row in rows {
        let mut row = row.map_err(|error| error.to_string())?;
        for (index, column) in ["args", "headers", "env_names", "connector"]
            .iter()
            .enumerate()
        {
            json_column(&row[index + 1], column)?;
        }
        ids.push(row.swap_remove(0));
    }
    Ok(ids)
}

/// `listSkills(db, true)`'s ids, by slug, each row's files parsed as `toSkill` parses them.
fn skill_order(connection: &Connection) -> Result<Vec<Sql>, String> {
    let mut statement = connection
        .prepare_cached("SELECT id, files FROM skills ORDER BY slug ASC")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?)))
        .map_err(|error| error.to_string())?;
    let mut ids = Vec::new();
    for row in rows {
        let (id, files) = row.map_err(|error| error.to_string())?;
        json_column(&files, "skills.files")?;
        ids.push(id);
    }
    Ok(ids)
}

/// `listCliTools(db, true)`'s ids, by name and then command.
fn cli_tool_order(connection: &Connection) -> Result<Vec<Sql>, String> {
    let mut statement = connection
        .prepare_cached("SELECT id FROM cli_tools ORDER BY name ASC, command ASC")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| row.get::<_, Sql>(0))
        .map_err(|error| error.to_string())?;
    rows.collect::<rusqlite::Result<Vec<Sql>>>()
        .map_err(|error| error.to_string())
}

/// Every `(agent_id, other)` pair of a join table, or one agent's others.
fn pairs(
    connection: &Connection,
    table: &str,
    column: &str,
    agent: Option<&str>,
) -> Result<Vec<(Sql, Sql)>, String> {
    let sql = |error: rusqlite::Error| error.to_string();
    let query = match agent {
        Some(_) => format!("SELECT agent_id, {column} FROM {table} WHERE agent_id = ?1"),
        None => format!("SELECT agent_id, {column} FROM {table}"),
    };
    let mut statement = connection.prepare(&query).map_err(sql)?;
    let map = |row: &rusqlite::Row<'_>| Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?));
    let rows = match agent {
        Some(agent) => statement.query_map([agent], map),
        None => statement.query_map([], map),
    }
    .map_err(sql)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)
}

/// `order.filter((id) => attached.has(id))`, as the strings the schema wants.
fn in_order(order: &[Sql], attached: &[&Sql], what: &str) -> Result<Vec<Value>, String> {
    order
        .iter()
        .filter(|id| attached.contains(id))
        .map(|id| text(id, what).map(Value::String))
        .collect()
}

/// The agents a join table names, as `[...new Set(…)].sort()` orders them: by UTF-16 code unit.
fn sorted_agents<'a>(pairs: impl Iterator<Item = &'a Sql>) -> Result<Vec<String>, String> {
    let mut agents: Vec<String> = Vec::new();
    for agent in pairs {
        let agent = text(agent, "agent_id")?;
        if !agents.contains(&agent) {
            agents.push(agent);
        }
    }
    agents.sort_by(|a, b| utf16_order(a, b));
    Ok(agents)
}

fn utf16_order(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// `listAgentAttachmentsCommand`: one agent's, as a list of one even when it has nothing; or every
/// agent that has something.
fn agent_attachments(connection: &Connection, agent: Option<&str>) -> Result<Value, String> {
    let servers = server_order(connection)?;
    let skills = skill_order(connection)?;
    let attached_servers = pairs(connection, "agent_mcp_servers", "server_id", agent)?;
    let attached_skills = pairs(connection, "agent_skills", "skill_id", agent)?;
    let row = |agent: &str| -> Result<Value, String> {
        let of = |pairs: &'_ [(Sql, Sql)]| -> Vec<Sql> {
            pairs
                .iter()
                .filter(|(id, _)| matches!(id, Sql::Text(id) if id == agent))
                .map(|(_, other)| other.clone())
                .collect()
        };
        let server_ids = of(&attached_servers);
        let skill_ids = of(&attached_skills);
        Ok(json!({
            "agentId": agent,
            "mcpServerIds": in_order(&servers, &server_ids.iter().collect::<Vec<_>>(), "mcp_servers.id")?,
            "skillIds": in_order(&skills, &skill_ids.iter().collect::<Vec<_>>(), "skills.id")?,
        }))
    };
    let attachments = match agent {
        Some(agent) => vec![row(agent)?],
        None => sorted_agents(
            attached_servers
                .iter()
                .chain(attached_skills.iter())
                .map(|(agent, _)| agent),
        )?
        .iter()
        .map(|agent| row(agent))
        .collect::<Result<Vec<_>, _>>()?,
    };
    Ok(json!({ "attachments": attachments }))
}

// ── Command-line tools ──────────────────────────────────────────────

/// `listCliTools`: by name and then command, archived ones only when asked for.
fn cli_tools(connection: &Connection, include_archived: bool) -> Result<Vec<Value>, String> {
    let sql = |error: rusqlite::Error| error.to_string();
    let mut statement = connection
        .prepare_cached(
            "SELECT id, name, command, description, archived_at, created_at, updated_at
             FROM cli_tools ORDER BY name ASC, command ASC",
        )
        .map_err(sql)?;
    let rows = statement
        .query_map([], |row| {
            (0..7)
                .map(|index| row.get::<_, Sql>(index))
                .collect::<rusqlite::Result<Vec<Sql>>>()
        })
        .map_err(sql)?;
    let mut tools = Vec::new();
    for row in rows {
        let row = row.map_err(sql)?;
        if !include_archived && !matches!(row[4], Sql::Null) {
            continue;
        }
        tools.push(json!({
            "id": text(&row[0], "cli_tools.id")?,
            "name": text(&row[1], "cli_tools.name")?,
            "command": text(&row[2], "cli_tools.command")?,
            "description": text(&row[3], "cli_tools.description")?,
            "archivedAt": number_or_null(&row[4], "cli_tools.archived_at")?,
            "createdAt": number(&row[5], "cli_tools.created_at")?,
            "updatedAt": number(&row[6], "cli_tools.updated_at")?,
        }));
    }
    Ok(tools)
}

/// `listAgentCliToolsCommand`, in the shape of [`agent_attachments`].
fn agent_cli_tools(connection: &Connection, agent: Option<&str>) -> Result<Value, String> {
    let order = cli_tool_order(connection)?;
    let attached = pairs(connection, "agent_cli_tools", "cli_tool_id", agent)?;
    let row = |agent: &str| -> Result<Value, String> {
        let ids: Vec<&Sql> = attached
            .iter()
            .filter(|(id, _)| matches!(id, Sql::Text(id) if id == agent))
            .map(|(_, tool)| tool)
            .collect();
        Ok(json!({ "agentId": agent, "cliToolIds": in_order(&order, &ids, "cli_tools.id")? }))
    };
    let attachments = match agent {
        Some(agent) => vec![row(agent)?],
        None => sorted_agents(attached.iter().map(|(agent, _)| agent))?
            .iter()
            .map(|agent| row(agent))
            .collect::<Result<Vec<_>, _>>()?,
    };
    Ok(json!({ "attachments": attachments }))
}

// ── Columns, as drizzle maps them and the response schema takes them ─────

/// A text column `z.string()` takes.
fn text(value: &Sql, column: &str) -> Result<String, String> {
    match value {
        Sql::Text(text) => Ok(text.clone()),
        other => Err(format!("{column} is {other:?}, not a string")),
    }
}

/// `z.string().nullable()`.
fn text_or_null(value: &Sql, column: &str) -> Result<Value, String> {
    match value {
        Sql::Null => Ok(Value::Null),
        other => text(other, column).map(Value::String),
    }
}

/// An integer column `z.number()` takes: better-sqlite3 answers a JavaScript number, and a text
/// SQLite kept as text is refused.
fn number(value: &Sql, column: &str) -> Result<Value, String> {
    match value {
        Sql::Integer(number) => Ok(js_number_value(*number as f64)),
        Sql::Real(number) if number.is_finite() => Ok(js_number_value(*number)),
        other => Err(format!("{column} is {other:?}, not a number")),
    }
}

/// `z.number().nullable()`.
fn number_or_null(value: &Sql, column: &str) -> Result<Value, String> {
    match value {
        Sql::Null => Ok(Value::Null),
        other => number(other, column),
    }
}

/// A JavaScript number as JSON prints it: an integral one has no fraction.
fn js_number_value(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 9.2e18 {
        json!(number as i64)
    } else {
        json!(number)
    }
}

/// Drizzle's boolean column: `Number(value) === 1`.
fn flag(value: &Sql) -> bool {
    let number = match value {
        Sql::Null => 0.0,
        Sql::Integer(number) => *number as f64,
        Sql::Real(number) => *number,
        Sql::Text(text) => js_string_number(text),
        Sql::Blob(bytes) => js_string_number(&String::from_utf8_lossy(bytes)),
    };
    number == 1.0
}

/// Drizzle's JSON column: `JSON.parse` of the text, null left null.
fn json_column(value: &Sql, column: &str) -> Result<Value, String> {
    match value {
        Sql::Null => Ok(Value::Null),
        Sql::Text(text) => serde_json::from_str(text).map_err(|error| format!("{column}: {error}")),
        Sql::Integer(number) => Ok(json!(number)),
        Sql::Real(number) => Ok(json!(number)),
        Sql::Blob(_) => Err(format!("{column} is a blob")),
    }
}

/// JavaScript's `Number(value)` of a JSON value.
fn js_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        Value::Number(number) => number.as_f64().unwrap_or(f64::NAN),
        Value::String(text) => js_string_number(text),
        // An array is its elements joined with commas: none is "", and two or more hold a comma.
        Value::Array(elements) => match elements.as_slice() {
            [] => 0.0,
            [Value::Null] => 0.0,
            [element @ (Value::Number(_) | Value::String(_) | Value::Array(_))] => {
                js_number(element)
            }
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

/// JavaScript's `Number(text)`: its whitespace trimmed, empty as zero, a decimal literal, a
/// `0x`/`0o`/`0b` integer, or `Infinity`, and anything else NaN.
fn js_string_number(text: &str) -> f64 {
    let text = text.trim_matches(is_js_whitespace);
    if text.is_empty() {
        return 0.0;
    }
    let radix = match text.get(..2) {
        Some("0x" | "0X") => Some(16),
        Some("0o" | "0O") => Some(8),
        Some("0b" | "0B") => Some(2),
        _ => None,
    };
    if let Some(radix) = radix {
        let digits = &text[2..];
        if digits.is_empty() {
            return f64::NAN;
        }
        return digits
            .chars()
            .try_fold(0.0_f64, |value, digit| {
                digit
                    .to_digit(radix)
                    .map(|digit| value * f64::from(radix) + f64::from(digit))
            })
            .unwrap_or(f64::NAN);
    }
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if unsigned == "Infinity" {
        return if text.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    if is_decimal_literal(unsigned) {
        text.parse().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

/// `StrUnsignedDecimalLiteral`: digits with an optional fraction, or a fraction alone, then an
/// optional exponent.
fn is_decimal_literal(text: &str) -> bool {
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let mantissa_ok = match mantissa.split_once('.') {
        Some((whole, fraction)) => {
            (digits(whole) || whole.is_empty())
                && (digits(fraction) || fraction.is_empty())
                && !(whole.is_empty() && fraction.is_empty())
        }
        None => digits(mantissa),
    };
    let exponent_ok = exponent
        .is_none_or(|exponent| digits(exponent.strip_prefix(['+', '-']).unwrap_or(exponent)));
    mantissa_ok && exponent_ok
}

/// ECMAScript's `WhiteSpace` and `LineTerminator`, what `Number()` trims.
fn is_js_whitespace(character: char) -> bool {
    matches!(
        character,
        '\u{9}' | '\u{A}' | '\u{B}' | '\u{C}' | '\u{D}' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_as_javascript_reads_them() {
        for (text, expected) in [
            ("1", 1.0),
            (" 1 ", 1.0),
            ("\u{FEFF}1\u{3000}", 1.0),
            ("", 0.0),
            ("  ", 0.0),
            ("+1.0", 1.0),
            ("1e0", 1.0),
            (".5", 0.5),
            ("5.", 5.0),
            ("0x1F", 31.0),
            ("0b101", 5.0),
            ("0o17", 15.0),
            ("-Infinity", f64::NEG_INFINITY),
        ] {
            assert_eq!(js_string_number(text), expected, "{text:?}");
        }
        for text in [
            "true", "yes", "inf", "NaN", "infinity", "1_0", "0x", "-0x1", "1e", ".", "e5", "1 2",
            "\u{85}1",
        ] {
            assert!(js_string_number(text).is_nan(), "{text:?}");
        }
        assert_eq!(js_number(&json!([" 3 "])), 3.0);
        assert_eq!(js_number(&json!([[null]])), 0.0);
        assert!(js_number(&json!([true])).is_nan());
        assert!(js_number(&json!([1, 2])).is_nan());
        assert_eq!(js_number(&json!(true)), 1.0);
    }

    #[test]
    fn agents_sort_by_utf16_code_unit_as_javascript_sorts() {
        let mut agents = vec!["\u{FF5E}", "\u{1F600}", "a", "B"];
        agents.sort_by(|a, b| utf16_order(a, b));
        assert_eq!(agents, ["B", "a", "\u{1F600}", "\u{FF5E}"]);
    }
}
