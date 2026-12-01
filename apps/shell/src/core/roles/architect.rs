//! The part of `roles/architect.ts` the conversation rooms read without a draft: which agent
//! answers a conversation (`architectAgent`, re-exported as `assistAgent` and `scenarioAgent`),
//! and how many items each step holds, as a card's parenthetical and as a refusal's clause.
//!
//! What a pipeline draft is validated and rendered with (`validateDraft`, `renderDraft` and their
//! helpers) is not here: it reaches the folded registry with the draft's proposed actions laid
//! over it, `validatePipeline` with the catalog as it would be once a turn is accepted, and the
//! configuration commands' judgements, none of which has a port on this side yet.

use serde_json::{Map, Value, json};

use crate::core::store::sql::all;
use crate::core::store::{Outcome, Store};

use super::reads::list_agents;
use super::{SYSTEM_ROLE, field, text};

/// `architectAgent(db)`: the system agent, where one is dispatchable (enabled, not archived).
pub fn architect_agent(store: &Store) -> Outcome<Option<Value>> {
    Ok(list_agents(store)?.into_iter().find(|agent| {
        text(agent, "role") == Some(SYSTEM_ROLE)
            && field(agent, "enabled") == Some(&Value::Bool(true))
            && field(agent, "archivedAt") == Some(&Value::Null)
    }))
}

/// `itemCounts(db)`: the live items each step holds now, archived ones left out.
pub fn item_counts(store: &Store) -> Outcome<Value> {
    store.read(|connection| {
        let mut counts = Map::new();
        for row in all(
            connection,
            "SELECT step_id FROM items WHERE items.archived_at IS NULL",
            &[],
        )? {
            let step = crate::core::store::sql::js(&row[0]);
            let Value::String(step) = step else { continue };
            let held = counts
                .get(&step)
                .and_then(Value::as_u64)
                .unwrap_or_default();
            counts.insert(step, json!(held + 1));
        }
        Ok(Value::Object(counts))
    })
}

/// `holdingPhrase(counts, stepId)`: the count as a clause inside a sentence, zero said in words.
pub fn holding_phrase(counts: &Value, step_id: &str) -> String {
    let count = field(counts, step_id)
        .and_then(Value::as_f64)
        .unwrap_or_default();
    if count == 0.0 {
        return ", holding nothing".to_owned();
    }
    format!(
        ", holding {} ticket{}",
        super::number(count),
        if count == 1.0 { "" } else { "s" }
    )
}
