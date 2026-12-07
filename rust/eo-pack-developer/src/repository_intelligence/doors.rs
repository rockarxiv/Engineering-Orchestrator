//! The indexer's half of a person's press on an index (`repositoryIndexDoors` in
//! `ipc/repositoryIntelligenceCommands.ts`, EO-154): `repositoryIndex.prepare` before the claim
//! the core takes, and `repositoryIndex.finish` once it is held (F1b's split).
//!
//! `prepare` answers here every refusal before the binary is needed — already in flight, no row,
//! no checkout, a checkout gone from disk, the switch off — and a machine upstream publishes
//! nothing for, whose reason is written to the row (`recordUnavailable`) and answered in EO's own
//! words. With the binary in EO's cache the press is held here (rust/W8.md P3b): `prepare`
//! answers the item to claim, and `finish` does the work — a build, a sync, or a rebuild after
//! writing down an interruption — and answers the row as it then stands. A press whose binary
//! is not in the cache yet fetches it first ([`fetch_and_hold`], rust/W8.md LF-1), and where it
//! cannot be fetched writes the reason onto the row and answers in EO's words, as a machine
//! upstream publishes nothing for does. The press is in flight here from `prepare` until
//! `finish` answers, so a second press is turned away first, as the TypeScript turns it away.
//! [`Prepared::Node`] and [`Finished::Node`] remain for a press Node's pack was handed, which
//! nothing hands it any longer.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use eo_core::core::store::{Outcome, Store};
use serde_json::{Value, json};

use super::binary::{self, Resolved};
use super::codewiki::Provider;
use super::rows;
use super::rows::Patch;
use super::service::{Indexer, Service, Target, runtime};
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

/// `FAILED[verb]`: EO's own sentence for a press that did not work, whatever the indexer said.
fn failed(verb: &str) -> String {
    let did = match verb {
        "build" => "build",
        "update" => "update",
        _ => "rebuild",
    };
    format!("EO could not {did} the index for this checkout. {WHERE_THE_DETAIL_IS}")
}

/// `prepare`'s answer: a refusal or the item to claim, the binary to fetch before the press is
/// held ([`fetch_and_hold`]), or the press handed to Node.
#[derive(Debug, Clone, PartialEq)]
pub enum Prepared {
    Answer(Value),
    Fetch(Fetching),
    Node,
}

/// What a press whose binary is still to be fetched was prepared with.
#[derive(Debug, Clone, PartialEq)]
pub struct Fetching {
    pub target: Target,
    /// The row's item, which the press answers for the core to claim.
    pub item_id: Value,
}

/// What `prepare` built for a press held here: the binary EO's cache holds, and the checkout.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub executable: Resolved,
    pub target: Target,
}

/// `finish`'s answer: the press is Node's, or answered at once, or held here with its work
/// still to do ([`work`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Finished {
    Node,
    Answer(Result<Value, String>),
    Held(Held),
}

/// The presses in flight, those of them Node's pack holds, and what the ones held here were
/// prepared with.
#[derive(Default)]
struct Presses {
    in_flight: BTreeSet<String>,
    nodes: BTreeSet<String>,
    held: BTreeMap<String, Held>,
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
    let target = Target {
        workspace_id: row["workspaceId"].as_str().unwrap_or_default().to_owned(),
        item_id: row["itemId"].as_str().map(str::to_owned),
        workspace_path,
    };
    // `ensureInstalled()`: a binary to download is fetched before the press is held.
    let reason = match resolved {
        Resolved::Absent {
            reason,
            supported: false,
        } => reason,
        Resolved::Absent { .. } => {
            return Ok(Prepared::Fetch(Fetching {
                target,
                item_id: row["itemId"].clone(),
            }));
        }
        // Cached: nothing to fetch, and what an earlier pin left behind is reclaimed. The claim
        // comes last, and is the caller's: the item is answered rather than claimed here.
        executable @ Resolved::Cached(_) => {
            binary::prune_superseded_installs(root);
            PRESSES.with(|presses| {
                presses
                    .borrow_mut()
                    .held
                    .insert(id.to_owned(), Held { executable, target });
            });
            return Ok(Prepared::Answer(
                json!({ "ok": true, "itemId": row["itemId"] }),
            ));
        }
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
            // In flight while the binary is fetched, then held or ended by `fetch_and_hold`.
            Ok(Prepared::Fetch(_)) => {}
            // Held here, in flight until its `finish`.
            Ok(Prepared::Answer(_)) if presses.held.contains_key(id) => {}
            // A refusal (or a throw) ends the press here.
            _ => {
                presses.in_flight.remove(id);
            }
        }
    });
    checked
}

/// `ensureInstalled()` for a press whose binary is not in EO's cache: fetched, and the press held
/// here with the item to claim answered; or the reason written onto the row, the press ended,
/// and `CANNOT_RUN` answered, as for a machine upstream publishes nothing for.
pub async fn fetch_and_hold(
    store: &Store,
    root: &Path,
    id: &str,
    fetching: Fetching,
) -> Result<Value, String> {
    let fetched = super::install::ensure_installed(root, None, &|_| {}).await;
    let end = || {
        PRESSES.with(|presses| {
            presses.borrow_mut().in_flight.remove(id);
        });
    };
    match fetched {
        Ok(executable) => {
            PRESSES.with(|presses| {
                presses.borrow_mut().held.insert(
                    id.to_owned(),
                    Held {
                        executable,
                        target: fetching.target,
                    },
                );
            });
            Ok(json!({ "ok": true, "itemId": fetching.item_id }))
        }
        Err(reason) => {
            end();
            // Its own outcome is not checked: `ready -> failed` is refused, and rightly
            // (`repositoryIntelligenceCommands.ts`, `prepare`).
            let _ = Service {
                store,
                unavailable: &reason,
            }
            .record_unavailable(&fetching.target, &reason)
            .map_err(|thrown| thrown.0)?;
            Ok(refusal(&cannot_run()))
        }
    }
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

/// `doors.finish(id, verb, refused)`, as far as it answers without working: [`Finished::Node`]
/// where Node's pack holds the press (the caller hands the call on); the claim's refusal
/// answered, or a press finished without being prepared, which throws; or the press held here
/// and its claim taken, whose work is [`work`]'s. The press is no longer in flight once this
/// answers, except where it is still to be worked.
pub fn finish(id: &str, refused: Option<&str>) -> Finished {
    let (node, held) = PRESSES.with(|presses| {
        let mut presses = presses.borrow_mut();
        let held = presses.held.remove(id);
        if refused.is_some() || held.is_none() {
            presses.in_flight.remove(id);
        }
        (presses.nodes.remove(id), held)
    });
    if node {
        return Finished::Node;
    }
    match (refused, held) {
        (Some(problem), _) => Finished::Answer(Ok(
            json!({ "ok": false, "index": null, "problem": problem }),
        )),
        (None, Some(held)) => Finished::Held(held),
        (None, None) => Finished::Answer(Err(format!(
            "repository index {id} was finished without being prepared"
        ))),
    }
}

/// Ends a press when its work does, however that is: answered, thrown, or dropped part-way.
struct InFlight<'a>(&'a str);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        PRESSES.with(|presses| {
            presses.borrow_mut().in_flight.remove(self.0);
        });
    }
}

/// The work of a press held here, once its claim is held (`workOf(db, verb, id)` and the
/// command's `finish`): a build, a sync, or — an interruption written down first, so a row no
/// button could otherwise move is moved — a rebuild; then the row as it now stands, with EO's
/// own sentence where it did not work. What the service throws is thrown.
pub async fn work(
    store: &Store,
    worktree_root: Option<&str>,
    held: Held,
    id: &str,
    verb: &str,
) -> Result<Value, String> {
    let _in_flight = InFlight(id);
    let now = || store.now();
    let indexer = Indexer {
        store,
        provider: Provider {
            executable: held.executable,
            signal: None,
            now: &now,
        },
    };
    let target = &held.target;
    let outcome = match verb {
        "build" => indexer.ensure_indexed(target).await,
        "update" => indexer.sync(target).await,
        _ => {
            let row = store
                .read(|connection| rows::get_by_id(connection, id))
                .map_err(|thrown| thrown.0)?;
            let interrupted = row
                .as_ref()
                .is_some_and(|row| row["status"] == "indexing" || row["status"] == "updating");
            if interrupted {
                let patch = Patch {
                    error_message: Some(json!(
                        "EO was interrupted while it was working on this index, so it never finished."
                    )),
                    ..Patch::default()
                };
                // Its own outcome unread, as the TypeScript leaves it: the rebuild says what
                // became of the index.
                let _ = indexer
                    .set_status(target, "failed", &patch)
                    .map_err(|thrown| thrown.0)?;
            }
            indexer.rebuild(target).await
        }
    }
    .map_err(|thrown| thrown.0)?;
    // Re-read rather than answered from the outcome, so a refusal answers with the row as it
    // now stands: the service has already written `failed` and the reason onto it.
    let view = super::channels::index_view(store, id, worktree_root).map_err(|thrown| thrown.0)?;
    Ok(json!({
        "ok": outcome.is_ok(),
        "index": view,
        // EO's sentence and deliberately not the outcome's reason, which the row keeps.
        "problem": if outcome.is_ok() { Value::Null } else { json!(failed(verb)) },
    }))
}
