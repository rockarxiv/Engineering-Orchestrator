//! What the developer pack leaves in an item's thread for a run it means something by
//! (rust/W8.md P5): `posters.ts`' table of the posters an action override may name (KAN-163),
//! and `forge/commentPlans.ts`' two posters for the plan answering other accounts' pull request
//! comments and its review (EO-760). The roles' own posters (`postImplementHandoff`,
//! `postReviewFeedback`, …) are the core's ports (`eo_core::core::roles`), called from the wiring.

use eo_core::core::roles::{posters, proposal};
use eo_core::core::store::Store;
use serde_json::{Value, json};

use crate::answering::{post_comment, thrown};
use crate::wiring::outputs;

/// `createPosters(db)[name](item, agentId, runId, parsedResult)`: what the poster an override
/// names posts. `false` for a name this pack does not register, which is another pack's to post
/// (`posters.get(override.poster)?.(…)`).
pub fn post_named(
    store: &Store,
    name: &str,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Result<bool, String> {
    match name {
        // REFINE_PROPOSAL_POSTER
        "refine_proposal" => {
            proposal::post_refine_proposal(store, item, agent_id, run_id, parsed_result)
                .map_err(thrown)?;
        }
        // CLARIFICATION_NOTE_POSTER
        "clarification_note" => {
            posters::post_clarification_note(store, item, agent_id, run_id, parsed_result)
                .map_err(thrown)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `renderPlan(plan)`: the plan's summary, then each comment's proposed change and reply.
pub fn render_plan(plan: &Value) -> String {
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_owned();
    let mut parts = vec![text(plan, "summary")];
    for entry in plan["comments"].as_array().into_iter().flatten() {
        let change = entry["change"]
            .as_str()
            .unwrap_or("None — no change is proposed.");
        parts.push(
            [
                format!("### `{}`", text(entry, "comment_id")),
                String::new(),
                format!("**Change:** {change}"),
                String::new(),
                format!("**Reply:** {}", text(entry, "reply")),
            ]
            .join("\n"),
        );
    }
    parts.join("\n\n")
}

/// `postCommentPlan(db, item, agentId, runId, parsedResult)`: the plan, as a note, before anyone
/// has approved it. Nothing where the answer fails its schema.
pub fn post_comment_plan(
    store: &Store,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Result<(), String> {
    let Some(plan) = outputs::plan_comment_response(parsed_result) else {
        return Ok(());
    };
    let empty = plan["comments"].as_array().is_none_or(Vec::is_empty);
    let body = if empty {
        format!(
            "**Plan for the pull request comments.** {}\n\nNo comment was awaiting a plan.",
            plan["summary"].as_str().unwrap_or_default()
        )
    } else {
        format!(
            "**Plan for the pull request comments.** Nothing has been changed; this is what would be, once a person approves it.\n\n{}",
            render_plan(&plan)
        )
    };
    post_comment(
        store,
        &json!({
            "itemId": item["id"],
            "runId": run_id,
            "author": { "type": "agent", "agentId": agent_id },
            "kind": "note",
            "body": body,
        }),
    )
}

/// `postPlanReview(db, item, agentId, runId, parsedResult)`: the plan reviewer's verdict, as an
/// approval, a rejection or a note. Nothing where the answer fails its schema.
pub fn post_plan_review(
    store: &Store,
    item: &Value,
    agent_id: &str,
    run_id: &str,
    parsed_result: &Value,
) -> Result<(), String> {
    let Some(review) = outputs::review_plan(parsed_result) else {
        return Ok(());
    };
    let verdict = review["verdict"].as_str().unwrap_or_default();
    let (head, kind) = match verdict {
        "approve" => ("Plan approved.", "approval"),
        "reject" => ("Changes to the plan requested.", "rejection"),
        _ => ("The plan needs a person's decision.", "note"),
    };
    let issues = if verdict == "reject" {
        format!(
            "\n\n**Blocking issues:**\n{}",
            review["blocking_issues"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|issue| format!("- {}", issue.as_str().unwrap_or_default()))
                .collect::<Vec<_>>()
                .join("\n")
        )
    } else {
        String::new()
    };
    post_comment(
        store,
        &json!({
            "itemId": item["id"],
            "runId": run_id,
            "author": { "type": "agent", "agentId": agent_id },
            "kind": kind,
            "body": format!("{head}\n\n{}{issues}", review["feedback"].as_str().unwrap_or_default()),
        }),
    )
}
