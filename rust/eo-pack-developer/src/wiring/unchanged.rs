//! `unchangedSinceApproval.ts`: skipping Review when a To Do run left the approved commit as it
//! was (EO-930). Both commits are EO's own reading of the repository, recorded as `branch_head`
//! run events by the git kind (`workspace/branchHead.ts`); this reads them back, and where the
//! target is is a row in the graph (invariant 7).

use eo_core::core::repo::versions::graph_for_item;
use eo_core::core::store::Store;
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::answering::{last_per_run, post_comment, read, run_event_payloads, runs_of, text};

/// `UNCHANGED_SINCE_APPROVAL_RESULT`.
pub const UNCHANGED_SINCE_APPROVAL_RESULT: &str = "unchanged_since_approval";

/// `BRANCH_HEAD_EVENT`.
const BRANCH_HEAD_EVENT: &str = "branch_head";

/// `REVIEW_VERDICT_EVENT`.
const REVIEW_VERDICT_EVENT: &str = "review_verdict";

/// `BranchHeadEvent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchHead {
    pub commit: String,
    pub branch: String,
}

/// `asBranchHead(payload)`.
fn as_branch_head(payload: &Value) -> Option<BranchHead> {
    let commit = payload
        .get("commit")?
        .as_str()
        .filter(|commit| !commit.is_empty())?;
    let branch = payload.get("branch")?.as_str()?;
    Some(BranchHead {
        commit: commit.to_owned(),
        branch: branch.to_owned(),
    })
}

/// `branchHeadsOfRuns(db, [runId]).get(runId)`: the newest payload the run recorded, where it
/// reads as a branch head.
fn branch_head_of(connection: &Connection, run_id: &str) -> Result<Option<BranchHead>, String> {
    let rows = run_event_payloads(connection, &[run_id], BRANCH_HEAD_EVENT, "seq ASC")?;
    Ok(last_per_run(rows)
        .into_iter()
        .find(|(id, _)| id == run_id)
        .and_then(|(_, payload)| as_branch_head(&payload)))
}

/// `asReviewVerdict(payload)`, as far as the readers here read it: the verdict, the criteria the
/// item declared and how many the review found met.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewVerdict {
    pub verdict: String,
    pub declared_criteria: f64,
    pub met: f64,
}

fn as_review_verdict(payload: &Value) -> Option<ReviewVerdict> {
    let row = payload.as_object()?;
    let verdict = row.get("verdict")?.as_str()?;
    if !matches!(verdict, "approve" | "reject" | "needs_user_input") {
        return None;
    }
    let number = |key: &str| row.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    Some(ReviewVerdict {
        verdict: verdict.to_owned(),
        declared_criteria: number("declaredCriteria"),
        met: number("met"),
    })
}

/// `reviewVerdictsOfRuns(db, runIds)`: each run's newest verdict that reads as one, by `ts`
/// then `seq`.
pub fn review_verdicts_of_runs(
    connection: &Connection,
    run_ids: &[&str],
) -> Result<Vec<(String, ReviewVerdict)>, String> {
    let rows = run_event_payloads(connection, run_ids, REVIEW_VERDICT_EVENT, "ts ASC, seq ASC")?;
    let mut verdicts: Vec<(String, ReviewVerdict)> = Vec::new();
    for (run_id, payload) in rows {
        let Some(verdict) = as_review_verdict(&payload) else {
            continue;
        };
        match verdicts.iter_mut().find(|(held, _)| *held == run_id) {
            Some((_, kept)) => *kept = verdict,
            None => verdicts.push((run_id, verdict)),
        }
    }
    Ok(verdicts)
}

/// `Approval`: the item's most recent approval and the commit it was of.
pub struct Approval {
    pub run: Value,
    pub head: BranchHead,
}

/// `latestApproval(db, itemId, before)`.
fn latest_approval(
    connection: &Connection,
    item_id: &str,
    before: &str,
) -> Result<Option<Approval>, String> {
    let reviews: Vec<Value> = runs_of(connection, item_id)?
        .into_iter()
        .filter(|run| {
            text(run, "action") == Some("review") && text(run, "id").is_some_and(|id| id < before)
        })
        .collect();
    if reviews.is_empty() {
        return Ok(None);
    }
    let ids: Vec<&str> = reviews.iter().filter_map(|run| text(run, "id")).collect();
    let verdicts = review_verdicts_of_runs(connection, &ids)?;
    let approval = reviews.iter().rev().find(|run| {
        verdicts.iter().any(|(id, verdict)| {
            Some(id.as_str()) == text(run, "id") && verdict.verdict == "approve"
        })
    });
    let Some(approval) = approval else {
        return Ok(None);
    };
    let head = branch_head_of(connection, text(approval, "id").unwrap_or_default())?;
    Ok(head.map(|head| Approval {
        run: approval.clone(),
        head,
    }))
}

/// `ImplementOutcome`.
pub struct ImplementOutcome {
    pub result: String,
    pub head: Option<BranchHead>,
    pub approval: Option<Approval>,
}

/// `implementOutcome(db, item, run, stepId)`.
pub fn implement_outcome(
    connection: &Connection,
    item: &Value,
    run: Option<&Value>,
    step_id: &str,
) -> Result<ImplementOutcome, String> {
    let Some(run) = run else {
        return Ok(ImplementOutcome {
            result: "done".to_owned(),
            head: None,
            approval: None,
        });
    };
    let run_id = text(run, "id").unwrap_or_default();
    let head = branch_head_of(connection, run_id)?;
    let approval = match &head {
        None => None,
        Some(_) => latest_approval(connection, text(item, "id").unwrap_or_default(), run_id)?,
    };
    // `resultUnlessUnchangedSinceApproval` (`@eo/engine`'s routing).
    let unchanged = match (&head, &approval) {
        (Some(head), Some(approval)) if head.commit == approval.head.commit => {
            let graph = graph_for_item(connection, item).map_err(|error| error.to_string())?;
            graph["routes"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|route| {
                    text(route, "fromStepId") == Some(step_id)
                        && text(route, "resultKey") == Some(UNCHANGED_SINCE_APPROVAL_RESULT)
                })
        }
        _ => false,
    };
    Ok(ImplementOutcome {
        result: if unchanged {
            UNCHANGED_SINCE_APPROVAL_RESULT
        } else {
            "done"
        }
        .to_owned(),
        head,
        approval,
    })
}

/// `routedImplementRun(db, item, stepId)`: the item's newest `implement` run, where it was
/// dispatched from that step.
pub fn routed_implement_run(
    connection: &Connection,
    item_id: &str,
    step_id: &str,
) -> Result<Option<Value>, String> {
    let newest = runs_of(connection, item_id)?
        .into_iter()
        .rev()
        .find(|run| text(run, "action") == Some("implement"));
    Ok(newest.filter(|run| text(run, "stepId") == Some(step_id)))
}

/// `postReviewSkippedNote(db, item, runId)`: says in the thread that the step that approved the
/// commit was skipped, and why, where the run is about to be routed past it.
pub fn post_review_skipped_note(store: &Store, item: &Value, run_id: &str) -> Result<(), String> {
    let Some(step_id) = text(item, "stepId") else {
        return Ok(());
    };
    let item_id = text(item, "id").unwrap_or_default();
    let note = read(store, |connection| {
        let Some(run) = routed_implement_run(connection, item_id, step_id)? else {
            return Ok(None);
        };
        if text(&run, "id") != Some(run_id) {
            return Ok(None);
        }
        let outcome = implement_outcome(connection, item, Some(&run), step_id)?;
        let (Some(head), Some(approval)) = (outcome.head, outcome.approval) else {
            return Ok(None);
        };
        if outcome.result != UNCHANGED_SINCE_APPROVAL_RESULT {
            return Ok(None);
        }
        let reviewed = match text(&approval.run, "stepId") {
            None => None,
            Some(id) => eo_core::core::repo::pipelines::get_step(connection, id)
                .map_err(|error| error.to_string())?
                .and_then(|step| step["name"].as_str().map(str::to_owned)),
        }
        .unwrap_or_else(|| "Review".to_owned());
        // `slice(0, 12)`: a commit id is hex, one unit a character.
        let commit: String = head.commit.chars().take(12).collect();
        Ok(Some(format!(
            "{reviewed} was skipped because the approved commit was unchanged: after this run `{}` is still on {commit}, \
the commit {reviewed} approved in its most recent approval, so reviewing it again would prove nothing. \
EO read both commits from git, not from what the agent reported. Any change to the branch goes through {reviewed} as usual.",
            head.branch
        )))
    })?;
    let Some(body) = note else {
        return Ok(());
    };
    post_comment(
        store,
        &json!({
            "itemId": item_id,
            "runId": run_id,
            "author": { "type": "engine" },
            "kind": "note",
            "body": body,
        }),
    )
}
