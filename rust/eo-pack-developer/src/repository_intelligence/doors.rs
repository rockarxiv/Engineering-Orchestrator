//! The indexer's half of a person's press on an index (`repositoryIndexDoors` in
//! `ipc/repositoryIntelligenceCommands.ts`, EO-154): `repositoryIndex.prepare` before the claim
//! the core takes, and `repositoryIndex.finish` once it is held (F1b's split).
//!
//! `prepare` answers here every refusal before the binary is needed — already in flight, no row,
//! no checkout, a checkout gone from disk, the switch off — and a machine upstream publishes
//! nothing for, whose reason is written to the row (`recordUnavailable`) and answered in EO's own
//! words. A press that needs the binary (one cached, or one to download) is Node's whole: its
//! `prepare` is handed on, and its `finish` with it, since the two share what `prepare` built.
//! Either way the press is in flight here from `prepare` until `finish` answers, so a second
//! press is turned away first, as the TypeScript turns it away.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use eo_core::core::store::{Outcome, Store};
use serde_json::{Value, json};

use super::binary::Resolved;
use super::rows;
use super::service::{Service, Target, runtime};
use crate::workspace::dispatch_workspace::all_worktree_configs;
use crate::workspace::state::get_item;
use crate::workspace::worktrees::{default_worktree_root, worktree_path_for};

/// `WHERE_THE_DETAIL_IS`.
const WHERE_THE_DETAIL_IS: &str = "What the indexer said about it is on this index under Advanced.";

/// `CANNOT_RUN`.
fn cannot_run() -> String {
    format!(
        "EO could not run the indexer on this machine, so it could not touch this index. {WHERE_THE_DETAIL_IS}"
    )
}

/// `prepare`'s answer: a refusal or the item to claim, or the press handed to Node.
#[derive(Debug, Clone, PartialEq)]
pub enum Prepared {
    Answer(Value),
    Node,
}

/// The presses in flight, and those of them Node's pack holds.
#[derive(Default)]
struct Presses {
    in_flight: BTreeSet<String>,
    nodes: BTreeSet<String>,
}

thread_local! {
    static PRESSES: RefCell<Presses> = RefCell::new(Presses::default());
}

fn refusal(problem: &str) -> Value {
    json!({ "ok": false, "problem": problem })
}

/// `workspaceFor(db, row, worktreeRoot)`: where the checkout an index describes lives, from the
/// item's key and its repository, or none.
pub fn workspace_path_of(
    store: &Store,
    row: &Value,
    worktree_root: Option<&str>,
) -> Outcome<Option<String>> {
    let Some(item_id) = row["itemId"].as_str() else {
        return Ok(None);
    };
    let Some(item) = get_item(store, item_id)? else {
        return Ok(None);
    };
    let Some((_, config)) = all_worktree_configs(store, worktree_root)?
        .into_iter()
        .find(|(workspace, _)| workspace["id"] == row["workspaceId"])
    else {
        return Ok(None);
    };
    let root = config.worktree_root.unwrap_or_else(default_worktree_root);
    Ok(Some(worktree_path_for(
        item["key"].as_str().unwrap_or_default(),
        &root,
    )))
}

/// `prepare(id, verb)`'s checks, in the TypeScript's order, once the press is marked in flight.
fn checks(store: &Store, root: &Path, worktree_root: Option<&str>, id: &str) -> Outcome<Prepared> {
    let Some(row) = store.read(|connection| rows::get_by_id(connection, id))? else {
        return Ok(Prepared::Answer(refusal(
            "EO has no note of that repository index. It may have been removed since this screen was loaded.",
        )));
    };
    let Some(workspace_path) = workspace_path_of(store, &row, worktree_root)? else {
        return Ok(Prepared::Answer(refusal(
            "EO can no longer find the checkout this index describes, so there is nothing to index.",
        )));
    };
    if !PathBuf::from(&workspace_path).exists() {
        return Ok(Prepared::Answer(refusal(&format!(
            "The checkout at {workspace_path} is no longer on disk, so there is nothing to index."
        ))));
    }
    let Some(resolved) = runtime(store, root)? else {
        return Ok(Prepared::Answer(refusal(
            "Repository intelligence is switched off, so EO is not indexing anything. Turn it on above to use it.",
        )));
    };
    // `ensureInstalled()`: a binary cached, or one to download, is Node's to use or to fetch.
    let reason = match resolved {
        Resolved::Absent {
            reason,
            supported: false,
        } => reason,
        _ => return Ok(Prepared::Node),
    };
    let target = Target {
        workspace_id: row["workspaceId"].as_str().unwrap_or_default().to_owned(),
        item_id: row["itemId"].as_str().map(str::to_owned),
        workspace_path,
    };
    // Its own outcome deliberately unread: the table refuses `ready -> failed`, rightly, and the
    // person is told the true sentence below either way.
    let _ = Service {
        store,
        unavailable: &reason,
    }
    .record_unavailable(&target, &reason)?;
    Ok(Prepared::Answer(refusal(&cannot_run())))
}

/// `doors.prepare(id, verb)`: answered here, or [`Prepared::Node`] for the caller to hand on;
/// once handed on, the caller says how Node answered with [`node_prepared`].
pub fn prepare(
    store: &Store,
    root: &Path,
    worktree_root: Option<&str>,
    id: &str,
) -> Outcome<Prepared> {
    let fresh = PRESSES.with(|presses| presses.borrow_mut().in_flight.insert(id.to_owned()));
    if !fresh {
        return Ok(Prepared::Answer(refusal(
            "EO is already working on that index. It will say what happened when it has finished.",
        )));
    }
    let checked = checks(store, root, worktree_root, id);
    PRESSES.with(|presses| {
        let mut presses = presses.borrow_mut();
        match &checked {
            Ok(Prepared::Node) => {
                presses.nodes.insert(id.to_owned());
            }
            // A refusal (or a throw) ends the press here.
            _ => {
                presses.in_flight.remove(id);
            }
        }
    });
    checked
}

/// What Node's pack answered a press handed to it: a refusal or a throw ends the press, as it
/// ends it there.
pub fn node_prepared(id: &str, answered: &Result<Value, String>) {
    let held = matches!(answered, Ok(answer) if answer["ok"] == true);
    if !held {
        PRESSES.with(|presses| {
            let mut presses = presses.borrow_mut();
            presses.nodes.remove(id);
            presses.in_flight.remove(id);
        });
    }
}

/// `doors.finish(id, verb, refused)`: `None` where Node's pack holds the press (the caller hands
/// the call on); otherwise the claim's refusal answered, or a press finished without being
/// prepared, which throws. The press is no longer in flight once this answers.
pub fn finish(id: &str, refused: Option<&str>) -> Option<Result<Value, String>> {
    let node = PRESSES.with(|presses| {
        let mut presses = presses.borrow_mut();
        presses.in_flight.remove(id);
        presses.nodes.remove(id)
    });
    if node {
        return None;
    }
    Some(match refused {
        Some(problem) => Ok(json!({ "ok": false, "index": null, "problem": problem })),
        None => Err(format!(
            "repository index {id} was finished without being prepared"
        )),
    })
}
