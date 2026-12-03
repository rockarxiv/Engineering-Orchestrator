//! `workspace/gitKind.ts`'s checkouts (EO-295, rust/W8.md P1a): `prepare`, `attach` and the
//! attachment table its `syncIndexAtHandover` reads, `release`, the stale sweep, the reference
//! checkout and `capacityKeyOf`, answered here for the core's `kinds.*` calls.
//!
//! What a run claims is checked here too (P1b): `verify` and `artifacts` (`verifiers.rs`), for a
//! call whose action the core could say the pack's meaning of (`kinds_call` hands any other to
//! Node whole). What a sandboxed agent may write is worked out here (`sandbox_writable`); what a
//! checkout lends besides — the repository index's query server and the sentence when there is
//! none — and the sync at handover are P3a's `repository_intelligence` where no binary is cached;
//! where one is, they are Node's still (P3b), asked as `kinds.lend` and as `kinds.syncIndex` with
//! what the attachment table held, by value.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use eo_core::core::store::{Outcome, Store};
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Map, Value, json};

use super::dispatch_workspace::{
    forget_indexes_for_released_worktrees, prepare, release_stale_worktrees, release_worktree_for,
};
use super::git;
use super::reference_checkouts::{reference_checkout_for, release_stale_reference_checkouts};
use super::sandbox_writable::sandbox_writable_option;
use super::state::{active_runs, get_git_workspace, get_item, git_state_of, workspace_for};
use super::verifiers::{VerifiableRun, Verifiers, artifacts};
use super::{Forward, GIT_WORKTREE_KIND};

/// `WATCH_PULL_REQUEST_ACTION`.
const WATCH_PULL_REQUEST_ACTION: &str = "watch_pull_request";
/// `PLANNING_ANSWERS`.
const PLANNING_ANSWERS: [&str; 2] = ["others_commented", "changes_requested"];
/// `PLAN_ROUND_REFS`.
pub(crate) const PLAN_ROUND_REFS: &str = "refs/worktree/eo/plan-round/";

/// What an attachment lent, kept until its turn hands over (`coreLoop.ts`'s `attachments`): by
/// value, so the sync can be asked of whoever holds the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attached {
    pub slug: String,
    pub item_id: String,
    pub agent_id: String,
    pub cwd: String,
}

/// The attachment table. The pack answers on the core's one thread, so one table per thread is
/// the one table.
#[derive(Default)]
pub struct Attachments {
    held: RefCell<HashMap<String, Attached>>,
    next: Cell<u64>,
}

impl Attachments {
    /// `a${nextAttachment++}`, held.
    pub fn hold(&self, attached: Attached) -> String {
        let next = self.next.get() + 1;
        self.next.set(next);
        let id = format!("a{next}");
        self.held.borrow_mut().insert(id.clone(), attached);
        id
    }

    /// The attachment, gone from the table once taken.
    pub fn take(&self, id: &str) -> Option<Attached> {
        self.held.borrow_mut().remove(id)
    }
}

thread_local! {
    static ATTACHMENTS: Attachments = Attachments::default();
}

/// The git kind, as the core's `kinds.*` calls reach it.
pub struct GitKind<'a> {
    pub store: &'a Store,
    pub node: &'a dyn Forward,
    /// Where item worktrees are cut; `~/.eo/worktrees` when none is given.
    pub worktree_root: Option<&'a str>,
}

fn text(args: &Value, key: &str) -> String {
    match &args[key] {
        Value::String(text) => text.clone(),
        other => eo_js::Js::of(other).to_js_string(),
    }
}

fn thrown(error: eo_core::core::store::Thrown) -> String {
    error.0
}

impl GitKind<'_> {
    /// `requireItem(db, itemId)`.
    fn require_item(&self, id: &str) -> Result<Value, String> {
        get_item(self.store, id)
            .map_err(thrown)?
            .ok_or_else(|| format!("item {id} not found"))
    }

    /// One of the core's `kinds.<method>` calls, where this kind answers it.
    pub async fn call(
        &self,
        method: &str,
        args: &Value,
        cancel: Option<AbortSignal>,
    ) -> Option<Result<Value, String>> {
        Some(match method {
            "prepare" => {
                let item = match self.require_item(&text(args, "itemId")) {
                    Ok(item) => item,
                    Err(error) => return Some(Err(error)),
                };
                prepare(
                    self.store,
                    self.worktree_root,
                    &item,
                    &text(args, "action"),
                    cancel.as_ref(),
                )
                .await
            }
            "attach" => self.attach(args).await,
            "verify" | "artifacts" => self.check(method, args).await,
            "syncIndexAtHandover" => self.sync_index_at_handover(args, cancel).await,
            "release" => self.release(args).await,
            "releaseStale" => self.release_stale().await,
            "referenceCheckout" => {
                let item = match self.require_item(&text(args, "itemId")) {
                    Ok(item) => item,
                    Err(error) => return Some(Err(error)),
                };
                reference_checkout_for(
                    self.store,
                    &item,
                    &text(args, "repository"),
                    &text(args, "branch"),
                    None,
                )
                .await
                .map_err(thrown)
            }
            _ => return None,
        })
    }

    /// `attach(item, agent, workspace)`: the planning round's start marked, what Node lends, the
    /// fence (EO-926), and the attachment held for the sync at handover.
    async fn attach(&self, args: &Value) -> Result<Value, String> {
        let item = self.require_item(&text(args, "itemId"))?;
        let agent_id = text(args, "agentId");
        let agent = self
            .store
            .read(|connection| eo_core::core::repo::agents::get_agent(connection, &agent_id))
            .map_err(thrown)?
            .ok_or_else(|| format!("agent {agent_id} not found"))?;
        let workspace = &args["workspace"];
        let cwd = workspace["cwd"].as_str().unwrap_or_default().to_owned();
        let item_id = item["id"].as_str().unwrap_or_default().to_owned();
        mark_planning_round_start(self.store, &item_id, &cwd)
            .await
            .map_err(thrown)?;
        // The repository index's server or its sentence (P3a): answered in Rust where no binary
        // is cached, else Node's delivery (P3b).
        let lent = match crate::repository_intelligence::lend(self.store, &item, &agent, &cwd)
            .map_err(thrown)?
        {
            Some(lent) => lent,
            None => {
                self.node
                    .ask(
                        "lend",
                        json!({ "slug": args["slug"], "itemId": item_id, "agentId": agent_id, "workspace": workspace }),
                        None,
                    )
                    .await?
            }
        };
        let mut attached = Map::new();
        attached.insert(
            "mcpServers".into(),
            lent.get("mcpServers").cloned().unwrap_or_else(|| json!([])),
        );
        attached.insert("skills".into(), json!([]));
        // What a sandboxed agent may write here (EO-934), worked out only for one: an agent that
        // is not sandboxed asks git nothing more.
        let repository = match workspace["workspaceId"].as_str() {
            Some(id) => get_git_workspace(self.store, id).map_err(thrown)?,
            None => None,
        };
        let writable = sandbox_writable_option(&agent, &cwd, repository.as_ref()).await?;
        let mut notices = lent
            .get("notices")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some((_, Some(problem))) = &writable {
            notices.push(json!(problem));
        }
        attached.insert("notices".into(), Value::Array(notices));
        if let Some(fence) = fence_of(self.store, &item, &agent, &cwd).map_err(thrown)? {
            attached.insert("fence".into(), fence);
        }
        if let Some((paths, _)) = writable {
            attached.insert("sandboxWritable".into(), json!(paths));
        }
        let id = ATTACHMENTS.with(|table| {
            table.hold(Attached {
                slug: text(args, "slug"),
                item_id,
                agent_id,
                cwd,
            })
        });
        attached.insert("attachmentId".into(), json!(id));
        Ok(Value::Object(attached))
    }

    /// `kinds.verify` and `kinds.artifacts` (`coreLoop.ts`): the run as its `VerifiableRun` is
    /// built, the pack's meaning of its action carried in as `packAction` by `kinds_call`.
    async fn check(&self, method: &str, args: &Value) -> Result<Value, String> {
        let item = self.require_item(&text(args, "itemId"))?;
        let id = text(args, "runId");
        let action = text(args, "action");
        let cwd = text(args, "cwd");
        let run = VerifiableRun {
            id: &id,
            action: &action,
            pack_action: args["packAction"] == true,
            cwd: &cwd,
            workspace_id: item["workspaceId"].as_str(),
            result: &args["result"],
            escalated: method == "verify" && args["ended"] == "escalated",
        };
        let answered = if method == "verify" {
            Verifiers {
                store: self.store,
                worktree_root: self.worktree_root,
                options: super::verify::VerifyOptions::default(),
            }
            .verify(&item, &run)
            .await?
        } else {
            artifacts(self.store, self.worktree_root, &item, &run).await?
        };
        Ok(Value::Array(answered))
    }

    /// `syncIndexAtHandover({ attachment })`: the attachment taken from the table, and its sync
    /// asked of Node by value; `{ notice: null }` for one the table does not hold.
    async fn sync_index_at_handover(
        &self,
        args: &Value,
        cancel: Option<AbortSignal>,
    ) -> Result<Value, String> {
        let Some(id) = args["attachment"]["attachmentId"].as_str() else {
            return Ok(json!({ "notice": null }));
        };
        let Some(attached) = ATTACHMENTS.with(|table| table.take(id)) else {
            return Ok(json!({ "notice": null }));
        };
        // The sync itself (P3a) where no binary is cached, with the item and agent as they now
        // stand, as `kinds.syncIndex` reads them.
        let item = self.require_item(&attached.item_id)?;
        let agent = self
            .store
            .read(|connection| {
                eo_core::core::repo::agents::get_agent(connection, &attached.agent_id)
            })
            .map_err(thrown)?
            .ok_or_else(|| format!("agent {} not found", attached.agent_id))?;
        if let Some(synced) =
            crate::repository_intelligence::sync_index(self.store, &item, &agent, &attached.cwd)
                .map_err(thrown)?
        {
            return Ok(synced);
        }
        self.node
            .ask(
                "syncIndex",
                json!({ "slug": attached.slug, "itemId": attached.item_id, "agentId": attached.agent_id, "cwd": attached.cwd }),
                cancel,
            )
            .await
    }

    /// `release({ what: "settled" | "collected" })`.
    async fn release(&self, args: &Value) -> Result<Value, String> {
        let item = self.require_item(&text(args, "itemId"))?;
        if args["what"] == "collected" {
            return Ok(json!({}));
        }
        let step_id = text(args, "stepId");
        let step = self
            .store
            .read(|connection| eo_core::core::repo::pipelines::get_step(connection, &step_id))
            .map_err(thrown)?;
        if step.is_none() {
            return Err(format!("step {step_id} not found"));
        }
        let outcome = release_worktree_for(self.store, &item, self.worktree_root)
            .await
            .map_err(thrown)?;
        Ok(match outcome {
            Some(Ok(())) => {
                println!(
                    "[eo] released the worktree for {}",
                    item["key"].as_str().unwrap_or_default()
                );
                self.store.push("config:changed", json!({}));
                json!({})
            }
            Some(Err(reason)) => json!({ "keptReason": reason }),
            None => json!({}),
        })
    }

    /// `release({ what: "stale", hasActiveRun })` (`kinds.releaseStale`): the stale worktrees, the
    /// reference checkouts of finished items, and the index records of checkouts that are gone.
    async fn release_stale(&self) -> Result<Value, String> {
        let mut active = Vec::new();
        for run in active_runs(self.store).map_err(thrown)? {
            if let Some(id) = run["itemId"].as_str()
                && let Some(item) = get_item(self.store, id).map_err(thrown)?
                && let Some(key) = item["key"].as_str()
            {
                active.push(key.to_owned());
            }
        }
        let has_active_run = |key: &str| active.iter().any(|active| active == key);
        let summary = release_stale_worktrees(self.store, &has_active_run, self.worktree_root)
            .await
            .map_err(thrown)?;
        if !summary.removed.is_empty() {
            println!(
                "[eo] released stale worktrees: {}",
                summary.removed.join(", ")
            );
        }
        if !summary.kept_with_changes.is_empty() {
            println!(
                "[eo] kept worktrees with uncommitted work: {}",
                summary.kept_with_changes.join(", ")
            );
        }
        for (key, reason) in &summary.removal_failed {
            eprintln!(
                "[eo] could not release the worktree for {key}, and it is still on disk: {reason}"
            );
        }
        let references = release_stale_reference_checkouts(self.store)
            .await
            .map_err(thrown)?;
        if !references.is_empty() {
            println!(
                "[eo] removed reference checkouts: {}",
                references.join(", ")
            );
        }
        let forgotten = forget_indexes_for_released_worktrees(self.store, self.worktree_root)
            .map_err(thrown)?;
        if !forgotten.is_empty() {
            println!(
                "[eo] forgot index records for released worktrees: {}",
                forgotten.join(", ")
            );
            self.store.push("config:changed", json!({}));
        }
        Ok(Value::Null)
    }
}

/// `capacityKeyOf(item)`: the resolved workspace's id, the checkout two runs would collide in.
pub fn capacity_key_of(store: &Store, item: &Value) -> Outcome<Value> {
    Ok(workspace_for(store, item)?.map_or(Value::Null, |workspace| workspace["id"].clone()))
}

/// The roles whose turns are fenced (EO-926), and whether each may push to its own branch.
fn fenced(role: &str) -> Option<bool> {
    match role {
        "implementer" => Some(true),
        "reviewer" => Some(false),
        _ => None,
    }
}

/// `fenceOption(db, item, agent, workspace)`.
fn fence_of(store: &Store, item: &Value, agent: &Value, cwd: &str) -> Outcome<Option<Value>> {
    let Some(pushes) = agent["role"].as_str().and_then(fenced) else {
        return Ok(None);
    };
    let branch = if pushes {
        let id = item["id"].as_str().unwrap_or_default();
        let current = get_item(store, id)?.unwrap_or_else(|| item.clone());
        git_state_of(&current)["branch"].clone()
    } else {
        Value::Null
    };
    Ok(Some(json!({ "root": cwd, "pushBranch": branch })))
}

/// `answerOf(run)`: the answer a run reported, where it is a string.
pub(crate) fn answer_of(run: &Value) -> Option<&str> {
    let result = &run["result"];
    let parsed = match result {
        Value::Object(fields) if fields.contains_key("parsed") => &fields["parsed"],
        other => other,
    };
    parsed.get("result").and_then(Value::as_str)
}

/// `planningRound(db, itemId)`: the newest watch answer's run id, where it hands comments to
/// planning (EO-760).
pub fn planning_round(store: &Store, item_id: &str) -> Outcome<Option<String>> {
    let runs = eo_core::core::store::runs::list_runs_for_item(store, item_id)?;
    let latest = runs.iter().rev().find(|run| {
        run["action"] == WATCH_PULL_REQUEST_ACTION
            && run["status"] == "succeeded"
            && answer_of(run).is_some_and(|answer| answer != "waiting")
    });
    Ok(latest
        .filter(|run| answer_of(run).is_some_and(|answer| PLANNING_ANSWERS.contains(&answer)))
        .and_then(|run| run["id"].as_str().map(str::to_owned)))
}

/// `markPlanningRoundStart(db, item, cwd)`: the commit the planning round started on, recorded
/// once a round in the worktree (EO-760). Nothing here fails a turn.
pub async fn mark_planning_round_start(store: &Store, item_id: &str, cwd: &str) -> Outcome<()> {
    let Some(round) = planning_round(store, item_id)? else {
        return Ok(());
    };
    let Ok(listed) = git::run(
        &["for-each-ref", "--format=%(refname)", PLAN_ROUND_REFS],
        cwd,
    )
    .await
    else {
        return Ok(());
    };
    let refs: Vec<&str> = if listed.is_empty() {
        Vec::new()
    } else {
        listed.split('\n').collect()
    };
    let wanted = format!("{PLAN_ROUND_REFS}{round}");
    if refs.contains(&wanted.as_str()) {
        return Ok(());
    }
    for reference in refs {
        let _ = git::run(&["update-ref", "-d", reference], cwd).await;
    }
    let _ = git::run(&["update-ref", &wanted, "HEAD", ""], cwd).await;
    Ok(())
}

/// Whether a workspace kind slug is this one.
pub fn is_git_kind(slug: &Value) -> bool {
    slug == GIT_WORKTREE_KIND
}
