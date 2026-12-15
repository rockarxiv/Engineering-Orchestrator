//! `exportPipeline` (`modules/pipelineTransfer.ts`): a pipeline as the document that moves it to
//! another machine — its boards, the roles its steps name with the prompt each runs on, the item
//! types, connectors and servers of its project, and the modules it runs at the version it pins.
//!
//! The document is built in the key order the TypeScript writes it, because the channel answers
//! with `JSON.stringify(document, null, 2)` and that text is what a person keeps.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::document::PIPELINE_EXPORT_VERSION;
use crate::core::boot::templates::origins::{PipelineOrigin, get_pipeline_origin};
use crate::core::repo::agents::list_agents;
use crate::core::repo::module_writes::{list_modules, module_tests};
use crate::core::repo::pipelines::{
    get_pipeline, get_step, list_routes_for_pipeline, list_steps_for_pipeline,
};
use crate::core::repo::trials::get_trial_pipeline;
use crate::core::store::refuse;
use crate::core::store::sql::{all, bound, first, js, json_column};

type R<T> = rusqlite::Result<T>;

/// `ADMIN_MCP_SERVER_NAME`.
const ADMIN_MCP_SERVER_NAME: &str = "eo_admin";

/// `RECOMMENDATION_KEY`.
pub const RECOMMENDATION_KEY: &str = "packRecommendation";

const GONE: &str = "That pipeline no longer exists.";

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// `${value}` of a number or `null`.
fn shown(value: &Value) -> String {
    crate::core::roles::template(Some(value))
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

pub(super) fn is_sentinel(target: &str) -> bool {
    target == "user_attention" || target == "terminal"
}

/// `isTrialPipeline(db, pipelineId)`.
fn is_trial(connection: &Connection, pipeline_id: &str) -> R<bool> {
    Ok(get_trial_pipeline(connection, pipeline_id)?.is_some())
}

/// `pinLabel(version)`.
fn pin_label(version: &Value) -> String {
    if version.is_null() {
        "as it stands".to_owned()
    } else {
        format!("v{}", shown(version))
    }
}

/// A pipeline being exported, with the steps of it that leave.
struct Board {
    pipeline: Value,
    steps: Vec<Value>,
}

/// `linkedBoards(db, pipelineId)`: the pipeline, then every pipeline its routes hand work to.
fn linked_boards(connection: &Connection, pipeline_id: &str) -> R<Vec<Board>> {
    let mut boards = Vec::new();
    let mut queue = std::collections::VecDeque::from([pipeline_id.to_owned()]);
    let mut seen = vec![pipeline_id.to_owned()];
    while let Some(id) = queue.pop_front() {
        let Some(pipeline) = get_pipeline(connection, &id)? else {
            continue;
        };
        let steps: Vec<Value> = list_steps_for_pipeline(connection, &id)?
            .into_iter()
            .filter(|step| step["offBoard"] != true)
            .collect();
        let own: Vec<String> = steps
            .iter()
            .map(|step| text(&step["id"]).to_owned())
            .collect();
        boards.push(Board { pipeline, steps });
        for route in list_routes_for_pipeline(connection, &id)? {
            let target = text(&route["target"]);
            if is_sentinel(target)
                || own.iter().any(|held| held == target)
                || !own.iter().any(|held| held == text(&route["fromStepId"]))
            {
                continue;
            }
            let Some(holder) = get_step(connection, target)? else {
                continue;
            };
            let holding = text(&holder["pipelineId"]).to_owned();
            if holder["offBoard"] == true
                || seen.contains(&holding)
                || is_trial(connection, &holding)?
            {
                continue;
            }
            seen.push(holding.clone());
            queue.push_back(holding);
        }
    }
    Ok(boards)
}

/// `originBoardKey(origin)`: `Some(None)` is the first board's `null`.
fn origin_board_key(origin: &PipelineOrigin) -> R<Option<Value>> {
    let index =
        core_schemas_pipelineexport_rs::port::board_holding(origin.base.clone(), origin.held())
            .map_err(refuse)?;
    let Some(index) = index else {
        return Ok(None);
    };
    let boards = core_schemas_pipelineexport_rs::port::document_boards(origin.base.clone())
        .map_err(refuse)?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(boards.get(index as usize).map(|board| board["key"].clone()))
}

/// `exportedBoardKeys(db, exported, further)`.
fn exported_board_keys(
    connection: &Connection,
    exported: &Value,
    further: &[&Value],
) -> R<Vec<String>> {
    let own = get_pipeline_origin(connection, text(&exported["id"]))?.map(|origin| origin.slug);
    struct Candidate {
        index: usize,
        id: String,
        key: Option<String>,
        same_installation: bool,
    }
    let mut candidates = Vec::new();
    for (index, pipeline) in further.iter().enumerate() {
        let origin = get_pipeline_origin(connection, text(&pipeline["id"]))?;
        let same_installation = match (&origin, &own) {
            (Some(origin), Some(own)) => {
                origin.slug == *own && pipeline["projectId"] == exported["projectId"]
            }
            _ => false,
        };
        let key = match &origin {
            None => None,
            Some(origin) => {
                origin_board_key(origin)?.and_then(|key| key.as_str().map(str::to_owned))
            }
        };
        candidates.push(Candidate {
            index,
            id: text(&pipeline["id"]).to_owned(),
            key,
            same_installation,
        });
    }
    let mut keys = vec![String::new(); further.len()];
    let mut claimed: Vec<String> = Vec::new();
    let order = candidates
        .iter()
        .filter(|each| each.same_installation)
        .chain(candidates.iter().filter(|each| !each.same_installation));
    for candidate in order {
        let mut chosen = match &candidate.key {
            Some(key) if !claimed.contains(key) => key.clone(),
            _ => candidate.id.clone(),
        };
        let mut suffix = 2;
        while claimed.contains(&chosen) {
            chosen = format!("{}-{suffix}", candidate.id);
            suffix += 1;
        }
        claimed.push(chosen.clone());
        keys[candidate.index] = chosen;
    }
    Ok(keys)
}

/// `stepAgentOf(agents, step)`.
fn step_agent_of<'a>(agents: &'a [Value], step: &Value) -> Option<&'a Value> {
    if step["type"] != "agent" || step["agentId"].is_null() {
        return None;
    }
    agents.iter().find(|agent| agent["id"] == step["agentId"])
}

/// `exportedBoard(db, board, exported, slugById)`: `{ pipeline, steps, routes }`.
fn exported_board(
    connection: &Connection,
    board: &Board,
    agents: &[Value],
    exported: &[String],
    slug_by_id: &[(String, String)],
) -> R<Map<String, Value>> {
    let pipeline = &board.pipeline;
    let carried = |id: &str| exported.iter().any(|held| held == id);
    let slug_of = |id: &str| {
        slug_by_id
            .iter()
            .find(|(held, _)| held == id)
            .map(|(_, slug)| slug.clone())
    };
    let mut head = Map::new();
    head.insert("name".into(), pipeline["name"].clone());
    head.insert("icon".into(), pipeline["icon"].clone());
    head.insert(
        "entryStepId".into(),
        match pipeline["entryStepId"].as_str() {
            Some(entry) if carried(entry) => json!(entry),
            _ => Value::Null,
        },
    );
    let rules: Vec<Value> = list(&pipeline["entryRules"])
        .iter()
        .map(|rule| {
            let mut rule = rule.clone();
            if rule["kind"] == "module"
                && let Some(module) = rule.get("module").cloned()
                && let Some(slug) = module.as_str().and_then(slug_of)
            {
                rule["module"] = json!(slug);
            }
            rule
        })
        .collect();
    head.insert("entryRules".into(), Value::Array(rules));

    let mut steps = Vec::new();
    for step in &board.steps {
        let module_step = step["type"] == "module";
        let mut out = Map::new();
        out.insert("id".into(), step["id"].clone());
        out.insert("position".into(), step["position"].clone());
        out.insert("name".into(), step["name"].clone());
        out.insert("type".into(), step["type"].clone());
        out.insert(
            "ownerRole".into(),
            step_agent_of(agents, step).map_or(Value::Null, |agent| agent["role"].clone()),
        );
        out.insert(
            "entryAction".into(),
            match step["entryAction"].as_str() {
                Some(action) if module_step => json!(slug_of(action).unwrap_or(action.to_owned())),
                _ => step["entryAction"].clone(),
            },
        );
        if module_step && !step["moduleVersion"].is_null() {
            out.insert("moduleVersion".into(), step["moduleVersion"].clone());
        }
        out.insert(
            "instructionsSummary".into(),
            step["instructionsSummary"].clone(),
        );
        out.insert("isTerminal".into(), step["isTerminal"].clone());
        out.insert("planMode".into(), step["planMode"].clone());
        out.insert("results".into(), step["results"].clone());
        out.insert("watch".into(), step["watch"].clone());
        if !step["brief"].is_null() {
            out.insert("brief".into(), step["brief"].clone());
        }
        steps.push(Value::Object(out));
    }

    let mut routes = Vec::new();
    for route in list_routes_for_pipeline(connection, text(&pipeline["id"]))? {
        let target = text(&route["target"]);
        if !carried(text(&route["fromStepId"])) || !(is_sentinel(target) || carried(target)) {
            continue;
        }
        let mut out = Map::new();
        for key in [
            "fromStepId",
            "resultKey",
            "label",
            "tone",
            "target",
            "position",
        ] {
            out.insert(key.into(), route[key].clone());
        }
        if !route["traversalLimit"].is_null() {
            out.insert("traversalLimit".into(), route["traversalLimit"].clone());
        }
        routes.push(Value::Object(out));
    }

    let mut out = Map::new();
    out.insert("pipeline".into(), Value::Object(head));
    out.insert("steps".into(), Value::Array(steps));
    out.insert("routes".into(), Value::Array(routes));
    Ok(out)
}

/// `listActionDefinitionsForRole(db, role)` as the export carries each: its action, description,
/// results and fields, and its learning review where somebody set one.
fn exported_actions(connection: &Connection, role: &str) -> R<Vec<Value>> {
    let mut actions = Vec::new();
    for row in all(
        connection,
        "SELECT action, description, results, fields FROM action_definitions \
         WHERE action_definitions.role = ?1 ORDER BY action_definitions.action ASC",
        &[bound(role)],
    )? {
        let results = json_column(&row[2], "action_definitions.results")?;
        let fields = json_column(&row[3], "action_definitions.fields")?;
        // `toResults`: every result a key, a label and a meaning, or none of them.
        let results = match &results {
            Value::Array(found) => found
                .iter()
                .map(|result| {
                    let field = |key: &str| result.get(key).filter(|value| value.is_string());
                    Some(json!({
                        "key": field("key")?,
                        "label": field("label")?,
                        "meaning": field("meaning")?,
                    }))
                })
                .collect::<Option<Vec<Value>>>()
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut action = Map::new();
        action.insert("action".into(), js(&row[0]));
        action.insert("description".into(), js(&row[1]));
        action.insert("results".into(), Value::Array(results));
        action.insert(
            "fields".into(),
            if fields.is_object() {
                fields
            } else {
                json!({})
            },
        );
        // `getActionLearningReview(db, role, action)`.
        if let Some(setting) = first(
            connection,
            "SELECT learning_review FROM action_settings WHERE action_settings.role = ?1 AND action_settings.action = ?2",
            &[bound(role), row[0].clone()],
        )? {
            action.insert(
                "learningReview".into(),
                Value::Bool(crate::core::store::sql::boolean(&setting[0])),
            );
        }
        actions.push(Value::Object(action));
    }
    Ok(actions)
}

/// `schemasByActionFor(slug)`: what an installed pack holds this role's shipped actions to (the
/// intake document composed over the packs' shipped item types, as the system role declares it),
/// or `None` where a schema the role declares is one the core does not hold as data (a pack's
/// `output_schemas` leaves it Node's), so that only the backend can write it down.
pub(super) fn schemas_by_action_for(slug: &str) -> Option<Value> {
    let mut schemas = Map::new();
    if let Some(role) = crate::ported::registry::role(slug) {
        for action in role.schemas {
            if let Some(composed) = crate::core::output_schemas::shipped_composed_document(action) {
                schemas.insert((*action).to_owned(), composed.ok()?);
                continue;
            }
            let shipped = crate::pack::installed()
                .iter()
                .flat_map(|pack| pack.output_schemas())
                .find(|schema| schema.action == *action)?;
            schemas.insert((*action).to_owned(), shipped.document.clone());
        }
    }
    Some(Value::Object(schemas))
}

/// `recommendationOf(agent)`: `(backend, model)`.
fn recommendation_of(agent: &Value) -> R<(Value, Value)> {
    if core_domain_rs::port::is_bound_agent(agent.clone()).map_err(refuse)? {
        return Ok((agent["provider"].clone(), agent["model"].clone()));
    }
    // `CarriedRecommendationSchema`: each a string, null or absent.
    let read = |carried: &Map<String, Value>, key: &str| match carried.get(key) {
        None | Some(Value::Null) => Some(Value::Null),
        Some(Value::String(text)) => Some(json!(text)),
        Some(_) => None,
    };
    let carried = agent["config"]
        .get(RECOMMENDATION_KEY)
        .and_then(Value::as_object)
        .and_then(|carried| Some((read(carried, "backend")?, read(carried, "model")?)));
    Ok(carried.unwrap_or((Value::Null, Value::Null)))
}

/// `exportedRoles(db, steps, projectId)`: the roles, and who holds the admin grant among them.
/// `None` where a role's shipped schemas are not all the core's to write down
/// ([`schemas_by_action_for`]).
fn exported_roles(
    connection: &Connection,
    agents: &[Value],
    steps: &[&Value],
    project_id: &Value,
) -> R<Option<(Vec<Value>, Option<String>)>> {
    let named: Vec<&Value> = steps
        .iter()
        .filter_map(|step| step_agent_of(agents, step))
        .collect();
    let mut wanted: Vec<&str> = Vec::new();
    for agent in &named {
        let role = text(&agent["role"]);
        if !wanted.contains(&role) {
            wanted.push(role);
        }
    }
    let item = json!({ "projectId": project_id });
    let mut reaching = Vec::new();
    for agent in agents {
        if agent["archivedAt"].is_null()
            && core_domain_rs::port::serves_project(agent.clone(), item.clone()).map_err(refuse)?
        {
            reaching.push(agent);
        }
    }
    let live: Vec<&Value> = named
        .iter()
        .copied()
        .filter(|agent| agent["archivedAt"].is_null() && agent["deletedAt"].is_null())
        .chain(
            reaching
                .iter()
                .copied()
                .filter(|agent| !agent["projectId"].is_null()),
        )
        .chain(
            reaching
                .iter()
                .copied()
                .filter(|agent| agent["projectId"].is_null()),
        )
        .collect();

    let mut document = Vec::new();
    let mut admin_grant_held_by = None;
    for slug in wanted {
        let actions = exported_actions(connection, slug)?;
        let mut role = Map::new();
        role.insert("slug".into(), json!(slug));
        let Some(agent) = live.iter().find(|agent| agent["role"] == slug) else {
            if !actions.is_empty() {
                role.insert("prompt".into(), Value::Null);
                let Some(schemas) = schemas_by_action_for(slug) else {
                    return Ok(None);
                };
                role.insert("schemasByAction".into(), schemas);
                role.insert("actions".into(), Value::Array(actions));
                role.insert("allowedTools".into(), Value::Null);
                role.insert("backend".into(), Value::Null);
                role.insert("model".into(), Value::Null);
                document.push(Value::Object(role));
            }
            continue;
        };
        let allowed = core_agent_capabilities_rs::port::allowed_tools_of(agent["config"].clone())
            .map_err(refuse)?;
        if let Some(tools) = allowed.as_array() {
            let tools: Vec<String> = tools.iter().map(|tool| text(tool).to_owned()).collect();
            if core_agent_capabilities_rs::port::names_admin_server(tools).map_err(refuse)? {
                admin_grant_held_by = Some(text(&agent["name"]).to_owned());
            }
        }
        let (backend, model) = recommendation_of(agent)?;
        role.insert("prompt".into(), agent["instructions"].clone());
        let Some(schemas) = schemas_by_action_for(slug) else {
            return Ok(None);
        };
        role.insert("schemasByAction".into(), schemas);
        role.insert("actions".into(), Value::Array(actions));
        role.insert("allowedTools".into(), allowed);
        role.insert("backend".into(), backend);
        role.insert("model".into(), model);
        document.push(Value::Object(role));
    }
    Ok(Some((document, admin_grant_held_by)))
}

/// `qualifiedItemType(ref)`.
pub(super) fn qualified(item_type: &Value) -> String {
    format!(
        "{}:{}",
        text(&item_type["packSlug"]),
        text(&item_type["slug"])
    )
}

/// `exportedItemTypes(db, projectId)`: the scope's rows, by pack and word.
fn exported_item_types(connection: &Connection, project_id: &Value) -> R<Vec<Value>> {
    let mut types = Vec::new();
    for row in super::item_types_in(connection, project_id.as_str())? {
        let mut out = Map::new();
        for key in [
            "packSlug",
            "slug",
            "label",
            "plural",
            "container",
            "specShape",
            "actionOverrides",
        ] {
            out.insert(key.into(), row[key].clone());
        }
        types.push(Value::Object(out));
    }
    types.sort_by(|left, right| {
        crate::ported::connectors::collate(&qualified(left), &qualified(right))
    });
    Ok(types)
}

/// `connectorDefinitionsForProject(db, projectId)`, none for a pipeline on no project.
fn exported_connectors(connection: &Connection, project_id: &Value) -> R<Vec<Value>> {
    let Some(project_id) = project_id.as_str() else {
        return Ok(Vec::new());
    };
    let mut connectors = Vec::new();
    for row in all(
        connection,
        "SELECT connector, config FROM connector_bindings WHERE connector_bindings.project_id = ?1 \
         ORDER BY connector_bindings.created_at ASC",
        &[bound(project_id)],
    )? {
        let slug = js(&row[0]);
        // A connector EO ships is described by EO (`CONNECTOR_DEFINITIONS`).
        if slug == "jira" {
            connectors.push(json!({
                "slug": "jira",
                "label": "Jira",
                "description": "reads and updates your Jira issues",
                "mcpServer": null,
            }));
            continue;
        }
        let config = match &row[1] {
            Sql::Null => Value::Null,
            held => json_column(held, "connector_bindings.config")?,
        };
        // `CarriedConnectorDefinitionSchema`, else a bare definition naming the slug.
        let carried = config.get("definition").and_then(Value::as_object).and_then(|held| {
            let label = held.get("label").and_then(Value::as_str).filter(|label| !label.is_empty())?;
            let description = held.get("description").and_then(Value::as_str)?;
            let server = match held.get("mcpServer") {
                None | Some(Value::Null) => Value::Null,
                Some(Value::String(server)) => json!(server),
                Some(_) => return None,
            };
            Some(json!({ "slug": slug, "label": label, "description": description, "mcpServer": server }))
        });
        connectors.push(carried.unwrap_or_else(
            || json!({ "slug": slug, "label": slug, "description": "", "mcpServer": null }),
        ));
    }
    Ok(connectors)
}

/// `exportedMcpServers(db, roles)`: the catalogue rows the roles' tool surfaces name, by name.
fn exported_mcp_servers(connection: &Connection, roles: &[Value]) -> R<Vec<Value>> {
    let catalogue = super::server_names(connection)?;
    let mut wanted: Vec<String> = Vec::new();
    for role in roles {
        let allowed: Vec<String> = list(&role["allowedTools"])
            .iter()
            .map(|tool| text(tool).to_owned())
            .collect();
        for name in
            core_agent_capabilities_rs::port::mcp_servers_named_in(allowed, Some(catalogue.clone()))
                .map_err(refuse)?
        {
            if !wanted.contains(&name) {
                wanted.push(name);
            }
        }
    }
    let mut servers = Vec::new();
    for name in wanted {
        if let Some(server) = super::server_by_name(connection, &name)? {
            servers.push(json!({
                "name": server.name,
                "description": server.description,
                "connector": server.connector,
            }));
        }
    }
    servers.sort_by(|left, right| {
        crate::ported::connectors::collate(text(&left["name"]), text(&right["name"]))
    });
    Ok(servers)
}

/// `vocabularyOf(types, steps)`.
fn vocabulary_of(types: &[Value], steps: &[&Value]) -> Value {
    let mut results: Vec<(Value, Value)> = Vec::new();
    for step in steps {
        for result in list(&step["results"]) {
            if !results.iter().any(|(key, _)| *key == result["key"]) {
                results.push((result["key"].clone(), result["label"].clone()));
            }
        }
    }
    json!({
        "types": types
            .iter()
            .map(|kind| json!({ "type": qualified(kind), "label": kind["label"], "plural": kind["plural"] }))
            .collect::<Vec<_>>(),
        "results": results
            .into_iter()
            .map(|(key, label)| json!({ "key": key, "label": label }))
            .collect::<Vec<_>>(),
    })
}

/// `getModuleVersion(db, moduleId, number)` as the export reads it: the version's code, manifest
/// and cases (the live ones while it is the newest), or `None` where it is not kept.
fn module_version(
    connection: &Connection,
    module_id: &str,
    number: &Value,
) -> R<Option<(Value, Value, Vec<Value>)>> {
    let rows = all(
        connection,
        "SELECT id, number, code, manifest, tests FROM module_versions WHERE module_versions.module_id = ?1 \
         ORDER BY module_versions.number ASC",
        &[bound(module_id)],
    )?;
    let Some(row) = rows
        .iter()
        .find(|row| js(&row[1]).as_f64() == number.as_f64())
    else {
        return Ok(None);
    };
    let current = rows.last().is_some_and(|last| last[0] == row[0]);
    let tests = if current {
        module_tests(connection, module_id)?
    } else {
        list(&json_column(&row[4], "module_versions.tests")?).to_vec()
    };
    Ok(Some((
        js(&row[2]),
        json_column(&row[3], "module_versions.manifest")?,
        tests,
    )))
}

/// The modules a document carries: each with the version pinned and who pinned it first.
type Used<'c> = Vec<(&'c Value, Value, String)>;

/// One pin of a module noted, or the disagreement with the pin already noted: an export carries
/// one version of each module.
fn pin<'c>(used: &mut Used<'c>, module: &'c Value, version: Value, by: String) -> Option<String> {
    match used.iter().find(|(held, _, _)| held["id"] == module["id"]) {
        None => {
            used.push((module, version, by));
            None
        }
        Some((_, held, _)) if *held == version => None,
        Some((_, held, pinned_by)) => Some(format!(
            "{pinned_by} runs \"{}\" {} and {by} runs {}. An export carries one version of each module, so pin both to the same version and export again.",
            text(&module["name"]),
            pin_label(held),
            pin_label(&version)
        )),
    }
}

/// What an export came to.
pub enum Exported {
    /// The document, in the key order `JSON.stringify` writes the TypeScript's.
    Document(Value),
    /// `{ ok: false, reason }`.
    Refused(String),
    /// The backend's to build: a role's shipped schema is not the core's to write down.
    Unjudged,
}

/// `exportPipeline(db, pipelineId)`: the document, or why there is none.
pub fn export_pipeline(connection: &Connection, pipeline_id: &str) -> R<Exported> {
    let Some(pipeline) = get_pipeline(connection, pipeline_id)? else {
        return Ok(Exported::Refused(GONE.to_owned()));
    };
    if is_trial(connection, pipeline_id)? {
        return Ok(Exported::Refused(GONE.to_owned()));
    }

    let boards = linked_boards(connection, pipeline_id)?;
    let steps: Vec<&Value> = boards.iter().flat_map(|board| board.steps.iter()).collect();
    let catalogue = list_modules(connection, true)?;
    let by_id = |id: &str| catalogue.iter().find(|module| module["id"] == id);

    // Each module the document carries, the version its steps and rules pin, and who pins it.
    let mut used: Used<'_> = Vec::new();
    for step in &steps {
        let (true, Some(action)) = (step["type"] == "module", step["entryAction"].as_str()) else {
            continue;
        };
        let Some(module) = by_id(action) else {
            return Ok(Exported::Refused(format!(
                "\"{}\" runs a module this installation no longer has, so the pipeline cannot be exported whole.",
                text(&step["name"])
            )));
        };
        let by = format!("\"{}\"", text(&step["name"]));
        if let Some(disagreement) = pin(&mut used, module, step["moduleVersion"].clone(), by) {
            return Ok(Exported::Refused(disagreement));
        }
    }
    for board in &boards {
        for rule in list(&board.pipeline["entryRules"]) {
            let (true, Some(named)) = (rule["kind"] == "module", rule.get("module")) else {
                continue;
            };
            let Some(module) = named.as_str().and_then(by_id) else {
                return Ok(Exported::Refused(format!(
                    "An entry rule runs a module this installation no longer has (\"{}\"), so the pipeline cannot be exported whole.",
                    shown(named)
                )));
            };
            let version = rule.get("moduleVersion").cloned().unwrap_or(Value::Null);
            if let Some(disagreement) = pin(&mut used, module, version, "an entry rule".to_owned())
            {
                return Ok(Exported::Refused(disagreement));
            }
        }
    }

    let mut modules = Vec::new();
    for (module, version, _) in &used {
        let id = text(&module["id"]);
        let pinned = if version.is_null() {
            None
        } else {
            match module_version(connection, id, version)? {
                Some(pinned) => Some(pinned),
                None => {
                    return Ok(Exported::Refused(format!(
                        "\"{}\" v{} is pinned by this pipeline and no longer kept, so the pipeline cannot be exported whole.",
                        text(&module["name"]),
                        shown(version)
                    )));
                }
            }
        };
        let (code, manifest, tests) = match pinned {
            Some(pinned) => pinned,
            None => (
                module["code"].clone(),
                module["manifest"].clone(),
                module_tests(connection, id)?,
            ),
        };
        let mut out = Map::new();
        out.insert("slug".into(), module["slug"].clone());
        out.insert("name".into(), module["name"].clone());
        out.insert("description".into(), module["description"].clone());
        out.insert("code".into(), code);
        out.insert("manifest".into(), manifest);
        out.insert("originalScript".into(), module["originalScript"].clone());
        out.insert(
            "tests".into(),
            tests
                .iter()
                .map(|test| json!({ "description": test["description"], "source": test["source"] }))
                .collect(),
        );
        out.insert("version".into(), version.clone());
        modules.push(Value::Object(out));
    }

    let slug_by_id: Vec<(String, String)> = used
        .iter()
        .map(|(module, _, _)| {
            (
                text(&module["id"]).to_owned(),
                text(&module["slug"]).to_owned(),
            )
        })
        .collect();
    let exported: Vec<String> = steps
        .iter()
        .map(|step| text(&step["id"]).to_owned())
        .collect();
    let agents = list_agents(connection)?;
    let mut exported_boards = Vec::new();
    for board in &boards {
        exported_boards.push(exported_board(
            connection,
            board,
            &agents,
            &exported,
            &slug_by_id,
        )?);
    }
    let further: Vec<&Value> = boards.iter().skip(1).map(|board| &board.pipeline).collect();
    let keys = exported_board_keys(connection, &pipeline, &further)?;
    let mut exported_boards = exported_boards.into_iter();
    let Some(mut first) = exported_boards.next() else {
        return Ok(Exported::Refused(GONE.to_owned()));
    };
    let rest: Vec<Value> = exported_boards
        .zip(keys)
        .map(|(board, key)| {
            let mut out = Map::new();
            out.insert("key".into(), json!(key));
            out.extend(board);
            Value::Object(out)
        })
        .collect();

    let Some((roles, admin_grant_held_by)) =
        exported_roles(connection, &agents, &steps, &pipeline["projectId"])?
    else {
        return Ok(Exported::Unjudged);
    };
    if let Some(holder) = admin_grant_held_by {
        return Ok(Exported::Refused(format!(
            "\"{holder}\" is allowed EO's admin tools, and a pack may not carry that grant — no installation would be able to import this. Take \"{ADMIN_MCP_SERVER_NAME}\" off that agent's allowed tools, or export a pipeline that does not use it."
        )));
    }

    let types = exported_item_types(connection, &pipeline["projectId"])?;
    let connectors = exported_connectors(connection, &pipeline["projectId"])?;
    let servers = exported_mcp_servers(connection, &roles)?;
    let vocabulary = vocabulary_of(&types, &steps);

    let mut document = Map::new();
    document.insert("eoPipelineExport".into(), json!(PIPELINE_EXPORT_VERSION));
    document.insert("template".into(), Value::Null);
    for key in ["pipeline", "steps", "routes"] {
        document.insert(key.into(), first.remove(key).unwrap_or(Value::Null));
    }
    document.insert("boards".into(), Value::Array(rest));
    document.insert("roles".into(), Value::Array(roles));
    document.insert("itemTypes".into(), Value::Array(types));
    document.insert("connectors".into(), Value::Array(connectors));
    document.insert("mcpServers".into(), Value::Array(servers));
    document.insert("vocabulary".into(), vocabulary);
    document.insert("previewItem".into(), pipeline["previewItem"].clone());
    document.insert("modules".into(), Value::Array(modules));
    Ok(Exported::Document(Value::Object(document)))
}
