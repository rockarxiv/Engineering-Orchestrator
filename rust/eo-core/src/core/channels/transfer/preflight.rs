//! `preflightImport` (`modules/pipelineTransfer.ts`): what a document would need here, before
//! anything is written — what its modules declare, the names its prose and code are written
//! against, what only holds on its author's machine, each kind's role slot, its connectors, its
//! tool surface as capabilities, its types, and why it cannot be imported at all.
//!
//! And `kindChoices`, `documentKinds` and `chosenAgents`, which a card and an import ask before
//! anything is written. One implementation: the gallery's needs check reads this one too.

use std::path::Path;

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use super::export::qualified;
use crate::core::jobs::readiness::{SecretFiles, launchable_from};
use crate::core::repo::agents::list_agents;
use crate::core::store::{Outcome, Thrown};

fn thrown(error: impl std::fmt::Display) -> Thrown {
    Thrown(error.to_string())
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// `documentBoards(document)`.
pub fn document_boards(document: &Value) -> Outcome<Vec<Value>> {
    core_schemas_pipelineexport_rs::port::document_boards(document.clone()).map_err(thrown)
}

/// `documentSteps(document)`: every board's steps.
pub fn document_steps(document: &Value) -> Outcome<Vec<Value>> {
    match core_schemas_pipelineexport_rs::port::document_steps(document.clone()).map_err(thrown)? {
        Value::Array(steps) => Ok(steps),
        _ => Ok(Vec::new()),
    }
}

/// `documentKinds(document)`: each kind an agent step names, once, in step order.
pub fn document_kinds(document: &Value) -> Outcome<Vec<String>> {
    let mut kinds: Vec<String> = Vec::new();
    for step in document_steps(document)? {
        if step["type"] == "agent"
            && let Some(kind) = step["ownerRole"].as_str()
            && !kinds.iter().any(|held| held == kind)
        {
            kinds.push(kind.to_owned());
        }
    }
    Ok(kinds)
}

/// The document's role of this slug, if it carries one.
pub fn role_of<'d>(document: &'d Value, slug: &str) -> Option<&'d Value> {
    document["roles"]
        .as_array()?
        .iter()
        .find(|role| role["slug"] == slug)
}

fn nullable(project_id: Option<&str>) -> Value {
    project_id.map_or(Value::Null, Value::from)
}

/// `kindCandidates(agents, kind, projectId)`.
pub fn kind_candidates(
    agents: &[Value],
    kind: &str,
    project_id: Option<&str>,
) -> Outcome<Vec<Value>> {
    desktop_stepagents_rs::port::kind_candidates(
        Value::Array(agents.to_vec()),
        json!(kind),
        nullable(project_id),
    )
    .map_err(thrown)
}

/// `kindChoices(db, document, projectId)`: the kinds with more than one agent to choose from.
pub fn kind_choices(
    connection: &Connection,
    document: &Value,
    project_id: Option<&str>,
) -> Outcome<Vec<Value>> {
    let agents = list_agents(connection).map_err(thrown)?;
    let mut choices = Vec::new();
    for kind in document_kinds(document)? {
        let candidates = kind_candidates(&agents, &kind, project_id)?;
        if candidates.len() > 1 {
            choices.push(json!({
                "kind": kind,
                "agents": candidates
                    .iter()
                    .map(|agent| json!({ "id": agent["id"], "name": agent["name"], "backend": agent["provider"] }))
                    .collect::<Vec<_>>(),
            }));
        }
    }
    Ok(choices)
}

/// `chosenAgents(db, document, projectId, answers)`: each kind's chosen agent, or the refusal.
pub fn chosen_agents(
    connection: &Connection,
    document: &Value,
    project_id: Option<&str>,
    answers: &Map<String, Value>,
) -> Outcome<Result<Vec<(String, String)>, String>> {
    let agents = list_agents(connection).map_err(thrown)?;
    let mut chosen = Vec::new();
    for kind in document_kinds(document)? {
        let candidates = kind_candidates(&agents, &kind, project_id)?;
        let names = || {
            candidates
                .iter()
                .map(|agent| text(&agent["name"]).to_owned())
                .collect::<Vec<_>>()
                .join(", ")
        };
        if let Some(answer) = answers.get(&kind).and_then(Value::as_str) {
            if !candidates.iter().any(|agent| agent["id"] == answer) {
                let named = agents.iter().find(|agent| agent["id"] == answer);
                let who = named
                    .and_then(|agent| agent["name"].as_str())
                    .unwrap_or("The agent chosen");
                let listed = names();
                return Ok(Err(format!(
                    "{who} is not a \"{kind}\" agent this project can name on its steps. Choose one of: {}.",
                    if listed.is_empty() {
                        "none here"
                    } else {
                        &listed
                    }
                )));
            }
            chosen.push((kind, answer.to_owned()));
            continue;
        }
        if candidates.len() > 1 {
            return Ok(Err(format!(
                "This project has several \"{kind}\" agents — {}. Choose which one its \"{kind}\" steps name.",
                names()
            )));
        }
    }
    Ok(Ok(chosen))
}

/// `kindBinding(candidates, role)`.
fn kind_binding(candidates: usize, role: Option<&Value>) -> &'static str {
    match candidates {
        1 => "existing",
        0 => match role {
            Some(role) if !role["prompt"].is_null() => "create",
            _ => "none",
        },
        _ => "choose",
    }
}

/// `roleSlotsIn(db, document, signedInBackends, projectId)`.
pub(crate) fn role_slots_in(
    agents: &[Value],
    document: &Value,
    signed_in: Option<&[String]>,
    project_id: Option<&str>,
) -> Outcome<Vec<Value>> {
    let mut bound = Vec::new();
    for agent in agents {
        if core_domain_rs::port::is_bound_agent(agent.clone()).map_err(thrown)? {
            bound.push(agent.clone());
        }
    }
    let item = json!({ "previewAt": null, "projectId": nullable(project_id) });
    let mut slots = Vec::new();
    for slug in document_kinds(document)? {
        let role = role_of(document, &slug);
        let staffing = core_domain_rs::port::staffing_agents(
            Value::Array(bound.clone()),
            json!(slug),
            item.clone(),
        )
        .map_err(thrown)?;
        let filled = staffing
            .as_array()
            .is_some_and(|staffing| !staffing.is_empty());
        let recommended = role.map_or(Value::Null, |role| role["backend"].clone());
        let candidates = kind_candidates(agents, &slug, project_id)?;
        let signed_in_to = match (&recommended, signed_in) {
            (Value::String(backend), Some(signed_in)) => {
                Value::Bool(signed_in.iter().any(|held| held == backend))
            }
            _ => Value::Null,
        };
        slots.push(json!({
            "slug": slug,
            "filled": filled,
            "carriesPrompt": role.is_some_and(|role| !role["prompt"].is_null()),
            "recommendedBackend": recommended,
            "recommendedModel": role.map_or(Value::Null, |role| role["model"].clone()),
            "backendSignedIn": signed_in_to,
            "agents": candidates
                .iter()
                .map(|agent| json!({
                    "id": agent["id"],
                    "name": agent["name"],
                    "backend": agent["provider"],
                    "model": agent["model"],
                    "projectId": agent["projectId"],
                }))
                .collect::<Vec<_>>(),
            "binding": kind_binding(candidates.len(), role),
        }));
    }
    Ok(slots)
}

/// `connectorNeeds(db, document, projectId)`: a connector is connected only where its binding
/// says so, which only Jira's can (`isJiraConnected(getJiraBinding(…))`).
pub(crate) fn connector_needs(
    connection: &Connection,
    document: &Value,
    project_id: Option<&str>,
) -> Outcome<Vec<Value>> {
    let mut connectors = Vec::new();
    for connector in list(&document["connectors"]) {
        let connected = match project_id {
            Some(project) if connector["slug"] == "jira" => {
                crate::ported::items::jira_connected(connection, Some(project))
                    .map_err(|error| Thrown(format!("{error:?}")))?
            }
            _ => false,
        };
        connectors.push(json!({
            "slug": connector["slug"],
            "label": connector["label"],
            "description": connector["description"],
            "server": connector["mcpServer"],
            "connected": connected,
        }));
    }
    Ok(connectors)
}

/// `EO_SERVER_CAPABILITIES`.
const EO_SERVER_CAPABILITIES: [(&str, &str); 2] = [
    (
        "eo",
        "reads and updates your items and the comments on them",
    ),
    (
        "repo",
        "reads the code index of the repository an item names",
    ),
];

/// `RESERVED_MCP_SERVER_NAME_LIST`.
const RESERVED_MCP_SERVER_NAMES: [&str; 3] = ["eo", "repo", "eo_admin"];

fn allowed_tools(role: &Value) -> Vec<String> {
    list(&role["allowedTools"])
        .iter()
        .map(|tool| text(tool).to_owned())
        .collect()
}

/// `capabilityLine(db, document, server)`.
fn capability_line(connection: &Connection, document: &Value, server: &str) -> Outcome<String> {
    let written = |found: Option<&Value>| {
        found
            .and_then(|found| found["description"].as_str())
            .filter(|description| !description.is_empty())
            .map(str::to_owned)
    };
    if let Some(carried) = written(
        list(&document["mcpServers"])
            .iter()
            .find(|candidate| candidate["name"] == server),
    ) {
        return Ok(carried);
    }
    if let Some(connector) = written(
        list(&document["connectors"])
            .iter()
            .find(|candidate| candidate["mcpServer"] == server),
    ) {
        return Ok(connector);
    }
    if let Some((_, own)) = EO_SERVER_CAPABILITIES
        .iter()
        .find(|(name, _)| *name == server)
    {
        return Ok((*own).to_owned());
    }
    if let Some(local) = super::server_by_name(connection, server).map_err(thrown)?
        && !local.description.is_empty()
    {
        return Ok(local.description);
    }
    Ok(format!("uses your {server} server"))
}

/// `capabilitiesOf(db, document)`: one line per MCP server the document's roles reach.
fn capabilities_of(connection: &Connection, document: &Value) -> Outcome<Vec<Value>> {
    let mut known: Vec<String> = list(&document["mcpServers"])
        .iter()
        .map(|server| text(&server["name"]).to_owned())
        .collect();
    known.extend(
        list(&document["connectors"])
            .iter()
            .filter_map(|connector| connector["mcpServer"].as_str().map(str::to_owned)),
    );
    known.extend(RESERVED_MCP_SERVER_NAMES.map(str::to_owned));
    known.extend(super::server_names(connection).map_err(thrown)?);

    let mut lines: Vec<(String, String)> = Vec::new();
    for role in list(&document["roles"]) {
        let named = core_agent_capabilities_rs::port::mcp_servers_named_in(
            allowed_tools(role),
            Some(known.clone()),
        )
        .map_err(thrown)?;
        for server in named {
            if lines.iter().any(|(held, _)| *held == server) {
                continue;
            }
            let line = capability_line(connection, document, &server)?;
            lines.push((server, line));
        }
    }
    Ok(lines
        .into_iter()
        .map(|(server, line)| json!({ "server": server, "line": line }))
        .collect())
}

/// `oldNamesIn(document)`: what is written against a name EO has renamed, by where.
fn old_names_in(document: &Value) -> Outcome<Vec<Value>> {
    let mut found = Vec::new();
    let mut add = |place: String, entries: Vec<Value>| {
        if entries.is_empty() {
            return;
        }
        found.push(json!({
            "where": place,
            "names": entries
                .iter()
                .map(|entry| json!({ "deprecated": entry["deprecated"], "replacement": entry["replacement"] }))
                .collect::<Vec<_>>(),
        }));
    };
    let tools = |prose: String| {
        core_deprecations_rs::port::deprecated_tools_named_in(prose).map_err(thrown)
    };
    for role in list(&document["roles"]) {
        if let Some(prompt) = role["prompt"].as_str() {
            add(
                format!("the {} prompt", text(&role["slug"])),
                tools(prompt.to_owned())?,
            );
        }
    }
    for step in document_steps(document)? {
        let name = text(&step["name"]);
        add(
            name.to_owned(),
            tools(format!(
                "{name}\n{}",
                step["instructionsSummary"].as_str().unwrap_or_default()
            ))?,
        );
    }
    for module in list(&document["modules"]) {
        let code = text(&module["code"]).to_owned();
        let mut entries = tools(code.clone())?;
        entries.extend(
            core_deprecations_rs::port::deprecated_context_methods_called_in(code)
                .map_err(thrown)?,
        );
        add(text(&module["name"]).to_owned(), entries);
    }
    Ok(found)
}

/// `templateInputsFor(document, stepId)`: the input values a template's blanks would set on a
/// step.
fn template_inputs_for(document: &Value, step_id: &str) -> Value {
    let prefix = format!("{step_id}.");
    let mut inputs = Map::new();
    for blank in list(&document["template"]["blanks"]) {
        if blank["kind"] != "stepInput" {
            continue;
        }
        if let Some(name) = text(&blank["key"]).strip_prefix(&prefix) {
            crate::core::output_schemas::js_object_insert(
                &mut inputs,
                name.to_owned(),
                blank["default"].clone(),
            );
        }
    }
    Value::Object(inputs)
}

/// `machineSpecificIn(document)`: what looks like it only holds on its author's machine.
fn machine_specific_in(document: &Value, prompts: &Path) -> Outcome<Vec<Value>> {
    let mut found = Vec::new();
    let mut add = |place: &str, warnings: Value| {
        if warnings
            .as_array()
            .is_some_and(|warnings| !warnings.is_empty())
        {
            found.push(json!({ "where": place, "warnings": warnings }));
        }
    };
    for role in list(&document["roles"]) {
        let Some(prompt) = role["prompt"].as_str() else {
            continue;
        };
        let slug = text(&role["slug"]);
        let shipped = crate::ported::registry::load_role_prompt(prompts, slug)
            .map_err(Thrown)?
            .map_or(Value::Null, Value::from);
        add(
            &format!("the {slug} prompt"),
            core_machinespecific_rs::port::instructions_machine_specific_warnings(
                prompt.to_owned(),
                shipped,
            )
            .map_err(thrown)?,
        );
    }
    for step in document_steps(document)? {
        add(
            text(&step["name"]),
            core_machinespecific_rs::port::pipeline_step_machine_specific_warnings(json!({
                "name": step["name"],
                "instructionsSummary": step["instructionsSummary"],
                "inputs": template_inputs_for(document, text(&step["id"])),
            }))
            .map_err(thrown)?,
        );
    }
    for module in list(&document["modules"]) {
        add(
            text(&module["name"]),
            core_machinespecific_rs::port::module_machine_specific_warnings(module.clone())
                .map_err(thrown)?,
        );
    }
    Ok(found)
}

/// The types the document ships, and whether the scope the import writes to has each.
fn item_types_in(
    connection: &Connection,
    document: &Value,
    project_id: Option<&str>,
) -> Outcome<Vec<Value>> {
    let here = super::item_types_in(connection, project_id).map_err(thrown)?;
    let project_name = match project_id {
        None => Value::Null,
        Some(project) => crate::core::repo::projects::get_project(connection, project)
            .map_err(thrown)?
            .map_or(Value::Null, |project| project["name"].clone()),
    };
    let mut types = Vec::new();
    for shipped in list(&document["itemTypes"]) {
        let row = here
            .iter()
            .find(|row| row["packSlug"] == shipped["packSlug"] && row["slug"] == shipped["slug"]);
        let conflict = match row {
            None => Value::Null,
            Some(row) => {
                let collisions = core_itemtypeauthoring_rs::port::added_field_collisions(
                    row["specShape"].clone(),
                    shipped["specShape"].clone(),
                )
                .map_err(thrown)?;
                if collisions.is_empty() {
                    Value::Null
                } else {
                    let mut messages = Vec::new();
                    for field in collisions {
                        messages.push(
                            core_itemtypeauthoring_rs::port::added_field_collision_message(
                                row.clone(),
                                field,
                                project_name.clone(),
                            )
                            .map_err(thrown)?,
                        );
                    }
                    json!(messages.join(" "))
                }
            }
        };
        types.push(json!({
            "type": qualified(shipped),
            "label": shipped["label"],
            "present": row.is_some(),
            "conflict": conflict,
        }));
    }
    Ok(types)
}

/// What the preflight asks of the machine: its secrets and where the packs' prompts are.
pub struct Machine<'a> {
    /// `None` where the core has no module host, and so no secrets it can read.
    pub secrets: Option<&'a SecretFiles>,
    /// `ResourcePaths.prompts`.
    pub prompts: &'a Path,
}

/// `preflightImport(db, secrets, document, { signedInBackends, projectId })`, in the key order
/// the TypeScript builds it, for a document the import judges here
/// ([`super::import::judged_here`]).
pub fn preflight_import(
    connection: &Connection,
    machine: &Machine<'_>,
    document: &Value,
    project_id: Option<&str>,
    signed_in: Option<&[String]>,
) -> Outcome<Value> {
    let directories = eo_process::search_path::search_directories(
        &eo_process::search_path::SearchPathOptions::default(),
    );
    let mut binaries: Vec<(String, Vec<Value>)> = Vec::new();
    let mut secret_names: Vec<(String, Vec<Value>)> = Vec::new();
    let mut wanting: [Vec<Value>; 5] = Default::default();
    let mut collisions = Vec::new();
    let note = |held: &mut Vec<(String, Vec<Value>)>, name: &str, module: &Value| match held
        .iter_mut()
        .find(|(known, _)| known == name)
    {
        Some((_, wanted_by)) => wanted_by.push(module.clone()),
        None => held.push((name.to_owned(), vec![module.clone()])),
    };
    for module in list(&document["modules"]) {
        let needs = &module["manifest"]["needs"];
        for bin in list(&needs["bin"]) {
            if !launchable_from(text(bin), &directories, None) {
                note(&mut binaries, text(bin), &module["name"]);
            }
        }
        for name in list(&needs["env"]) {
            if machine
                .secrets
                .is_some_and(|secrets| secrets.available(text(name)))
            {
                continue;
            }
            note(&mut secret_names, text(name), &module["name"]);
        }
        for (at, key) in ["network", "item", "comment", "attach", "create"]
            .into_iter()
            .enumerate()
        {
            if crate::ported::js::truthy(&needs[key]) {
                wanting[at].push(module["name"].clone());
            }
        }
        if let Some(local) =
            super::module_by_slug(connection, text(&module["slug"])).map_err(thrown)?
        {
            collisions.push(json!({
                "slug": module["slug"],
                "localName": local["name"],
                "incomingName": module["name"],
            }));
        }
    }
    let wanted = |held: Vec<(String, Vec<Value>)>| -> Vec<Value> {
        held.into_iter()
            .map(|(name, wanted_by)| json!({ "name": name, "wantedBy": wanted_by }))
            .collect()
    };
    let [network, item, comment, attach, create] = wanting;
    let agents = list_agents(connection).map_err(thrown)?;

    let mut preflight = Map::new();
    preflight.insert("pipelineName".into(), document["pipeline"]["name"].clone());
    preflight.insert("oldNames".into(), Value::Array(old_names_in(document)?));
    preflight.insert(
        "machineSpecific".into(),
        Value::Array(machine_specific_in(document, machine.prompts)?),
    );
    preflight.insert(
        "roleSlots".into(),
        Value::Array(role_slots_in(&agents, document, signed_in, project_id)?),
    );
    preflight.insert(
        "connectors".into(),
        Value::Array(connector_needs(connection, document, project_id)?),
    );
    preflight.insert(
        "capabilities".into(),
        Value::Array(capabilities_of(connection, document)?),
    );
    preflight.insert(
        "refusal".into(),
        super::import::pack_refusal(document)?.map_or(Value::Null, Value::from),
    );
    preflight.insert(
        "itemTypes".into(),
        Value::Array(item_types_in(connection, document, project_id)?),
    );
    preflight.insert("missingBinaries".into(), Value::Array(wanted(binaries)));
    preflight.insert("missingSecrets".into(), Value::Array(wanted(secret_names)));
    preflight.insert("wantsNetwork".into(), Value::Array(network));
    preflight.insert("readsItems".into(), Value::Array(item));
    preflight.insert("postsComments".into(), Value::Array(comment));
    preflight.insert("attachesFiles".into(), Value::Array(attach));
    preflight.insert("createsItems".into(), Value::Array(create));
    preflight.insert("collisions".into(), Value::Array(collisions));
    preflight.insert(
        "moduleCount".into(),
        json!(list(&document["modules"]).len()),
    );
    Ok(Value::Object(preflight))
}
