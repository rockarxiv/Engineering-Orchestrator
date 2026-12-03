//! A refine run's plan in the thread (`roles/proposal.ts`, KAN-19): the proposal a person
//! approves, which comment is one, and the newest of them. An answer that holds no readable plan,
//! or a plan that cannot be approved, is a rejection that says why and mentions the person
//! (invariant 8), never silence.
//!
//! Whether the run's role leaves the pack's meaning of `refine` in force (`packMeaningInForce`,
//! EO-422) is the folded registry's answer, held in the backend's memory: it is asked through
//! [`MeaningInForce`], which the recording answers from a table.

use serde_json::{Value, json};

use crate::core::store::{Outcome, Store, comments, runs};

use super::reads::{get_item, list_agents};
use super::refine::build_proposal;
use super::{agent_author, field, template, text, thrown};

/// `PROPOSAL_KIND`: a proposal is a decision for a person to make.
pub const PROPOSAL_KIND: &str = "decision";

/// `packMeaningInForce(db, item, role, action)`: whether the pack's meaning of `action` holds for
/// the role on this item.
pub type MeaningInForce<'a> = &'a dyn Fn(&Value, Option<&str>, &str) -> Outcome<bool>;

/// `isProposal(db, comment)`: a decision a refine run posted, where the pack's meaning of
/// `refine` held for its role (an item or agent that is gone counts as holding it).
pub fn is_proposal(store: &Store, meaning: MeaningInForce<'_>, comment: &Value) -> Outcome<bool> {
    if text(comment, "kind") != Some(PROPOSAL_KIND) {
        return Ok(false);
    }
    let Some(run_id) = text(comment, "runId") else {
        return Ok(false);
    };
    let Some(run) = runs::get_run(store, run_id)? else {
        return Ok(false);
    };
    if text(&run, "action") != Some("refine") {
        return Ok(false);
    }
    let item = get_item(store, &template(field(&run, "itemId")))?;
    let agent = match text(&run, "agentId") {
        None => None,
        Some(agent_id) => list_agents(store)?
            .into_iter()
            .find(|agent| text(agent, "id") == Some(agent_id)),
    };
    match (item, agent) {
        (Some(item), Some(agent)) => meaning(&item, text(&agent, "role"), "refine"),
        _ => Ok(true),
    }
}

/// `latestProposal(db, featureId)`: the newest proposal on the item, ties to the larger id.
pub fn latest_proposal(
    store: &Store,
    meaning: MeaningInForce<'_>,
    feature_id: &str,
) -> Outcome<Option<Value>> {
    let mut newest: Option<Value> = None;
    for comment in comments::list_comments_for_item(store, feature_id)? {
        if !is_proposal(store, meaning, &comment)? {
            continue;
        }
        let later = match &newest {
            None => true,
            Some(held) => {
                let (at, held_at) = (
                    field(&comment, "createdAt")
                        .and_then(Value::as_f64)
                        .unwrap_or(f64::NAN),
                    field(held, "createdAt")
                        .and_then(Value::as_f64)
                        .unwrap_or(f64::NAN),
                );
                at > held_at
                    || (at == held_at
                        && crate::ported::js::utf16_cmp(
                            text(&comment, "id").unwrap_or_default(),
                            text(held, "id").unwrap_or_default(),
                        ) == std::cmp::Ordering::Greater)
            }
        };
        if later {
            newest = Some(comment);
        }
    }
    Ok(newest)
}

/// `childEntries(value)`: how many children the answer claims, readable or not.
fn child_entries(value: &Value) -> usize {
    let Some(bag) = value.as_object() else {
        return 0;
    };
    let entries = bag
        .get("children")
        .filter(|entries| !entries.is_null())
        .or_else(|| bag.get("stories"));
    entries.and_then(Value::as_array).map_or(0, Vec::len)
}

/// `postRefineProposal(db, feature, agentId, runId, parsedResult)`.
pub fn post_refine_proposal(
    store: &Store,
    feature: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Outcome<()> {
    let children =
        core_schemas_refine_rs::port::refine_children(parsed_result.clone()).map_err(thrown)?;
    let claimed = child_entries(parsed_result);
    let post = |kind: &str, body: String| -> Outcome<()> {
        comments::post_comment(
            store,
            &json!({
                "itemId": field(feature, "id").cloned().unwrap_or(Value::Null),
                "runId": run_id,
                "author": agent_author(agent_id),
                "kind": kind,
                "mentions": [{ "type": "human" }],
                "body": body,
            }),
        )?;
        Ok(())
    };
    if children.len() < claimed || children.is_empty() {
        let what = if claimed == 0 {
            "a plan".to_owned()
        } else {
            format!("{} of the {claimed} tickets", claimed - children.len())
        };
        return post(
            "rejection",
            format!(
                "EO could not read {what} out of this decomposition, so there is nothing to approve. \
                 Ask for the plan again — and if it keeps happening, one of this project's item types redefines a field a plan carries (`depends_on`, `touches`, `repository`) as something EO reads differently."
            ),
        );
    }
    let project = field(feature, "projectId").cloned().unwrap_or(Value::Null);
    match build_proposal(store, &project, &children)? {
        Err(reason) => post("rejection", reason),
        Ok(body) => post(PROPOSAL_KIND, body),
    }
}
