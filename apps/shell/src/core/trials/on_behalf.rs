//! What the assistant did in the person's place while testing a draft (EO-585), as
//! `trials/onBehalf.ts` says it: the note under it, and the acting agent a stand-in's write names.

use serde_json::{Value, json};

use crate::core::memory::js::get;
use crate::core::store::Outcome;
use crate::core::unported::Deps;

/// `ON_YOUR_BEHALF_TRIAL`.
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
