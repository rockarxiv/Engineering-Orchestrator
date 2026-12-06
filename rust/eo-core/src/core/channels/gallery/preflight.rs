//! The part of `preflightImport` (`modules/pipelineTransfer.ts`) the gallery reads: the pipeline's
//! name, each kind's role slot, the connectors and what its modules need. And `kindChoices`,
//! `documentKinds` and `chosenAgents`, which a card and "Use this" ask before anything is written.
//!
//! A document that carries modules is not read here: what a module needs (its binaries, its
//! secrets, a slug already taken) is the module catalogue's, and the channel is handed back
//! whole ([`super::needs_the_backend`]).

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::core::repo::agents::list_agents;
use crate::core::store::{Outcome, Thrown};

fn thrown(error: String) -> Thrown {
    Thrown(error)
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
    let agents = list_agents(connection).map_err(|error| Thrown(error.to_string()))?;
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
    answers: &serde_json::Map<String, Value>,
) -> Outcome<Result<Vec<(String, String)>, String>> {
    let agents = list_agents(connection).map_err(|error| Thrown(error.to_string()))?;
    let mut chosen = Vec::new();
    for kind in document_kinds(document)? {
        let candidates = kind_candidates(&agents, &kind, project_id)?;
        let names = || {
            candidates
                .iter()
                .map(|agent| agent["name"].as_str().unwrap_or_default().to_owned())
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
fn role_slots_in(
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
fn connector_needs(
    connection: &Connection,
    document: &Value,
    project_id: Option<&str>,
) -> Outcome<Vec<Value>> {
    let mut connectors = Vec::new();
    for connector in document["connectors"].as_array().into_iter().flatten() {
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

/// `preflightImport(db, secrets, document, { projectId, signedInBackends })`, as much of it as
/// `galleryNeeds` reads, for a document that carries no modules.
pub fn preflight(
    connection: &Connection,
    document: &Value,
    project_id: Option<&str>,
    signed_in: Option<&[String]>,
) -> Outcome<Value> {
    let agents = list_agents(connection).map_err(|error| Thrown(error.to_string()))?;
    Ok(json!({
        "pipelineName": document["pipeline"]["name"],
        "roleSlots": role_slots_in(&agents, document, signed_in, project_id)?,
        "connectors": connector_needs(connection, document, project_id)?,
        "missingBinaries": [],
        "missingSecrets": [],
        "moduleCount": document["modules"].as_array().map_or(0, Vec::len),
    }))
}
