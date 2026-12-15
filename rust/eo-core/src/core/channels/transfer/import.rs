//! `importPipeline` (`modules/pipelineTransfer.ts`): a document brought in, or nothing changed at
//! all. Everything that can refuse is established before the first write, and the write half,
//! `writeImport`, runs in one transaction in the TypeScript's order — the item types, the roles
//! (their definitions adopted, an agent made for each nobody here plays), the connectors, the MCP
//! servers, the modules (unapproved, each with its cases and the version it files), then each
//! board's pipeline, graph and origin — so that every id is minted where the TypeScript mints it.
//!
//! One implementation: `pipelines:import` and the gallery's "Use this" and Preview both write
//! through [`import_pipeline`].
//!
//! A role's carried schemas and its definitions' fields are compiled by the core's judge
//! (`output_schemas::ajv`, W8 LD-3), as `unreadableSchema` compiles them with ajv: its compile-only
//! verdict (`ajv::compiles`, W8 LF-2), since nothing here reads a value against them. What the judge
//! does not read ([`ajv::Compiled::Unknown`]: a dynamic or recursive reference, a pointer to a meta-schema's `"#meta"`, …) is the backend's:
//! [`judged_here`] says so before anything is read or written, and the channel is handed back
//! whole.

use std::collections::HashSet;

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use super::document::ADMIN_GRANT_REFUSAL;
use super::export::{RECOMMENDATION_KEY, is_sentinel, qualified};
use super::preflight::{chosen_agents, document_boards, document_steps, kind_candidates};
use crate::core::boot::templates::graph::{GraphOptions, create_pipeline, replace_pipeline_graph};
use crate::core::boot::templates::origins::record_pipeline_origin;
use crate::core::output_schemas::ajv;
use crate::core::repo::agents::list_agents;
use crate::core::repo::module_writes::{add_module_tests, list_modules, module_row, save_module};
use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::agents_writes::{Adoption, Carried, adopt_definition, js_stringify};

/// `UNBOUND_BACKEND`.
pub const UNBOUND_BACKEND: &str = "";

fn thrown(error: impl std::fmt::Display) -> Thrown {
    Thrown(error.to_string())
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// A role's `actions` as definitions to adopt.
pub(crate) fn exported_actions(role: &Value) -> Vec<Carried<'_>> {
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

/// Whether the import can be judged and written here: every schema a role carries, and every
/// definition's fields, whether carried as `actions` or made from a carried schema
/// (`actionShapeFromSchema`), read by the core's judge either way. `false` hands the channel back.
pub fn judged_here(document: &Value) -> bool {
    list(&document["roles"]).iter().all(|role| {
        let schemas_read = role["schemasByAction"].as_object().is_none_or(|schemas| {
            schemas
                .values()
                .all(|schema| !matches!(ajv::compiles(schema), ajv::Compiled::Unknown(_)))
        });
        schemas_read
            && carried_schemas(role).is_ok_and(|carried| {
                carried
                    .iter()
                    .all(|schema| carried_definition(role, schema).judged_here())
            })
            && exported_actions(role).iter().all(Carried::judged_here)
    })
}

/// `draftFor(role, action, document)`: a carried schema as the definition the save is handed.
fn carried_definition<'a>(role: &'a Value, schema: &'a CarriedSchema) -> Carried<'a> {
    let (action, fields, results) = schema;
    Carried {
        role: text(&role["slug"]),
        action,
        description: "",
        results: results.clone(),
        fields: fields.clone(),
        learning_review: None,
    }
}

/// `referenceProblem(document)`.
fn reference_problem(document: &Value, boards: &[Value]) -> Outcome<Option<String>> {
    let steps = document_steps(document)?;
    let ids: HashSet<&str> = steps.iter().map(|step| text(&step["id"])).collect();
    if ids.len() != steps.len() {
        return Ok(Some("This document has two steps with the same id.".into()));
    }
    let keys: HashSet<&str> = list(&document["boards"])
        .iter()
        .map(|board| text(&board["key"]))
        .collect();
    if keys.len() != list(&document["boards"]).len() {
        return Ok(Some(
            "This document has two boards with the same key.".into(),
        ));
    }
    for board in boards {
        let own: HashSet<&str> = list(&board["steps"])
            .iter()
            .map(|step| text(&step["id"]))
            .collect();
        let name = text(&board["pipeline"]["name"]);
        if let Some(entry) = board["pipeline"]["entryStepId"].as_str()
            && !own.contains(entry)
        {
            return Ok(Some(format!(
                "This document says work enters \"{name}\" at \"{entry}\", which is not one of that board's steps."
            )));
        }
        for route in list(&board["routes"]) {
            let from = text(&route["fromStepId"]);
            if !own.contains(from) {
                return Ok(Some(format!(
                    "A route leaves \"{from}\", which is not one of the steps of \"{name}\" in this document."
                )));
            }
            let target = text(&route["target"]);
            if !is_sentinel(target) && !ids.contains(target) {
                return Ok(Some(format!(
                    "A route sends \"{}\" to \"{target}\", which is not a step on any of this document's boards.",
                    text(&route["resultKey"])
                )));
            }
        }
    }
    let modules = list(&document["modules"]);
    let slugs: HashSet<&str> = modules.iter().map(|module| text(&module["slug"])).collect();
    if slugs.len() != modules.len() {
        return Ok(Some(
            "This document declares the same module slug twice.".into(),
        ));
    }
    for step in &steps {
        let (true, Some(action)) = (step["type"] == "module", step["entryAction"].as_str()) else {
            continue;
        };
        if !slugs.contains(action) {
            return Ok(Some(format!(
                "\"{}\" runs a module (\"{action}\") that this document does not carry.",
                text(&step["name"])
            )));
        }
    }
    Ok(None)
}

/// The slug a module entry rule names, where it names one.
fn rule_module(rule: &Value) -> Option<&str> {
    if rule["kind"] != "module" {
        return None;
    }
    rule.get("module").and_then(Value::as_str)
}

/// `entryRuleModuleProblem(db, document)`: a rule naming a module neither the document carries
/// nor this installation has.
fn entry_rule_module_problem(
    connection: &Connection,
    document: &Value,
    boards: &[Value],
) -> rusqlite::Result<Option<String>> {
    for board in boards {
        for rule in list(&board["pipeline"]["entryRules"]) {
            let Some(slug) = rule_module(rule) else {
                continue;
            };
            if !list(&document["modules"])
                .iter()
                .any(|module| module["slug"] == slug)
                && super::module_by_slug(connection, slug)?.is_none()
            {
                return Ok(Some(format!(
                    "An entry rule runs the module \"{slug}\", which this document does not carry and this installation does not have."
                )));
            }
        }
    }
    Ok(None)
}

/// `registry.entryRuleKinds` as a `Map`.
fn entry_rule_kinds() -> Value {
    let entries: Vec<Value> = crate::ported::registry::entry_rule_kinds_view()
        .into_iter()
        .map(|kind| json!([kind.get("kind").cloned().unwrap_or(Value::Null), kind]))
        .collect();
    json!({ "$map": entries })
}

/// `entryRulesProblem(db, document, projectId)`: what `validatePipeline` would say of each
/// board's entry rules and briefs, held to the project's types and the ones the document brings.
fn entry_rules_problem(
    connection: &Connection,
    document: &Value,
    boards: &[Value],
    project_id: Option<&str>,
) -> Outcome<Option<String>> {
    let mut entries: Vec<(String, Value)> =
        crate::ported::knowledge::item_types_for(connection, project_id)
            .map_err(Thrown)?
            .into_iter()
            .map(|entry| (qualified(&entry), entry))
            .collect();
    for shipped in list(&document["itemTypes"]) {
        let key = qualified(shipped);
        match entries.iter_mut().find(|(known, _)| *known == key) {
            Some(held) => held.1 = shipped.clone(),
            None => entries.push((key, shipped.clone())),
        }
    }
    let types = json!({
        "$map": entries.into_iter().map(|(key, entry)| json!([key, entry])).collect::<Vec<_>>(),
    });
    let kinds = entry_rule_kinds();
    for board in boards {
        let problems = eo_engine::entry_rules::entry_rule_problems(
            &board["pipeline"]["entryRules"],
            &types,
            &kinds,
            &eo_js::undefined_value(),
            &eo_js::undefined_value(),
        )
        .map_err(thrown)?;
        if let Some(problem) = problems.into_iter().next() {
            return Ok(Some(problem));
        }
        let steps: Vec<Value> = list(&board["steps"])
            .iter()
            .map(|step| {
                let mut step = step.clone();
                if step.get("brief").is_none() {
                    step["brief"] = Value::Null;
                }
                step
            })
            .collect();
        let briefs =
            eo_engine::step_brief::brief_problems(&Value::Array(steps), &types).map_err(thrown)?;
        if let Some(brief) = briefs.into_iter().next() {
            return Ok(Some(brief.message));
        }
    }
    Ok(None)
}

/// `packRefusal(document)`, for a document [`judged_here`] holds: the admin grant, then each
/// role's carried schemas compiled (`unreadableSchema`, ajv's sentence quoted), the definitions
/// made of them (`carriedSchemaRefusal`), and its definitions as `exportedActionRefusal` reads
/// them, a pair once in the whole file.
pub fn pack_refusal(document: &Value) -> Outcome<Option<String>> {
    let asking =
        core_schemas_pipelineexport_rs::port::role_asking_for_admin_grant(document.clone())
            .map_err(thrown)?;
    if !asking.is_null() {
        return Ok(Some(ADMIN_GRANT_REFUSAL.into()));
    }
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for role in list(&document["roles"]) {
        let slug = text(&role["slug"]);
        for (action, schema) in role["schemasByAction"].as_object().into_iter().flatten() {
            if let ajv::Compiled::Throws(message) = ajv::compiles(schema) {
                return Ok(Some(format!(
                    "The {slug} role's schema for \"{action}\" is not a JSON Schema EO can read: {message}"
                )));
            }
        }
        for schema in carried_schemas(role)? {
            let problems = carried_definition(role, &schema).problems();
            if !problems.is_empty() {
                return Ok(Some(format!(
                    "The {slug} role's \"{}\" action cannot be defined from its schema: {}",
                    schema.0,
                    problems.join(" ")
                )));
            }
        }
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

/// `adoptExportedActions(db, role, actions)`: thrown for a definition the save refuses; the
/// pairs this installation already had differently, and kept.
fn adopt_exported_actions(store: &Store, role: &Value) -> Outcome<Vec<(String, String)>> {
    let slug = text(&role["slug"]);
    let mut kept = Vec::new();
    for carried in exported_actions(role) {
        let now = store.now();
        let adopted = store.write(|connection| {
            adopt_definition(connection, &|| store.new_id(), &carried, true, now)
        })?;
        match adopted {
            Adoption::Refused(problems) => {
                return Err(Thrown(format!(
                    "The {slug} role's \"{}\" action cannot be defined: {}",
                    carried.action,
                    problems.join(" ")
                )));
            }
            Adoption::Kept => kept.push((
                crate::ported::js_trim(slug).to_owned(),
                carried.action.to_owned(),
            )),
            Adoption::Defined | Adoption::Same => {}
        }
    }
    Ok(kept)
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
        store.write(|connection| {
            adopt_definition(connection, &|| store.new_id(), &carried, false, now)
        })?;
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

/// `writeRoles(db, document, signedInBackends, projectId)`: the definitions kept.
fn write_roles(
    store: &Store,
    document: &Value,
    signed_in: &[String],
    project_id: Option<&str>,
) -> Outcome<Vec<(String, String)>> {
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
            live_roles.push(text(&agent["role"]).to_owned());
        }
    }
    let mut kept = Vec::new();
    for role in list(&document["roles"]) {
        kept.extend(adopt_exported_actions(store, role)?);
        if role["prompt"].is_null() {
            continue;
        }
        if live_roles.iter().any(|held| role["slug"] == held.as_str()) {
            continue;
        }
        agent_from_role(store, role, signed_in)?;
    }
    Ok(kept)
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

/// What an import is asked: `ImportPipelineInput`.
pub struct ImportInput<'a> {
    pub document: &'a Value,
    /// Per colliding slug, `"reuse"` or `"import"`.
    pub choices: &'a Map<String, Value>,
    pub project_id: Option<&'a str>,
    pub signed_in: &'a [String],
    /// Per kind, the agent its steps name.
    pub agents: &'a Map<String, Value>,
    /// Bind each step's kind for a rehearsal: the gallery's Preview, and nothing else.
    pub preview: bool,
}

/// What an import wrote: `ImportResult`'s `ok` half.
#[derive(Debug, Default)]
pub struct Imported {
    /// The document's first board, as a pipeline here.
    pub pipeline_id: String,
    /// Its other boards, in its order.
    pub board_pipeline_ids: Vec<String>,
    /// Every step of every board, the document's id to its id here.
    pub step_ids: Vec<(String, String)>,
    /// The names of the modules that arrived unapproved.
    pub unapproved_modules: Vec<String>,
    /// The modules this import wrote, whose tests the caller runs.
    pub created_module_ids: Vec<String>,
    /// The definitions the installation already had differently, and kept: `(role, action)`.
    pub kept_definitions: Vec<(String, String)>,
}

/// `freeSlug(slug, taken)`: `deploy-2`, `deploy-3`, … — the first free name.
fn free_slug(store: &Store, slug: &str, taken: &HashSet<String>) -> String {
    (2..1000)
        .map(|suffix| format!("{slug}-{suffix}"))
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or_else(|| format!("{slug}-{}", store.new_id()))
}

/// Where the modules of a document land: the id each of its slugs names here, the version each
/// created one filed, and which are to be written under which slug.
#[derive(Default)]
struct Modules<'d> {
    id_by_slug: Vec<(String, String)>,
    version_by_slug: Vec<(String, Value)>,
    to_create: Vec<(String, &'d Value)>,
}

impl Modules<'_> {
    fn id_of(&self, slug: &str) -> Option<&str> {
        self.id_by_slug
            .iter()
            .rev()
            .find(|(held, _)| held == slug)
            .map(|(_, id)| id.as_str())
    }

    fn set_id(&mut self, slug: &str, id: String) {
        self.id_by_slug.retain(|(held, _)| held != slug);
        self.id_by_slug.push((slug.to_owned(), id));
    }

    fn version_of(&self, slug: &str) -> Option<&Value> {
        self.version_by_slug
            .iter()
            .rev()
            .find(|(held, _)| held == slug)
            .map(|(_, version)| version)
    }
}

/// `importPipeline(db, input)` for a document [`judged_here`] holds: the refusal, or what was
/// written, in one transaction.
pub fn import_pipeline(
    store: &Store,
    input: &ImportInput<'_>,
) -> Outcome<Result<Imported, String>> {
    let document = input.document;
    if let Some(refusal) = pack_refusal(document)? {
        return Ok(Err(refusal));
    }
    let boards = document_boards(document)?;
    if let Some(problem) = reference_problem(document, &boards)? {
        return Ok(Err(problem));
    }
    if let Some(problem) =
        store.read(|connection| entry_rule_module_problem(connection, document, &boards))?
    {
        return Ok(Err(problem));
    }
    if let Some(problem) = store.read(|connection| {
        Ok(entry_rules_problem(
            connection,
            document,
            &boards,
            input.project_id,
        ))
    })?? {
        return Ok(Err(problem));
    }
    let chosen = if input.preview {
        Vec::new()
    } else {
        match store.read(|connection| {
            Ok(chosen_agents(
                connection,
                document,
                input.project_id,
                input.agents,
            ))
        })?? {
            Ok(chosen) => chosen,
            Err(reason) => return Ok(Err(reason)),
        }
    };

    // Slugs claimed here already, plus the ones this document is about to claim.
    let mut taken: HashSet<String> = store
        .read(|connection| list_modules(connection, true))?
        .iter()
        .map(|module| text(&module["slug"]).to_owned())
        .collect();
    let mut modules = Modules::default();
    for module in list(&document["modules"]) {
        let slug = text(&module["slug"]);
        let local = store.read(|connection| super::module_by_slug(connection, slug))?;
        if let Some(local) = &local {
            match input.choices.get(slug).and_then(Value::as_str) {
                None => {
                    return Ok(Err(format!(
                        "\"{slug}\" already exists here. Choose whether to reuse yours or import theirs alongside it."
                    )));
                }
                Some("reuse") => {
                    modules.set_id(slug, text(&local["id"]).to_owned());
                    continue;
                }
                Some(_) => {}
            }
        }
        let landing = if local.is_some() || taken.contains(slug) {
            free_slug(store, slug, &taken)
        } else {
            slug.to_owned()
        };
        taken.insert(landing.clone());
        modules.to_create.push((landing, module));
    }

    store.begin()?;
    let written = write_import(store, input, &boards, &chosen, &mut modules);
    store.end(written.is_ok())?;
    let mut imported = match written {
        Ok(imported) => imported,
        Err(Thrown(error)) => {
            return Ok(Err(format!("That pipeline could not be imported: {error}")));
        }
    };
    imported.created_module_ids = modules
        .to_create
        .iter()
        .filter_map(|(_, from)| modules.id_of(text(&from["slug"])).map(str::to_owned))
        .collect();
    for module in list(&document["modules"]) {
        let Some(id) = modules.id_of(text(&module["slug"])) else {
            continue;
        };
        let unapproved = store
            .read(|connection| module_row(connection, id))?
            .is_some_and(|row| row["approvedAt"].is_null());
        if unapproved {
            imported
                .unapproved_modules
                .push(text(&module["name"]).to_owned());
        }
    }
    Ok(Ok(imported))
}

/// The modules an import creates, written: never approved on arrival, each with its cases in
/// the document's order and the version the write files.
fn write_modules(store: &Store, modules: &mut Modules<'_>) -> Outcome<()> {
    for (slug, module) in modules.to_create.clone() {
        let now = store.now();
        let saved = store.write(|connection| {
            save_module(
                store,
                connection,
                &json!({
                    "slug": slug,
                    "name": module["name"],
                    "description": module["description"],
                    "code": module["code"],
                    "manifest": module["manifest"],
                    "originalScript": module["originalScript"],
                    "source": "import",
                    "approve": false,
                }),
                now,
            )
        })?;
        if saved["ok"] != true {
            return Err(Thrown(text(&saved["reason"]).to_owned()));
        }
        let id = text(&saved["module"]["id"]).to_owned();
        let now = store.now();
        let added = store.write(|connection| {
            add_module_tests(store, connection, &id, list(&module["tests"]), false, now)
        })?;
        if let Some(refused) = added.iter().find(|added| added["ok"] != true) {
            return Err(Thrown(text(&refused["reason"]).to_owned()));
        }
        let filed = store
            .read(|connection| crate::core::repo::trials::newest_module_version(connection, &id))?;
        let named = text(&module["slug"]);
        modules.set_id(named, id);
        if !filed.is_null() {
            modules.version_by_slug.push((named.to_owned(), filed));
        }
    }
    Ok(())
}

/// `writeImport`.
fn write_import(
    store: &Store,
    input: &ImportInput<'_>,
    boards: &[Value],
    chosen: &[(String, String)],
    modules: &mut Modules<'_>,
) -> Outcome<Imported> {
    let document = input.document;
    let project_id = input.project_id;
    write_item_types(store, document, project_id)?;
    let kept_definitions = write_roles(store, document, input.signed_in, project_id)?;
    write_connectors(store, document, project_id)?;
    write_mcp_servers(store, document)?;
    write_modules(store, modules)?;
    let modules = &*modules;

    let mut step_ids: Vec<(String, String)> = Vec::new();
    for step in document_steps(document)? {
        let id = store.new_id();
        let template = text(&step["id"]).to_owned();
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
        let kind = text(&step["ownerRole"]);
        if input.preview {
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
            // A module step names its module by slug in the document and by id here, at the
            // version this import filed of it (none for one reused from here).
            let runs = (step["type"] == "module")
                .then(|| step["entryAction"].as_str())
                .flatten();
            let mut placed = Map::new();
            placed.insert("id".into(), json!(mapped(text(&step["id"]))));
            placed.insert("pipelineId".into(), json!(pipeline_id));
            placed.insert("position".into(), step["position"].clone());
            placed.insert("name".into(), step["name"].clone());
            placed.insert("type".into(), step["type"].clone());
            placed.insert("agentId".into(), agent_for(step)?);
            placed.insert(
                "entryAction".into(),
                match runs {
                    Some(slug) => json!(modules.id_of(slug).unwrap_or(slug)),
                    None => step["entryAction"].clone(),
                },
            );
            placed.insert(
                "moduleVersion".into(),
                runs.and_then(|slug| modules.version_of(slug))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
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
            // `remapStepReferences(step, mapped).brief ?? null`.
            let brief = match step.get("brief") {
                Some(Value::Array(parts)) => Value::Array(
                    parts
                        .iter()
                        .map(|part| {
                            let mut part = part.clone();
                            if part["show"] == "output"
                                && let Some(named) = part["step"].as_str().map(str::to_owned)
                            {
                                part["step"] = json!(mapped(&named));
                            }
                            part
                        })
                        .collect(),
                ),
                _ => Value::Null,
            };
            placed.insert("brief".into(), brief);
            steps.push(placed);
        }
        let mut routes = Vec::new();
        for route in list(&board["routes"]) {
            let mut placed = route.as_object().cloned().unwrap_or_default();
            placed.insert("pipelineId".into(), json!(pipeline_id));
            placed.insert(
                "fromStepId".into(),
                json!(mapped(text(&route["fromStepId"]))),
            );
            placed.insert("target".into(), json!(mapped(text(&route["target"]))));
            let limit = route.get("traversalLimit").cloned().unwrap_or(Value::Null);
            placed.insert("traversalLimit".into(), limit);
            routes.push(placed);
        }
        // A module rule's slug back to the module it means here, pinned to the version this
        // import filed, or to none for one reused from here.
        let mut rules = Vec::new();
        for rule in list(&head["entryRules"]) {
            let mut placed = rule.as_object().cloned().unwrap_or_default();
            placed.shift_remove("moduleVersion");
            if let Some(slug) = rule_module(rule) {
                let here = match modules.id_of(slug) {
                    Some(id) => id.to_owned(),
                    None => store
                        .read(|connection| super::module_by_slug(connection, slug))?
                        .map_or_else(|| slug.to_owned(), |module| text(&module["id"]).to_owned()),
                };
                placed.insert("module".into(), json!(here));
                if let Some(filed) = modules.version_of(slug) {
                    placed.insert("moduleVersion".into(), filed.clone());
                }
            }
            rules.push(Value::Object(placed));
        }
        let options = GraphOptions {
            entry_step_id: Some(
                head["entryStepId"]
                    .as_str()
                    .map_or(Value::Null, |entry| json!(mapped(entry))),
            ),
            entry_rules: Some(rules),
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
                let id = text(&step["id"]);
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
    let mut pipeline_ids = pipeline_ids.into_iter();
    let Some(pipeline_id) = pipeline_ids.next() else {
        return Err(Thrown("the document has no board".into()));
    };
    Ok(Imported {
        pipeline_id,
        board_pipeline_ids: pipeline_ids.collect(),
        step_ids,
        kept_definitions,
        ..Imported::default()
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
