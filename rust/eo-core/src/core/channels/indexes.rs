//! `repositoryIntelligence:initializeRepositoryIndex`, `…:syncRepositoryIndex` and
//! `…:rebuildRepositoryIndex` (`ipc/repositoryIntelligenceCommands.ts`, EO-154): a person
//! building, refreshing or rebuilding an index of an item's checkout, under the item's claim.
//!
//! The indexer is the developer pack's and stays in the backend until W8, so a press is split at
//! the claim (`RepositoryIndexDoors`): what comes before it — the press marked in flight, the row,
//! the checkout, the switch and the binary, every refusal in that order — and the work once the
//! claim is held are asked of the backend over the link's `call pack.repositoryIndex.*`
//! (`shell/coreLoop.ts`'s `repositoryIndexAnswers`). The claim is the core's: the item lock is the
//! running supervisor's, so it is taken here, held across the work and given back when the work
//! answers. Upkeep (Index, Refresh) waits for whoever holds it; Rebuild, the recovery path, stops
//! what holds it as `superseded`, says so on the item, and polls the claim until it is let go.

use serde_json::{Value, json};

use super::commands::{field, text};
use super::live::Release;
use super::removals::Removal;
use crate::core::store::{Outcome, Thrown, comments, runs};
use crate::core::supervisor::seams::LocalFuture;

/// `STOP_TIMEOUT_MS` and `STOP_POLL_MS`: how long to wait for a cancelled run to let go of a
/// checkout, and how often to look.
const STOP_TIMEOUT_MS: i64 = 10_000;
const STOP_POLL_MS: u64 = 50;

/// The operation a channel is, as the backend's doors name it (`RepositoryIndexVerb`).
pub fn verb_of(channel: &str) -> Option<&'static str> {
    match channel {
        "repositoryIntelligence:initializeRepositoryIndex" => Some("build"),
        "repositoryIntelligence:syncRepositoryIndex" => Some("update"),
        "repositoryIntelligence:rebuildRepositoryIndex" => Some("rebuild"),
        _ => None,
    }
}

/// `refuse(problem)`.
fn refuse(problem: &str) -> Value {
    json!({ "ok": false, "index": null, "problem": problem })
}

/// `act(db, ctx, payload, verb)`: prepared, claimed, worked, released.
pub fn act(removal: Removal, id: String, verb: &'static str) -> LocalFuture<Outcome<Value>> {
    Box::pin(async move {
        let ready = removal
            .ask_of(
                "repositoryIndex",
                "prepare",
                json!({ "id": id, "verb": verb }),
            )
            .await?;
        if field(&ready, "ok") != &Value::Bool(true) {
            return Ok(refuse(&text(field(&ready, "problem"))));
        }
        let mut release: Option<Release> = None;
        let mut refused = Value::Null;
        if let Value::String(item_id) = field(&ready, "itemId") {
            // Rebuild stops what holds the checkout; Index and Refresh wait for it.
            match claim_item(&removal, item_id, verb == "rebuild").await {
                Ok(Ok(hold)) => release = Some(hold),
                Ok(Err(problem)) => refused = Value::String(problem),
                Err(Thrown(error)) => {
                    let _ = removal
                        .ask_of(
                            "repositoryIndex",
                            "finish",
                            json!({ "id": id, "verb": verb, "refused": error }),
                        )
                        .await;
                    return Err(Thrown(error));
                }
            }
        }
        let finished = removal
            .ask_of(
                "repositoryIndex",
                "finish",
                json!({ "id": id, "verb": verb, "refused": refused }),
            )
            .await;
        // The claim goes back whatever happened, including a throw: an item held by a press that
        // failed is an item nothing can dispatch against again.
        if let Some(release) = release {
            release();
        }
        finished
    })
}

/// The runs in flight on the item (`listActiveRuns(db).filter(itemId)`), by id.
fn working(removal: &Removal, item_id: &str) -> Outcome<Vec<String>> {
    let active = runs::list_active_runs(&removal.store)?;
    Ok(active
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|run| field(run, "itemId") == &Value::String(item_id.to_owned()))
        .map(|run| text(field(run, "id")))
        .collect())
}

/// `claimItem(db, ctx, itemId, holders)`: the claim, or the sentence a press is refused with.
///
/// The lock, not the run rows, is what "something is working here" means: a queued run holds no
/// claim, so the item is free and the press goes ahead at once, and because the press now holds
/// the claim the queued run cannot be dispatched underneath it. When the claim is taken, upkeep
/// waits; Rebuild asks whoever has it to stop (`superseded`: a rebuild is maintenance, and the
/// item carries on the moment it is done), says so on the item where something was stopped
/// (invariant 8), and polls the claim, asking again on every poll so that a dispatch which had
/// claimed the item but not yet registered its controller is reached. A timeout deletes nothing.
async fn claim_item(
    removal: &Removal,
    item_id: &str,
    stop: bool,
) -> Outcome<Result<Release, String>> {
    let supervisor = &removal.supervisor;
    if let Some(hold) = supervisor.claim_item(item_id) {
        return Ok(Ok(hold));
    }
    if !stop {
        return Ok(Err("A run is working in that checkout. EO will not touch its index until the run has finished.".into()));
    }
    let holding = working(removal, item_id)?;
    for run_id in &holding {
        supervisor.cancel_run(run_id, Some("superseded"));
    }
    if !holding.is_empty() {
        let body = if holding.len() == 1 {
            "This run was stopped because somebody asked EO to rebuild this checkout's repository index. Rebuilding deletes the index while it is being read, so whatever was holding it had to let go first.".to_owned()
        } else {
            format!(
                "{} runs were stopped because somebody asked EO to rebuild this checkout's repository index. Rebuilding deletes the index while it is being read, so whatever was holding it had to let go first.",
                holding.len()
            )
        };
        comments::post_comment(
            &removal.store,
            &json!({ "itemId": item_id, "author": { "type": "engine" }, "kind": "note", "body": body }),
        )?;
    }
    let deadline = removal.store.now() + STOP_TIMEOUT_MS;
    while removal.store.now() < deadline {
        supervisor.sleep(STOP_POLL_MS).await;
        if let Some(hold) = supervisor.claim_item(item_id) {
            return Ok(Ok(hold));
        }
        for run_id in working(removal, item_id)? {
            supervisor.cancel_run(&run_id, Some("superseded"));
        }
    }
    Ok(Err("EO asked the run working in that checkout to stop and it has not yet. Nothing was deleted. Try again in a moment.".into()))
}
