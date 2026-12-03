//! What the assistant did in the person's place while testing a draft (EO-585), as
//! `trials/onBehalf.ts` says it: the note under it, the acting agent a stand-in's write names, and
//! the three readers the roles ask of a thread (`standInAgentIds`, `isStandInReply`,
//! `withoutOnYourBehalfNote`), which were a copy of their own in `core::roles::stand_ins` until
//! the flip (F1b) folded them here.

use serde_json::{Value, json};

use crate::core::memory::js::get;
use crate::core::roles::reads::{get_item, list_agents};
use crate::core::roles::{field, template, text, thrown};
use crate::core::store::{Outcome, Store};
use crate::core::unported::Deps;

/// `ON_YOUR_BEHALF_TRIAL`: the words EO's note on a stand-in's comment starts with.
pub const ON_YOUR_BEHALF_TRIAL: &str = "On your behalf, trial";

/// `onYourBehalfNote(act)`: one line, under whatever the assistant wrote.
pub fn on_your_behalf_note(act: &str) -> String {
    let did = match act {
        "decided" => "pressed this",
        "answered" => "answered this",
        "wrote" => "wrote this",
        _ => "undefined",
    };
    format!(
        "_{ON_YOUR_BEHALF_TRIAL}: the assistant {did} in your place while testing a draft pipeline. You were not asked._"
    )
}

/// `withOnYourBehalfNote(body, act)`.
pub fn with_on_your_behalf_note(body: &str, act: &str) -> String {
    if body.is_empty() {
        on_your_behalf_note(act)
    } else {
        format!("{body}\n\n{}", on_your_behalf_note(act))
    }
}

/// `standInBody(item, body, act)`: the body, noted where the item is a trial's.
pub fn stand_in_body(item: &Value, body: &str, act: &str) -> String {
    if matches!(get(item, "trialAt"), Some(Value::Null)) {
        body.to_owned()
    } else {
        with_on_your_behalf_note(body, act)
    }
}

/// `actingAgentFor(db, actingAgentId)`: the agent a stand-in's write is made as, none, or the
/// refusal where it is gone.
pub fn acting_agent_for(deps: Deps<'_>, acting_agent_id: Option<&Value>) -> Outcome<Value> {
    let Some(id) = acting_agent_id else {
        return Ok(json!({ "agent": null }));
    };
    Ok(match deps.find("getAgent", vec![id.clone()])? {
        Some(agent) if !crate::core::unported::is_undefined(&agent) => json!({ "agent": agent }),
        _ => {
            json!({ "problem": "The assistant acting here is no longer one of this installation's agents, so nothing it asked for has been recorded. Nothing has changed." })
        }
    })
}

/// `standInAgentIds(db, itemId)`: the agents that may answer for the person on this item — none
/// unless the item is a trial, else every agent served EO's administrative tools.
pub fn stand_in_agent_ids(store: &Store, item_id: &str) -> Outcome<Vec<String>> {
    let trial = get_item(store, item_id)?
        .and_then(|item| field(&item, "trialAt").cloned())
        .unwrap_or(Value::Null);
    if trial.is_null() {
        return Ok(Vec::new());
    }
    let mut ids: Vec<String> = Vec::new();
    for agent in list_agents(store)? {
        if core_agent_capabilities_rs::port::admin_tools_enabled(agent.clone()).map_err(thrown)? {
            let id = template(field(&agent, "id"));
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    Ok(ids)
}

/// `isStandInReply(comment, standIns)`: a stand-in's comment made in the person's place, which
/// carries EO's note and belongs to no run.
pub fn is_stand_in_reply(comment: &Value, stand_ins: &[String]) -> bool {
    text(comment, "authorType") == Some("agent")
        && text(comment, "authorId").is_some_and(|author| stand_ins.iter().any(|id| id == author))
        && field(comment, "runId") == Some(&Value::Null)
        && text(comment, "kind") != Some("output")
        && text(comment, "body")
            .is_some_and(|body| body.contains(&format!("_{ON_YOUR_BEHALF_TRIAL}:")))
}

/// `withoutOnYourBehalfNote(body)`: the words alone, EO's note cut off.
pub fn without_on_your_behalf_note(body: &str) -> String {
    match body.rfind(&format!("_{ON_YOUR_BEHALF_TRIAL}:")) {
        None => body.to_owned(),
        Some(at) => body[..at]
            .trim_end_matches(eo_js::is_js_whitespace)
            .to_owned(),
    }
}
