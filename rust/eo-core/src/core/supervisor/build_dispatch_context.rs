//! `supervisor/buildDispatchContext.ts`, its synchronous half: the comments an agent has not
//! seen (EO-89, EO-91, EO-176, EO-396), each attributed to a name and a role as the engine's pure
//! assembly takes them.
//!
//! The watermark is the prior run's end, ties broken on the id; the messages a person sent into
//! the turn are read off that run's own log (`human_message`, through W7a's store): a delivered
//! one is in the thread being resumed, a queued one is carried. The agent's own comments are left
//! out — it wrote them.
//!
//! Seams, still TypeScript: `buildDispatchContext`, `buildSeedContext` and `buildTurnContext`
//! are asynchronous (the developer pack's `stackedDependencyNotes` and `reviewAppendix` reach git
//! and the forge, over `call pack.*`), and `buildFollowUpContext`, though synchronous, renders the
//! item through the folded registry (`registryForItem`, `actionOverridesFor`,
//! `packMeaningInForce`) and the pack's section renderers, which are not ported; S5 assembles it
//! with `eo_engine::context::assemble_follow_up_context` from [`follow_up_comments`].

use serde_json::{Value, json};

use super::asked::{JsSet, field, lt, num, object, same};
use crate::core::memory::js::{get, items, text};
use crate::core::store::{Outcome, run_events};
use crate::core::unported::Deps;

/// `DEFAULT_CONTEXT_MAX_TOKENS`.
pub const DEFAULT_CONTEXT_MAX_TOKENS: u32 = 24_000;

/// `HUMAN_MESSAGE_EVENT` (`@eo/core`).
pub const HUMAN_MESSAGE_EVENT: &str = "human_message";

/// `attribute(comment, agentsById)`: a comment as the engine's assembly takes it, its author
/// resolved to a name and a role.
pub fn attribute_comment(comment: &Value, agents: &[Value]) -> Value {
    let author_id = field(comment, "authorId");
    let agent = if eo_js::Js::of(&author_id).truthy() {
        agents
            .iter()
            .rev()
            .find(|agent| same(&field(agent, "id"), &author_id))
    } else {
        None
    };
    let author_name = match text(comment, "authorType") {
        Some("human") => json!("you"),
        Some("engine") => json!("EO"),
        Some("module") => json!("a module"),
        _ => match agent.and_then(|agent| get(agent, "name")) {
            Some(name) if !name.is_null() => name.clone(),
            _ => json!("unknown agent"),
        },
    };
    let author_role = match agent.and_then(|agent| get(agent, "role")) {
        Some(role) if !role.is_null() => role.clone(),
        _ => Value::Null,
    };
    let attachments: Vec<Value> = match get(comment, "attachments") {
        None | Some(Value::Null) => Vec::new(),
        Some(listed) => items(Some(listed))
            .iter()
            .filter(|attachment| eo_js::Js::of(&field(attachment, "id")).truthy())
            .map(|attachment| {
                object([
                    ("id", field(attachment, "id")),
                    ("name", field(attachment, "name")),
                    ("mimeType", field(attachment, "mimeType")),
                    ("size", field(attachment, "size")),
                    (
                        "origin",
                        match get(attachment, "origin") {
                            None | Some(Value::Null) => json!("eo"),
                            Some(origin) => origin.clone(),
                        },
                    ),
                    ("synchronizationState", json!("local")),
                ])
            })
            .collect(),
    };
    object([
        ("id", field(comment, "id")),
        ("authorType", field(comment, "authorType")),
        ("authorName", author_name),
        ("authorRole", author_role),
        ("parentId", field(comment, "parentId")),
        ("body", field(comment, "body")),
        ("kind", field(comment, "kind")),
        ("attachments", Value::Array(attachments)),
        ("pinned", field(comment, "pinned")),
        ("createdAt", field(comment, "createdAt")),
    ])
}

/// `saidDuring(db, priorRun)`: the comment ids the run was handed mid-turn, and those left for the
/// next turn.
fn said_during(deps: Deps<'_>, prior_run: &Value) -> Outcome<(JsSet, JsSet)> {
    let mut queued = JsSet::new();
    let mut delivered = JsSet::new();
    let run_id = eo_js::Js::of(&field(prior_run, "id")).to_js_string();
    let events = run_events::list_run_events(deps.store, &run_id)?;
    for event in items(Some(&events)) {
        if text(event, "type") != Some(HUMAN_MESSAGE_EVENT) {
            continue;
        }
        let payload = field(event, "payload");
        if !eo_js::Js::of(&payload).truthy() {
            continue;
        }
        let into = if eo_js::Js::of(&field(&payload, "delivered")).truthy() {
            &mut delivered
        } else {
            &mut queued
        };
        into.add(field(&payload, "commentId"));
    }
    Ok((queued, delivered))
}

/// `followUpComments(db, itemId, agentId, priorRun)`: what the agent has not seen since its prior
/// run, attributed.
pub fn follow_up_comments(
    deps: Deps<'_>,
    item_id: &str,
    agent_id: &Value,
    prior_run: &Value,
) -> Outcome<Vec<Value>> {
    let listed = deps.ask("listAgents", Vec::new())?;
    let agents = items(Some(&listed));
    let ended_at = match get(prior_run, "endedAt") {
        None | Some(Value::Null) => 0.0,
        Some(at) => eo_js::Js::of(at).to_number(),
    };
    let (queued, delivered) = said_during(deps, prior_run)?;
    let prior_id = field(prior_run, "id");
    let thread = deps.ask("listCommentsForItem", vec![json!(item_id)])?;
    Ok(items(Some(&thread))
        .iter()
        .filter(|comment| !delivered.has(&field(comment, "id")))
        .filter(|comment| {
            let created_at = num(comment, "createdAt");
            let id = field(comment, "id");
            created_at > ended_at
                || (created_at == ended_at && lt(&prior_id, &id))
                || queued.has(&id)
                || (text(comment, "authorType") == Some("human") && lt(&prior_id, &id))
        })
        .filter(|comment| {
            !(text(comment, "authorType") == Some("agent")
                && same(&field(comment, "authorId"), agent_id))
        })
        .map(|comment| attribute_comment(comment, agents))
        .collect())
}
