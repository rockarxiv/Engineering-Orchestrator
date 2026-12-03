//! `supervisor/manualDispatch.ts`: the scheduler's second and third entry points — an agent
//! `@`-mentioned in a comment (ARCHITECTURE.md, "Agent to agent"), and a reply to a parked
//! non-agent step that the system agent is to read (EO-184) — and the contract a rerun request
//! stands on (EO-135, EO-875, EO-474).
//!
//! Kept apart from `tick`, which decides work from item state alone. The open mentions, the
//! active runs and the item come from W7a's store; the parked items, the off-board steps, an
//! item's step and its runs are asked through [`Unported`](crate::core::unported::Unported); an
//! agent's unanswered questions and whether a reply is waiting to be read are W7c's roles'.

use serde_json::{Value, json};

use super::asked::{JsSet, compare_ids, field, found, num_or_zero, same};
use crate::core::memory::js::{get, items, text, thrown};
use crate::core::roles::interpretation::pending_interpretation;
use crate::core::roles::posters::unanswered_questions;
use crate::core::roles::prompts::{ASSIST_ACTION, ASSIST_STEP, SCENARIO_ACTION, SCENARIO_STEP};
use crate::core::store::{Outcome, comments, runs};
use crate::core::unported::Deps;

/// `RESPOND_ACTION`: a manually dispatched run, outside any step's entry action.
pub const RESPOND_ACTION: &str = "respond";

/// `INTERPRET_ACTION` (`@eo/core`).
pub const INTERPRET_ACTION: &str = "interpret";

/// `CONVERSATION_ACTIONS[stepId]`.
fn conversation_action(step_id: &str) -> Option<&'static str> {
    match step_id {
        ASSIST_STEP => Some(ASSIST_ACTION),
        SCENARIO_STEP => Some(SCENARIO_ACTION),
        _ => None,
    }
}

/// `conversationActionFor(stepId)`: the action a conversation's turns run, by its step.
pub fn conversation_action_for(step_id: Option<&str>) -> Option<&'static str> {
    step_id.and_then(conversation_action)
}

/// `rerunContract(db, itemId, agentId, stepId)`: `{ step, action }` where this item, on this
/// step, may be handed back to this agent; none otherwise.
pub fn rerun_contract(
    deps: Deps<'_>,
    item_id: &str,
    agent_id: &str,
    step_id: &Value,
) -> Outcome<Option<Value>> {
    let Some(item) = deps.get_item(item_id)? else {
        return Ok(None);
    };
    if !same(&field(&item, "stepId"), step_id) {
        return Ok(None);
    }
    let Some(step) = found(deps.ask("stepForItem", vec![item.clone()])?) else {
        return Ok(None);
    };
    if eo_js::Js::of(&field(&step, "isTerminal")).truthy() || text(&step, "type") != Some("agent") {
        return Ok(None);
    }
    if field(&step, "entryAction").is_null() || field(&step, "agentId").is_null() {
        return Ok(None);
    }
    if !same(&field(&step, "pipelineId"), &field(&item, "pipelineId")) {
        return Ok(None);
    }
    if !same(&json!(agent_id), &field(&step, "agentId")) {
        return Ok(None);
    }
    let Some(agent) = found(deps.ask("getAgent", vec![json!(agent_id)])?) else {
        return Ok(None);
    };
    if !core_domain_rs::port::staffs_item(agent, item).map_err(thrown)? {
        return Ok(None);
    }
    let action = field(&step, "entryAction");
    Ok(Some(json!({ "step": step, "action": action })))
}

/// `rerunStepFor(db, itemId, agentId, body)`.
fn rerun_step_for(
    deps: Deps<'_>,
    item_id: &str,
    agent_id: &str,
    body: &Value,
) -> Outcome<Option<Value>> {
    let said = eo_js::Js::of(body).to_js_string();
    if !core_mentions_rs::port::asks_to_rerun(said).map_err(thrown)? {
        return Ok(None);
    }
    let step_id = deps
        .get_item(item_id)?
        .map_or(Value::Null, |item| field(&item, "stepId"));
    if step_id.is_null() || crate::core::unported::is_undefined(&step_id) {
        return Ok(None);
    }
    rerun_contract(deps, item_id, agent_id, &step_id)
}

/// `findPendingResponses(db, itemIds)`: one `{ itemId, agentId, commentId, action, rerunStepId? }`
/// per item and agent with an open mention, in the caller's order, each thread top to bottom.
pub fn find_pending_responses(deps: Deps<'_>, item_ids: &[Value]) -> Outcome<Vec<Value>> {
    let open = comments::list_open_agent_mentions(deps.store)?;
    let mut by_item: Vec<(Value, Vec<Value>)> = Vec::new();
    for mention in items(Some(&open)) {
        let item_id = field(mention, "itemId");
        match by_item.iter_mut().find(|(held, _)| same(held, &item_id)) {
            Some((_, on_item)) => on_item.push(mention.clone()),
            None => by_item.push((item_id, vec![mention.clone()])),
        }
    }
    if by_item.is_empty() {
        return Ok(Vec::new());
    }
    let active = runs::list_active_runs(deps.store)?;
    let active_by_item: JsSet = items(Some(&active))
        .iter()
        .map(|run| field(run, "itemId"))
        .collect();
    let off_board = JsSet::of(&deps.ask("offBoardStepIds", Vec::new())?);
    let mut pending = Vec::new();
    for item_id in item_ids {
        let Some((_, mentions)) = by_item.iter().find(|(held, _)| same(held, item_id)) else {
            continue;
        };
        let step_id = match mentions.first().and_then(|first| get(first, "stepId")) {
            None | Some(Value::Null) => json!(""),
            Some(step) => step.clone(),
        };
        let action = if off_board.has(&step_id) {
            step_id.as_str().and_then(conversation_action)
        } else {
            None
        }
        .unwrap_or(RESPOND_ACTION);
        let item_key = eo_js::Js::of(item_id).to_js_string();
        for mention in mentions {
            let agent_id = field(mention, "agentId");
            if text(mention, "authorType") == Some("agent")
                && same(&field(mention, "authorId"), &agent_id)
            {
                continue;
            }
            let agent_key = eo_js::Js::of(&agent_id).to_js_string();
            if let Some(rerun) =
                rerun_step_for(deps, &item_key, &agent_key, &field(mention, "body"))?
            {
                pending.push(json!({
                    "itemId": item_id,
                    "agentId": agent_id,
                    "commentId": field(mention, "commentId"),
                    "action": rerun["action"],
                    "rerunStepId": rerun["step"]["id"],
                }));
                continue;
            }
            if active_by_item.has(item_id) {
                continue;
            }
            pending.push(json!({
                "itemId": item_id,
                "agentId": agent_id,
                "commentId": field(mention, "commentId"),
                "action": action,
            }));
        }
    }
    Ok(dedupe_by_item_and_agent(pending))
}

/// One run per (item, agent) per tick: the newest request of each kept.
fn dedupe_by_item_and_agent(pending: Vec<Value>) -> Vec<Value> {
    let mut seen: Vec<String> = Vec::new();
    let mut kept: Vec<Value> = pending
        .into_iter()
        .rev()
        .filter(|entry| {
            let key = format!(
                "{}:{}",
                eo_js::Js::of(&field(entry, "itemId")).to_js_string(),
                eo_js::Js::of(&field(entry, "agentId")).to_js_string()
            );
            if seen.contains(&key) {
                return false;
            }
            seen.push(key);
            true
        })
        .collect();
    kept.reverse();
    kept
}

/// `newestParkedRun(db, itemId)`: the newest `awaiting_input` run, by `startedAt`, then id.
pub fn newest_parked_run(deps: Deps<'_>, item_id: &str) -> Outcome<Option<Value>> {
    let listed = deps.ask("listRunsForItem", vec![json!(item_id)])?;
    let mut parked: Vec<Value> = items(Some(&listed))
        .iter()
        .filter(|run| text(run, "status") == Some("awaiting_input"))
        .cloned()
        .collect();
    eo_js::sort(&mut parked, |a, b| {
        let by_start = num_or_zero(b, "startedAt") - num_or_zero(a, "startedAt");
        if by_start != 0.0 && !by_start.is_nan() {
            return Ok(by_start);
        }
        Ok(compare_ids(&field(b, "id"), &field(a, "id")))
    })
    .map_err(thrown)?;
    Ok(parked.into_iter().next())
}

/// `findPendingInterpretations(db, itemIds, enabled)`: `{ itemId, agentId, commentId, action }`
/// for each parked item whose reply the system agent is to read.
pub fn find_pending_interpretations(
    deps: Deps<'_>,
    item_ids: &[Value],
    enabled: bool,
) -> Outcome<Vec<Value>> {
    if !enabled {
        return Ok(Vec::new());
    }
    let active = runs::list_active_runs(deps.store)?;
    let active_by_item: JsSet = items(Some(&active))
        .iter()
        .map(|run| field(run, "itemId"))
        .collect();
    let parked_items = JsSet::of(&deps.ask("listAwaitingInputItemIds", Vec::new())?);
    let mut pending = Vec::new();
    for item_id in item_ids {
        if !parked_items.has(item_id) || active_by_item.has(item_id) {
            continue;
        }
        let key = eo_js::Js::of(item_id).to_js_string();
        if !unanswered_questions(deps.store, &key)?.is_empty() {
            continue;
        }
        let item = deps.get_item(&key)?;
        let parked = newest_parked_run(deps, &key)?;
        let (Some(item), Some(parked)) = (item, parked) else {
            continue;
        };
        if let Some(found) = pending_interpretation(deps.store, &item, &parked, enabled)? {
            pending.push(json!({
                "itemId": item_id,
                "agentId": found["agentId"],
                "commentId": found["commentId"],
                "action": INTERPRET_ACTION,
            }));
        }
    }
    Ok(pending)
}
