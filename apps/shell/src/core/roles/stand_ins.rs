//! The system agent answering in a person's place on a trial item (EO-585), as far as the roles
//! read it: `standInAgentIds`, `isStandInReply` and `withoutOnYourBehalfNote` from
//! `trials/onBehalf.ts`.
//!
//! The rest of `onBehalf.ts` is the trials' (W7c, part 2); these three are what the roles'
//! readers of a thread ask, and they move with them. At the flip the trials' module and this one
//! share one copy.

use serde_json::Value;

use crate::core::store::{Outcome, Store};

use super::reads::{get_item, list_agents};
use super::{field, text, thrown};

/// `ON_YOUR_BEHALF_TRIAL`: the words EO's note on a stand-in's comment starts with.
pub const ON_YOUR_BEHALF_TRIAL: &str = "On your behalf, trial";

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
            let id = super::template(field(&agent, "id"));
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
