//! `importPipeline` (`modules/pipelineTransfer.ts`) as the gallery asks it: a document that
//! carries no modules, no entry rules and no briefs, onto a project or the Preview project.
//! The write half, `writeImport`, in its order — the item types, the roles (their definitions
//! adopted, an agent made for each nobody here plays), the connectors, the MCP servers, then each
//! board's pipeline, graph and origin — so that every id is minted where the TypeScript mints it.
//!
//! What the import refuses that only the backend can judge is not judged here: a role's schema
//! for an action no installed pack ships (ajv compiles it), a definition whose fields this cannot
//! vouch compile, an entry rule, a brief. [`judged_here`] says so before anything is written, and
//! the channel is handed back whole.

use std::collections::HashSet;

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use super::preflight::{chosen_agents, document_steps, kind_candidates};
use crate::core::boot::templates::graph::{GraphOptions, create_pipeline, replace_pipeline_graph};
use crate::core::boot::templates::origins::record_pipeline_origin;
use crate::core::repo::agents::list_agents;
use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::agents_writes::{Adoption, Carried, adopt_definition, js_stringify};

/// `RECOMMENDATION_KEY`.
const RECOMMENDATION_KEY: &str = "packRecommendation";

/// `UNBOUND_BACKEND`.
pub const UNBOUND_BACKEND: &str = "";

/// `ADMIN_GRANT_REFUSAL`.
const ADMIN_GRANT_REFUSAL: &str =
    "This pack asks for admin tools. EO does not allow that from a pack.";

fn thrown(error: impl std::fmt::Display) -> Thrown {
    Thrown(error.to_string())
}

/// `documentBoards(document)`.
pub fn document_boards(document: &Value) -> Outcome<Vec<Value>> {
    core_schemas_pipelineexport_rs::port::document_boards(document.clone()).map_err(thrown)
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// A role's `actions` as definitions to adopt.
fn exported_actions(role: &Value) -> Vec<Carried<'_>> {
    let slug = role["slug"].as_str().unwrap_or_default();
    list(&role["actions"])
        .iter()
        .map(|action| Carried {
            role: slug,
            action: action["action"].as_str().unwrap_or_default(),
            description: action["description"].as_str().unwrap_or_default(),
            results: results_of(&action["results"]),
            fields: action["fields"].as_object().cloned().unwrap_or_default(),
            learning_review: action["learningReview"].as_bool(),
        })
        .collect()
}

fn results_of(results: &Value) -> Vec<(String, String, String)> {
    list(results)
        .iter()
        .map(|result| {
            let text = |key: &str| result[key].as_str().unwrap_or_default().to_owned();
            (text("key"), text("label"), text("meaning"))
        })
        .collect()
}

/// A carried schema as a definition: its action, its fields, and its results' key, label and
/// meaning.
type CarriedSchema = (String, Map<String, Value>, Vec<(String, String, String)>);

/// A role's carried `schemasByAction` this installation does not ship, as definitions
/// (`draftFor`: no description, `actionShapeFromSchema`'s results and fields).
fn carried_schemas(role: &Value) -> Outcome<Vec<CarriedSchema>> {
    let slug = role["slug"].as_str().unwrap_or_default();
    let mut carried = Vec::new();
    for (action, schema) in role["schemasByAction"].as_object().into_iter().flatten() {
        if crate::ported::registry::role_ships_action(slug, action) {
            continue;
        }
        let shape =
            core_schemas_actiondefinition_rs::port::action_shape_from_schema(schema.clone())
                .map_err(thrown)?;
        carried.push((
            action.clone(),
            shape["fields"].as_object().cloned().unwrap_or_default(),
            results_of(&shape["results"]),
        ));
    }
    Ok(carried)
}

/// Whether the import can be judged and written here: no modules, no entry rules, no briefs,
/// no schema for an action no installed pack ships, and every definition's fields ones this can
/// vouch compile. `false` hands the channel back.
pub fn judged_here(document: &Value) -> Outcome<bool> {
    if !list(&document["modules"]).is_empty() {
        return Ok(false);
    }
    for board in document_boards(document)? {
        if !list(&board["pipeline"]["entryRules"]).is_empty() {
            return Ok(false);
        }
        if list(&board["steps"])
            .iter()
            .any(|step| !step["brief"].is_null() && step.get("brief").is_some())
        {
            return Ok(false);
        }
    }
    for role in list(&document["roles"]) {
        let slug = role["slug"].as_str().unwrap_or_default();
        if role["schemasByAction"].as_object().is_some_and(|schemas| {
            schemas
                .keys()
                .any(|action| !crate::ported::registry::role_ships_action(slug, action))
        }) {
            return Ok(false);
        }
        if !exported_actions(role).iter().all(Carried::judged_here) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn is_sentinel(target: &str) -> bool {
    target == "user_attention" || target == "terminal"
}

/// `referenceProblem(document)`, for a document with no modules.
fn reference_problem(document: &Value, boards: &[Value]) -> Outcome<Option<String>> {
    let steps = document_steps(document)?;
    let ids: HashSet<&str> = steps
        .iter()
        .filter_map(|step| step["id"].as_str())
        .collect();
    if ids.len() != steps.len() {
        return Ok(Some("This document has two steps with the same id.".into()));
    }
    let keys: HashSet<String> = list(&document["boards"])
        .iter()
        .map(|board| board["key"].to_string())
        .collect();
    if keys.len() != list(&document["boards"]).len() {
        return Ok(Some(
            "This document has two boards with the same key.".into(),
        ));
    }
    for board in boards {
        let own: HashSet<&str> = list(&board["steps"])
            .iter()
            .filter_map(|step| step["id"].as_str())
            .collect();
        let name = board["pipeline"]["name"].as_str().unwrap_or_default();
        if let Some(entry) = board["pipeline"]["entryStepId"].as_str()
            && !own.contains(entry)
        {
            return Ok(Some(format!(
                "This document says work enters \"{name}\" at \"{entry}\", which is not one of that board's steps."
            )));
        }
        for route in list(&board["routes"]) {
            let from = route["fromStepId"].as_str().unwrap_or_default();
            if !own.contains(from) {
                return Ok(Some(format!(
                    "A route leaves \"{from}\", which is not one of the steps of \"{name}\" in this document."
                )));
            }
            let target = route["target"].as_str().unwrap_or_default();
            if !is_sentinel(target) && !ids.contains(target) {
                return Ok(Some(format!(
                    "A route sends \"{}\" to \"{target}\", which is not a step on any of this document's boards.",
                    route["resultKey"].as_str().unwrap_or_default()
                )));
            }
        }
    }
    Ok(None)
}

/// `packRefusal(document)`, for a document [`judged_here`] holds: the admin grant, and each
/// role's definitions as `exportedActionRefusal` reads them.
fn pack_refusal(document: &Value) -> Outcome<Option<String>> {
    let asking =
        core_schemas_pipelineexport_rs::port::role_asking_for_admin_grant(document.clone())
            .map_err(thrown)?;
    if !asking.is_null() {
        return Ok(Some(ADMIN_GRANT_REFUSAL.into()));
    }
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for role in list(&document["roles"]) {
        let slug = role["slug"].as_str().unwrap_or_default();
        for carried in exported_actions(role) {
            let pair = (
                crate::ported::js_trim(slug).to_owned(),
                carried.action.to_owned(),
            );
            if !seen.insert(pair) {
                return Ok(Some(format!(
                    "The {} role's \"{}\" action is defined twice in this file.",
                    crate::ported::js_trim(slug),
                    carried.action
                )));
            }
            let problems = carried.problems();
            if !problems.is_empty() {
                return Ok(Some(format!(
                    "The {slug} role's \"{}\" action cannot be defined: {}",
                    carried.action,
                    problems.join(" ")
                )));
            }
        }
    }
    Ok(None)
}

/// `agentNameFor(slug)`: its words, the first capitalised.
pub fn agent_name_for(slug: &str) -> String {
    let mut words = String::new();
    let mut gap = false;
    for c in slug.chars() {
        if c == '_' || c == '-' {
            gap = true;
            continue;
        }
        if gap {
            words.push(' ');
            gap = false;
        }
        words.push(c);
    }
    if gap {
        words.push(' ');
    }
    let words = crate::ported::js_trim(&words);
    if words.is_empty() {
        return slug.to_owned();
    }
    let mut chars = words.chars();
    let first = chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default();
    format!("{first}{}", chars.as_str())
}

/// `createAgent(db, input)`'s row.
#[allow(clippy::too_many_arguments)]
pub fn create_agent(
    connection: &Connection,
    id: &str,
    name: &str,
    role: &str,
    provider: &str,
    model: &Value,
    instructions: &str,
    config: &Value,
    enabled: bool,
    now: i64,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO agents (id, name, role, provider, model, instructions, prompt_hash, config, \
         enabled, project_id, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, NULL, ?9)",
        rusqlite::params![
            id,
            name,
            role,
            provider,
            model.as_str(),
            instructions,
            js_stringify(config),
            enabled,
            now
        ],
    )?;
    Ok(())
}

/// `withMemoryNoteGrant(config)`.
pub fn with_memory_note_grant(config: Value) -> Outcome<Value> {
    core_agent_capabilities_rs::port::with_memory_note_grant(config).map_err(thrown)
}

/// `adoptExportedActions(db, role, actions)`: thrown for a definition the save refuses.
fn adopt_exported_actions(store: &Store, role: &Value) -> Outcome<()> {
    let slug = role["slug"].as_str().unwrap_or_default();
    for carried in exported_actions(role) {
        let now = store.now();
        let adopted =
            store.write(|connection| adopt_definition(connection, &carried, true, now))?;
        if let Adoption::Refused(problems) = adopted {
            return Err(Thrown(format!(
                "The {slug} role's \"{}\" action cannot be defined: {}",
                carried.action,
                problems.join(" ")
            )));
        }
    }
    Ok(())
}

/// `adoptCarriedSchemas(db, role, carried)`: what is not shipped and not here, defined.
fn adopt_carried_schemas(store: &Store, role: &Value) -> Outcome<()> {
    let slug = role["slug"].as_str().unwrap_or_default();
    for (action, fields, results) in carried_schemas(role)? {
        let carried = Carried {
            role: slug,
            action: &action,
            description: "",
            results,
            fields,
            learning_review: None,
        };
        let now = store.now();
        store.write(|connection| adopt_definition(connection, &carried, false, now))?;
    }
    Ok(())
}

/// `agentFromRole(db, role, signedInBackends)`: the agent's id.
pub fn agent_from_role(store: &Store, role: &Value, signed_in: &[String]) -> Outcome<String> {
    let backend = role["backend"].as_str();
    let bound = backend.is_some_and(|backend| signed_in.iter().any(|held| held == backend));
    let mut config = Map::new();
    if !role["allowedTools"].is_null() {
        config.insert("allowedTools".into(), role["allowedTools"].clone());
    }
    if !bound && backend.is_some() {
        config.insert(
            RECOMMENDATION_KEY.into(),
            json!({ "backend": role["backend"], "model": role["model"] }),
        );
    }
    let config = with_memory_note_grant(Value::Object(config))?;
    let slug = role["slug"].as_str().unwrap_or_default();
    let id = store.new_id();
    let now = store.now();
    let model = if bound {
        role["model"].clone()
    } else {
        Value::Null
    };
    store.write(|connection| {
        create_agent(
            connection,
            &id,
            &agent_name_for(slug),
            slug,
            if bound {
                backend.unwrap_or_default()
            } else {
                UNBOUND_BACKEND
            },
            &model,
            role["prompt"].as_str().unwrap_or_default(),
            &config,
            bound,
            now,
        )
    })?;
    adopt_carried_schemas(store, role)?;
    Ok(id)
}

/// `writeRoles(db, document, signedInBackends, projectId)`.
fn write_roles(
    store: &Store,
    document: &Value,
    signed_in: &[String],
    project_id: Option<&str>,
) -> Outcome<()> {
    let item = json!({ "previewAt": null, "projectId": project_id });
    let mut live_roles: Vec<String> = Vec::new();
    for agent in store.read(list_agents)? {
        if !agent["archivedAt"].is_null() {
            continue;
        }
        if core_domain_rs::port::is_preview_agent(agent.clone()).map_err(thrown)? {
            continue;
        }
        if core_domain_rs::port::serves_project(agent.clone(), item.clone()).map_err(thrown)? {
            live_roles.push(agent["role"].as_str().unwrap_or_default().to_owned());
        }
    }
    for role in list(&document["roles"]) {
        adopt_exported_actions(store, role)?;
        if role["prompt"].is_null() {
            continue;
        }
        if live_roles.iter().any(|held| role["slug"] == held.as_str()) {
            continue;
        }
        agent_from_role(store, role, signed_in)?;
    }
    Ok(())
}

/// `writeItemTypes(db, document, projectId)`.
fn write_item_types(store: &Store, document: &Value, project_id: Option<&str>) -> Outcome<()> {
    for entry in list(&document["itemTypes"]) {
        let here = store.read(|connection| {
            let found: Option<i64> = connection
                .query_row(
                    "SELECT 1 FROM item_types WHERE project_id IS ?1 AND pack_slug = ?2 AND slug = ?3 LIMIT 1",
                    rusqlite::params![project_id, entry["packSlug"].as_str(), entry["slug"].as_str()],
                    |row| row.get(0),
                )
                .map(Some)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })?;
            Ok(found.is_some())
        })?;
        if !here {
            crate::core::boot::insert_item_type(store, project_id, entry)?;
        }
    }
    Ok(())
}

/// `writeConnectors(db, document, projectId)`: each the project has not got, disconnected.
fn write_connectors(store: &Store, document: &Value, project_id: Option<&str>) -> Outcome<()> {
    let Some(project_id) = project_id else {
        return Ok(());
    };
    for connector in list(&document["connectors"]) {
        let slug = connector["slug"].as_str().unwrap_or_default();
        let exists = store.read(|connection| {
            connection
                .query_row(
                    "SELECT id FROM connector_bindings WHERE project_id = ?1 AND connector = ?2 LIMIT 1",
                    [project_id, slug],
                    |_| Ok(()),
                )
                .map(|()| true)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(false),
                    other => Err(other),
                })
        })?;
        if exists {
            continue;
        }
        // The words, for a connector EO does not ship, and nothing at all for one it does.
        let shipped = ships_connector(slug);
        let config = if shipped {
            json!({})
        } else {
            json!({ "definition": {
                "label": connector["label"],
                "description": connector["description"],
                "mcpServer": connector["mcpServer"],
            } })
        };
        let id = store.new_id();
        let now = store.now();
        store.write(|connection| {
            connection.execute(
                "INSERT INTO connector_bindings (id, project_id, connector, config, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                rusqlite::params![id, project_id, slug, js_stringify(&config), now],
            )?;
            Ok(())
        })?;
    }
    Ok(())
}

/// Whether EO ships a definition of this connector (`CONNECTOR_DEFINITIONS`): Jira's.
fn ships_connector(slug: &str) -> bool {
    slug == "jira"
}

/// `writeMcpServers(db, document)` then `attachDeclaredServers(db, document, created)`.
fn write_mcp_servers(store: &Store, document: &Value) -> Outcome<()> {
    let mut created: Vec<(String, String)> = Vec::new();
    for server in list(&document["mcpServers"]) {
        let name = server["name"].as_str().unwrap_or_default();
        let taken = store.read(|connection| {
            connection
                .query_row(
                    "SELECT id FROM mcp_servers WHERE name = ?1 LIMIT 1",
                    [name],
                    |_| Ok(()),
                )
                .map(|()| true)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(false),
                    other => Err(other),
                })
        })?;
        if taken {
            continue;
        }
        let connector = server.get("connector").cloned().unwrap_or(Value::Null);
        let env_names = match &connector {
            Value::Object(setup) => setup
                .get("secretNames")
                .cloned()
                .unwrap_or_else(|| json!([])),
            _ => json!([]),
        };
        let id = store.new_id();
        let now = store.now();
        store.write(|connection| {
            connection.execute(
                "INSERT INTO mcp_servers (id, name, description, transport, command, args, env_names, \
                 connector, enabled, created_at, updated_at, archived_at) \
                 VALUES (?1, ?2, ?3, 'stdio', NULL, '[]', ?4, ?5, 0, ?6, ?6, NULL)",
                rusqlite::params![
                    id,
                    name,
                    server["description"].as_str().unwrap_or_default(),
                    js_stringify(&env_names),
                    if connector.is_null() { None } else { Some(js_stringify(&connector)) },
                    now
                ],
            )?;
            Ok(())
        })?;
        created.push((name.to_owned(), id));
    }
    if created.is_empty() {
        return Ok(());
    }
    // `listMcpServers(db, true)`'s names, by name.
    let catalogue: Vec<String> = store.read(|connection| {
        let mut statement = connection.prepare("SELECT name FROM mcp_servers ORDER BY name ASC")?;
        let names = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(names)
    })?;
    let agents = store.read(list_agents)?;
    for role in list(&document["roles"]) {
        let staffing: Vec<&Value> = agents
            .iter()
            .filter(|agent| agent["archivedAt"].is_null() && agent["role"] == role["slug"])
            .collect();
        if staffing.is_empty() {
            continue;
        }
        let allowed: Vec<String> = list(&role["allowedTools"])
            .iter()
            .filter_map(|tool| tool.as_str().map(str::to_owned))
            .collect();
        let named = core_agent_capabilities_rs::port::mcp_servers_named_in(
            allowed,
            Some(catalogue.clone()),
        )
        .map_err(thrown)?;
        for name in named {
            let Some((_, server_id)) = created.iter().find(|(held, _)| *held == name) else {
                continue;
            };
            for agent in &staffing {
                let now = json!(store.now());
                crate::core::repo::skills::set_agent_attachment(
                    store,
                    &json!({ "agentId": agent["id"], "kind": "mcpServer", "id": server_id, "attached": true }),
                    &now,
                )?;
            }
        }
    }
    Ok(())
}

/// What an import wrote: the first board's pipeline, each document step id to its id here.
pub struct Imported {
    pub pipeline_id: String,
    pub step_ids: Vec<(String, String)>,
}

/// `importPipeline(db, { document, projectId, signedInBackends, agents, preview })` for a
/// document [`judged_here`] holds: the refusal, or what was written, in one transaction.
pub fn import_pipeline(
    store: &Store,
    document: &Value,
    project_id: Option<&str>,
    signed_in: &[String],
    answers: &Map<String, Value>,
    preview: bool,
) -> Outcome<Result<Imported, String>> {
    if let Some(refusal) = pack_refusal(document)? {
        return Ok(Err(refusal));
    }
    let boards = document_boards(document)?;
    if let Some(problem) = reference_problem(document, &boards)? {
        return Ok(Err(problem));
    }
    let chosen = if preview {
        Vec::new()
    } else {
        match store
            .read(|connection| Ok(chosen_agents(connection, document, project_id, answers)))??
        {
            Ok(chosen) => chosen,
            Err(reason) => return Ok(Err(reason)),
        }
    };
    store.begin()?;
    let written = write_import(
        store, document, &boards, project_id, signed_in, preview, &chosen,
    );
    store.end(written.is_ok())?;
    match written {
        Ok(imported) => Ok(Ok(imported)),
        Err(Thrown(error)) => Ok(Err(format!("That pipeline could not be imported: {error}"))),
    }
}

/// `writeImport`.
fn write_import(
    store: &Store,
    document: &Value,
    boards: &[Value],
    project_id: Option<&str>,
    signed_in: &[String],
    preview: bool,
    chosen: &[(String, String)],
) -> Outcome<Imported> {
    write_item_types(store, document, project_id)?;
    write_roles(store, document, signed_in, project_id)?;
    write_connectors(store, document, project_id)?;
    write_mcp_servers(store, document)?;

    let mut step_ids: Vec<(String, String)> = Vec::new();
    for step in document_steps(document)? {
        let id = store.new_id();
        let template = step["id"].as_str().unwrap_or_default().to_owned();
        step_ids.retain(|(held, _)| *held != template);
        step_ids.push((template, id));
    }
    let mapped = |id: &str| -> String {
        step_ids
            .iter()
            .find(|(held, _)| held == id)
            .map_or_else(|| id.to_owned(), |(_, own)| own.clone())
    };

    let agents_now = Value::Array(store.read(list_agents)?);
    let project = project_id.map_or(Value::Null, Value::from);
    let agent_for = |step: &Value| -> Outcome<Value> {
        if step["type"] != "agent" || step["ownerRole"].is_null() {
            return Ok(Value::Null);
        }
        let kind = step["ownerRole"].as_str().unwrap_or_default();
        if preview {
            let found = desktop_stepagents_rs::port::agent_for_kind(
                agents_now.clone(),
                step["ownerRole"].clone(),
                project.clone(),
                json!({ "preview": true }),
            )
            .map_err(thrown)?;
            return Ok(found.map_or(Value::Null, |agent| agent["id"].clone()));
        }
        if let Some((_, agent)) = chosen.iter().find(|(held, _)| held == kind) {
            return Ok(Value::from(agent.as_str()));
        }
        let candidates = kind_candidates(list(&agents_now), kind, project_id)?;
        Ok(candidates
            .first()
            .map_or(Value::Null, |agent| agent["id"].clone()))
    };

    let writer = store.writer().clone();
    let mut pipeline_ids = Vec::new();
    for (index, board) in boards.iter().enumerate() {
        let head = &board["pipeline"];
        let position = store.now() + i64::try_from(index).unwrap_or(0);
        let pipeline_id = store.write(|connection| {
            create_pipeline(
                connection,
                &writer,
                &project,
                &head["name"],
                &head["icon"],
                position,
            )
        })?;
        if index == 0 && !document["previewItem"].is_null() {
            let preview_item = js_stringify(&document["previewItem"]);
            store.write(|connection| {
                connection.execute(
                    "UPDATE pipelines SET preview_item = ?1 WHERE id = ?2",
                    [&preview_item, &pipeline_id],
                )?;
                Ok(())
            })?;
        }
        let mut steps = Vec::new();
        for step in list(&board["steps"]) {
            let results =
                core_domain_rs::port::results_from_routes(step.clone(), board["routes"].clone())
                    .map_err(thrown)?;
            let mut placed = Map::new();
            placed.insert(
                "id".into(),
                json!(mapped(step["id"].as_str().unwrap_or_default())),
            );
            placed.insert("pipelineId".into(), json!(pipeline_id));
            placed.insert("position".into(), step["position"].clone());
            placed.insert("name".into(), step["name"].clone());
            placed.insert("type".into(), step["type"].clone());
            placed.insert("agentId".into(), agent_for(step)?);
            placed.insert("entryAction".into(), step["entryAction"].clone());
            placed.insert("moduleVersion".into(), Value::Null);
            placed.insert(
                "instructionsSummary".into(),
                step["instructionsSummary"].clone(),
            );
            placed.insert("isTerminal".into(), step["isTerminal"].clone());
            placed.insert("planMode".into(), step["planMode"].clone());
            placed.insert("offBoard".into(), Value::Bool(false));
            placed.insert("results".into(), results);
            placed.insert(
                "watch".into(),
                step.get("watch").cloned().unwrap_or(Value::Null),
            );
            placed.insert("brief".into(), Value::Null);
            steps.push(placed);
        }
        let mut routes = Vec::new();
        for route in list(&board["routes"]) {
            let mut placed = route.as_object().cloned().unwrap_or_default();
            placed.insert("pipelineId".into(), json!(pipeline_id));
            placed.insert(
                "fromStepId".into(),
                json!(mapped(route["fromStepId"].as_str().unwrap_or_default())),
            );
            placed.insert(
                "target".into(),
                json!(mapped(route["target"].as_str().unwrap_or_default())),
            );
            let limit = route.get("traversalLimit").cloned().unwrap_or(Value::Null);
            placed.insert("traversalLimit".into(), limit);
            routes.push(placed);
        }
        let options = GraphOptions {
            entry_step_id: Some(
                head["entryStepId"]
                    .as_str()
                    .map_or(Value::Null, |entry| json!(mapped(entry))),
            ),
            entry_rules: Some(Vec::new()),
            created_by: None,
            release_notes: None,
        };
        let written = store.write(|connection| {
            replace_pipeline_graph(connection, &writer, &pipeline_id, &steps, &routes, &options)
        })?;
        if let Err(holding) = written {
            let ids: Vec<String> = holding.iter().map(|hold| hold.step_id.clone()).collect();
            return Err(Thrown(format!(
                "A freshly created pipeline refused its graph: {}",
                ids.join(", ")
            )));
        }
        if !document["template"].is_null() {
            let mut origin_ids = Map::new();
            for step in list(&board["steps"]) {
                let id = step["id"].as_str().unwrap_or_default();
                origin_ids.insert(id.to_owned(), json!(mapped(id)));
            }
            store.write(|connection| {
                record_pipeline_origin(
                    connection,
                    &writer,
                    &pipeline_id,
                    document,
                    &origin_ids,
                    None,
                )
            })?;
        }
        pipeline_ids.push(pipeline_id);
    }
    let Some(pipeline_id) = pipeline_ids.into_iter().next() else {
        return Err(Thrown("the document has no board".into()));
    };
    Ok(Imported {
        pipeline_id,
        step_ids,
    })
}

#[cfg(test)]
mod tests {
    use super::agent_name_for;

    #[test]
    fn a_role_is_named_in_words() {
        assert_eq!(agent_name_for("writer"), "Writer");
        assert_eq!(agent_name_for("code_reviewer"), "Code reviewer");
        assert_eq!(agent_name_for("a--b__c"), "A b c");
        assert_eq!(agent_name_for("__"), "__");
    }
}
