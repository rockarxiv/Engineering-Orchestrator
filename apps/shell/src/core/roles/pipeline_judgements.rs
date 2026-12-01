//! What a pipeline draft is judged with beside `validatePipeline`, as the publish path judges a
//! graph: the configuration commands' judgements (`ipc/configCommands.ts`'s
//! `traversalLimitProblems`, `stepAgentsForPipeline` and `itemTypesJudged`), which servers a
//! step's agent reaches that send outside EO (`connectors/sideEffects.ts`), and the repo reads
//! the architect's validator and card make that nothing ported before them needed
//! (`pipelineStepsRepo.ts`'s `getPipeline`, `listRoutesForPipeline`, `listStepsElsewhere` and
//! `listIncomingHandOffs`, `actionDefinitionsRepo.ts`'s `getActionDefinition`,
//! `roleActionCommands.ts`'s `actionUsedBy` and `describeActionUse`).
//!
//! Reads only. `activeProjectId` is read from the rows where the configuration commands read it,
//! and asked through [`crate::core::unported::Unported`] only where `architect.ts` calls it itself
//! ([`active_project_id`]), as the assistant's drafts already ask it.

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::store::sql::{all, bound, first, js, json_column};
use crate::core::store::{Outcome, Store, refuse};
use crate::core::unported::Deps;

use super::reads::list_agents;
use super::{field, number, template};

// A gated port's error as the TypeScript would have thrown it: what a caller reads is its
// `message` (`TypeError: ` and its kin left off).
use crate::core::memory::js::thrown;

/// A problem as `WorkflowProblem` holds it, with no result key.
fn problem(severity: &str, state_id: Value, message: String) -> Value {
    json!({ "severity": severity, "stateId": state_id, "message": message })
}

/// `traversalLimitProblems(routes)` (EO-921): each route whose limit is a number that is not a
/// whole number of 1 or more.
pub fn traversal_limit_problems(routes: &[Value]) -> Vec<Value> {
    routes
        .iter()
        .filter_map(|route| {
            let limit = field(route, "traversalLimit")?.as_f64()?;
            if limit.fract() == 0.0 && limit >= 1.0 {
                return None;
            }
            Some(problem(
                "error",
                field(route, "fromStepId").cloned().unwrap_or(Value::Null),
                format!(
                    "**{}** (`{}`) has a traversal limit of {}. A route's limit is how many times it may be taken since a person last commented, a whole number of 1 or more; leave it empty for none.",
                    template(field(route, "label")),
                    template(field(route, "resultKey")),
                    number(limit)
                ),
            ))
        })
        .collect()
}

/// `activeProjectId(db)` as `configCommands.ts` reaches it: read from the rows (the setting where
/// it names a live project, else the oldest live one), as `crate::ported::items` reads it.
fn active_project(store: &Store) -> Outcome<Value> {
    let project = store
        .read(|connection| crate::ported::items::active_project_id(connection).map_err(refuse))?;
    Ok(project.map_or(Value::Null, Value::String))
}

/// `activeProjectId(db)` where `architect.ts` calls it itself, asked as the assistant's drafts ask
/// it.
pub fn active_project_id(deps: Deps<'_>) -> Outcome<Value> {
    let answer = deps.ask("activeProjectId", Vec::new())?;
    Ok(if crate::core::unported::is_undefined(&answer) {
        Value::Null
    } else {
        answer
    })
}

/// The `pipelines` columns `toPipeline` reads, in its order, the preview item left out.
const PIPELINE_COLUMNS: &str = "id, project_id, name, icon, entry_step_id, position, webhook_unattended, entry_rules, archived_at";

/// `getPipeline(db, id)`: the row as `Pipeline` (its preview item left out; nothing here reads
/// it), its entry rules as `EntryRulesSchema` reads them, unreadable ones as none.
pub fn get_pipeline(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        let Some(row) = first(
            connection,
            &format!("SELECT {PIPELINE_COLUMNS} FROM pipelines WHERE pipelines.id = ?1"),
            &[bound(id)],
        )?
        else {
            return Ok(None);
        };
        let rules = json_column(&row[7], "pipelines.entry_rules")?;
        let mut pipeline = Map::new();
        pipeline.insert("id".into(), js(&row[0]));
        pipeline.insert("projectId".into(), js(&row[1]));
        pipeline.insert("name".into(), js(&row[2]));
        pipeline.insert("icon".into(), js(&row[3]));
        pipeline.insert("entryStepId".into(), js(&row[4]));
        pipeline.insert("position".into(), js(&row[5]));
        pipeline.insert(
            "webhookUnattended".into(),
            Value::Bool(crate::core::store::sql::boolean(&row[6])),
        );
        pipeline.insert(
            "entryRules".into(),
            Value::Array(super::item_create::entry_rules_of(&rules).unwrap_or_default()),
        );
        pipeline.insert("archivedAt".into(), js(&row[8]));
        Ok(Some(Value::Object(pipeline)))
    })
}

/// `listRoutesForPipeline(db, pipelineId)`: the pipeline's routes by position, as `StepRoute`.
pub fn list_routes_for_pipeline(store: &Store, pipeline_id: &str) -> Outcome<Vec<Value>> {
    store.read(|connection| routes_where(connection, "step_routes.pipeline_id = ?1", pipeline_id))
}

fn routes_where(
    connection: &rusqlite::Connection,
    clause: &str,
    pipeline_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        &format!(
            "SELECT id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit \
             FROM step_routes WHERE {clause} ORDER BY step_routes.position ASC"
        ),
        &[bound(pipeline_id)],
    )?
    .iter()
    .map(|row| {
        let mut route = Map::new();
        for (index, key) in [
            "id",
            "pipelineId",
            "fromStepId",
            "resultKey",
            "label",
            "tone",
            "target",
            "position",
            "traversalLimit",
        ]
        .into_iter()
        .enumerate()
        {
            route.insert(key.into(), js(&row[index]));
        }
        Value::Object(route)
    })
    .collect())
}

/// `stepAgentsForPipeline(db, pipelineId)`: the agents a step may name, and the project the
/// graph is judged in — its own, or the one on screen where it has none to name.
pub fn step_agents_for_pipeline(store: &Store, pipeline_id: &str) -> Outcome<(Vec<Value>, Value)> {
    let pipeline = get_pipeline(store, pipeline_id)?;
    let agents = list_agents(store)?;
    let project_id = match pipeline {
        None => active_project(store)?,
        Some(pipeline) => field(&pipeline, "projectId")
            .cloned()
            .unwrap_or(Value::Null),
    };
    Ok((agents, project_id))
}

/// `itemTypesJudged(db, pipelineId)` for a person's publish: the pipeline's own project's types,
/// or the project on screen's where it has none, as a `Map` keyed `packSlug:slug`.
pub fn item_types_judged(store: &Store, pipeline_id: &str) -> Outcome<Value> {
    let adopted_by = get_pipeline(store, pipeline_id)?
        .and_then(|pipeline| field(&pipeline, "projectId").cloned())
        .unwrap_or(Value::Null);
    let project = if adopted_by.is_null() {
        active_project(store)?
    } else {
        adopted_by
    };
    let types = store.read(|connection| {
        crate::ported::knowledge::item_types_for(connection, project.as_str()).map_err(refuse)
    })?;
    let mut entries: Vec<Value> = Vec::new();
    for entry in types {
        let key = format!(
            "{}:{}",
            template(field(&entry, "packSlug")),
            template(field(&entry, "slug"))
        );
        entries.push(json!([key, entry]));
    }
    Ok(json!({ "$map": entries }))
}

/// `listStepsElsewhere(db, pipelineId, editingProjectId)`: the steps of the other pipelines of
/// the pipeline's own project, or of the project it is edited in where it has none.
pub fn list_steps_elsewhere(
    store: &Store,
    pipeline_id: &str,
    editing_project_id: &Value,
) -> Outcome<Vec<Value>> {
    let Some(pipeline) = get_pipeline(store, pipeline_id)? else {
        return Ok(Vec::new());
    };
    let project = match field(&pipeline, "projectId") {
        Some(Value::String(own)) => Some(own.clone()),
        _ => editing_project_id.as_str().map(str::to_owned),
    };
    let ids = store.read(|connection| {
        crate::ported::pipelines::listed_pipeline_ids(
            connection,
            crate::ported::pipelines::PipelineScope::Project(project.as_deref()),
        )
        .map_err(refuse)
    })?;
    let mut steps = Vec::new();
    for other in ids.iter().filter(|other| other.as_str() != pipeline_id) {
        steps.extend(super::assist_output::list_steps_for_pipeline(store, other)?);
    }
    Ok(steps)
}

/// `listIncomingHandOffs(db, pipelineId)`: the routes of other live pipelines that land on one of
/// this pipeline's steps, each as `{ target, pipelineName, label }`.
pub fn list_incoming_hand_offs(store: &Store, pipeline_id: &str) -> Outcome<Vec<Value>> {
    let mine: Vec<String> = super::assist_output::list_steps_for_pipeline(store, pipeline_id)?
        .iter()
        .map(|step| template(field(step, "id")))
        .collect();
    let live = store.read(|connection| {
        crate::ported::pipelines::listed_pipeline_ids(
            connection,
            crate::ported::pipelines::PipelineScope::Every,
        )
        .map_err(refuse)
    })?;
    let mut names: Vec<(String, Value)> = Vec::new();
    for id in live {
        let name = get_pipeline(store, &id)?
            .and_then(|pipeline| field(&pipeline, "name").cloned())
            .unwrap_or(Value::Null);
        names.push((id, name));
    }
    let stored = store.read(|connection| {
        Ok(all(
            connection,
            "SELECT pipeline_id, target, label FROM step_routes WHERE step_routes.pipeline_id <> ?1",
            &[bound(pipeline_id)],
        )?
        .iter()
        .map(|row| (js(&row[0]), js(&row[1]), js(&row[2])))
        .collect::<Vec<_>>())
    })?;
    Ok(stored
        .into_iter()
        .filter_map(|(pipeline, target, label)| {
            let target_text = target.as_str()?;
            if !mine.iter().any(|id| id == target_text) {
                return None;
            }
            let name = names
                .iter()
                .find(|(id, _)| Some(id.as_str()) == pipeline.as_str())?
                .1
                .clone();
            Some(json!({ "target": target, "pipelineName": name, "label": label }))
        })
        .collect())
}

/// `sideEffectingServersByStep(db, steps)` (EO-334): for each agent step whose agent can run,
/// the names of the servers attached to it that send outside EO, sorted.
pub fn side_effecting_servers_by_step(store: &Store, steps: &[Value]) -> Outcome<Value> {
    let sending = store.read(|connection| {
        crate::ported::connectors::sending_servers(connection).map_err(refuse)
    })?;
    if sending.is_empty() {
        return Ok(json!({}));
    }
    let agents = Value::Array(list_agents(store)?);
    let mut by_step = Map::new();
    for step in steps {
        let agent =
            core_domain_rs::port::step_agent_of(agents.clone(), step.clone()).map_err(thrown)?;
        if crate::core::unported::is_undefined(&agent) {
            continue;
        }
        let dispatchable = core_domain_rs::port::is_dispatchable(agent.clone()).map_err(thrown)?;
        if !crate::ported::js::truthy(&dispatchable)
            || core_domain_rs::port::is_preview_agent(agent.clone()).map_err(thrown)?
        {
            continue;
        }
        let agent_id = template(field(&agent, "id"));
        let attached = store.read(|connection| {
            Ok(all(
                connection,
                "SELECT server_id FROM agent_mcp_servers WHERE agent_mcp_servers.agent_id = ?1",
                &[bound(&agent_id)],
            )?
            .iter()
            .filter_map(|row| crate::core::store::sql::text(&row[0]))
            .collect::<Vec<_>>())
        })?;
        let mut names: Vec<String> = Vec::new();
        for server in attached {
            if let Some((_, name)) = sending.iter().find(|(id, _)| *id == server)
                && !names.contains(name)
            {
                names.push(name.clone());
            }
        }
        if names.is_empty() {
            continue;
        }
        names.sort_by(|a, b| crate::ported::js::utf16_cmp(a, b));
        by_step.insert(template(field(step, "id")), json!(names));
    }
    Ok(Value::Object(by_step))
}

/// `getActionDefinition(db, role, action)`: the definition's `description`, `results` and
/// `fields`, as `proposedActionChange` reads them, or `None`.
pub fn get_action_definition(store: &Store, role: &str, action: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        let Some(row) = first(
            connection,
            "SELECT id, role, action, description, results, fields, created_at, updated_at FROM action_definitions \
             WHERE action_definitions.role = ?1 AND action_definitions.action = ?2",
            &[bound(role), bound(action)],
        )?
        else {
            return Ok(None);
        };
        let results = json_column(&row[4], "action_definitions.results")?;
        let fields = match json_column(&row[5], "action_definitions.fields")? {
            Value::Object(fields) => Value::Object(fields),
            _ => json!({}),
        };
        Ok(Some(json!({
            "id": js(&row[0]),
            "role": js(&row[1]),
            "action": js(&row[2]),
            "description": js(&row[3]),
            "results": crate::ported::agents_writes::to_results(&results),
            "fields": fields,
            "createdAt": js(&row[6]),
            "updatedAt": js(&row[7]),
        })))
    })
}

/// `actionUsedBy(db, role, action)`: every step that dispatches the pair, as `actionUses` walks
/// them.
pub fn action_used_by(store: &Store, role: &str, action: &str) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        crate::ported::agents_writes::action_used_by(connection, role, action).map_err(refuse)
    })
}

/// `describeActionUse(use)`: `"Check" (Quality)`, or with the version and the work still
/// finishing on it.
pub fn describe_action_use(used: &Value) -> String {
    let step = template(field(used, "stepName"));
    let pipeline = template(field(used, "pipelineName"));
    match field(used, "finishing") {
        None => format!("\"{step}\" ({pipeline})"),
        Some(finishing) => {
            let items = field(finishing, "items");
            let plural = items.and_then(Value::as_f64) != Some(1.0);
            format!(
                "\"{step}\" ({pipeline} v{}, {} ticket{} still finishing on it)",
                template(field(finishing, "version")),
                template(items),
                if plural { "s" } else { "" }
            )
        }
    }
}

/// `listItemsIncludingArchived(db)`, counted by the step each stands on.
pub fn item_count_by_step(store: &Store) -> Outcome<Value> {
    store.read(|connection| {
        let mut counts = Map::new();
        for row in all(connection, "SELECT step_id FROM items", &[])? {
            let Sql::Text(step) = &row[0] else { continue };
            let held = counts.get(step).and_then(Value::as_u64).unwrap_or_default();
            counts.insert(step.clone(), json!(held + 1));
        }
        Ok(Value::Object(counts))
    })
}
