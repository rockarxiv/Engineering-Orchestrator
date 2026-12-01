//! The guard an item's content change meets (`roles/itemGuards.ts`): what makes an item
//! untouchable for the change asked, as the sentence the asker is told (invariant 8: a refusal is
//! said, never a silent no-op).

use serde_json::Value;

use crate::core::store::{Outcome, Store, runs};

use super::reads::step_for_item;
use super::{field, template, text};

/// `REVIEW_ACTION`.
// recorded-literal: the constant REVIEW_ACTION from @eo/core
pub const REVIEW_ACTION: &str = "review";

/// `refuseIfUntouchable(db, item, change)`: why `change` (`"content"`, `"priority"` or
/// `"missing-criteria"`) may not be made to the item now, or `None` where it may. An archived or
/// finished item refuses everything; one being worked on, or in review (unless the change only
/// supplies the criteria the review needs), refuses its content.
pub fn refuse_if_untouchable(store: &Store, item: &Value, change: &str) -> Outcome<Option<String>> {
    let state = step_for_item(store, item)?;
    let key = template(field(item, "key"));
    if field(item, "archivedAt").is_none_or(|archived| !archived.is_null()) {
        return Ok(Some(format!(
            "{key} has been archived. Restore it first, or propose new work instead."
        )));
    }
    if state
        .as_ref()
        .and_then(|step| field(step, "isTerminal"))
        .is_some_and(crate::ported::js::truthy)
    {
        return Ok(Some(format!(
            "{key} is finished. Propose a follow-up ticket rather than changing what shipped."
        )));
    }
    if change == "priority" {
        return Ok(None);
    }
    if runs::active_run_for_item(store, text(item, "id").unwrap_or_default())?.is_some() {
        return Ok(Some(format!(
            "{key} is being worked on right now, so its content cannot change under the agent holding it. Propose a follow-up, or try again once the run has finished."
        )));
    }
    if state.as_ref().and_then(|step| text(step, "entryAction")) == Some(REVIEW_ACTION)
        && change != "missing-criteria"
    {
        return Ok(Some(format!(
            "{key} is in review. Changing what it asks for now would invalidate the review — propose a follow-up ticket instead."
        )));
    }
    Ok(None)
}
