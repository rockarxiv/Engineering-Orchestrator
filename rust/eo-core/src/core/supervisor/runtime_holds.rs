//! A runtime held on this device (`runSupervisor.ts:11404-11838`, rust/W7D.md S9): not signed in
//! (EO-796, EO-797), or at its plan limit (EO-798, EO-920). The items only it could take are left
//! out of the pick and told once each, and the person is sent one message per runtime
//! (invariant 8: the problem belongs to no item). The words are S2's ports
//! ([`super::runtime_blocks`], over `desktop-supervisor-rs`).
//!
//! Both kinds of block are in memory, as the TypeScript's are: what this machine found when it
//! last asked, forgotten at a restart, when the next dispatch asks again. What outlives a restart
//! is the message, which a new block adopts rather than repeats.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};

use super::build_tick_input::{PackScheduling, build_tick_input, tick_input};
use super::guards::SupervisorGuards;
use super::run_supervisor::{Answers, Supervisor, is_guard_placeholder, num, opt_text, text};
use super::runtime_blocks::{
    CARRY_ON_NOW_OPTION, LIMIT_RESUME_MESSAGE, RUNTIME_BLOCK_RECHECK_MS, RUNTIME_LIMIT_SOURCE,
    RUNTIME_SIGN_IN_SOURCE, TRY_AGAIN_OPTION, held_by_blocked_runtimes, runtime_limit_hold_note,
    runtime_limit_hold_prefix, runtime_limit_message, runtime_limit_stop_note, runtime_of,
    runtime_sign_in_message, runtime_sign_in_stop_note, sign_in_stop_error, told_of_runtime_hold,
};
use crate::core::store::{Outcome, Thrown, comments, messages};
use crate::core::unported::{Deps, Unported};

/// `RuntimeBlock`: a runtime the probe found signed out, or a run was refused on mid-run.
pub(crate) struct RuntimeBlock {
    pub runtime: String,
    /// The agent the probe was asked for, asked for again on a recheck.
    pub agent: Value,
    /// When this episode began: the open message's, or the block's own.
    pub since: f64,
    /// When the runtime was last asked.
    pub checked_at: i64,
    pub message_id: Option<String>,
    /// The message's Try again has been acted on.
    pub tried_again: bool,
    /// A recheck is running.
    pub checking: bool,
    /// Caused by a refusal mid-run (EO-797): not asked again on the interval, and not lifted by a
    /// `signed_in` answer.
    pub mid_run: bool,
}

/// `LimitBlock`: a runtime whose plan window is full (EO-798).
pub(crate) struct LimitBlock {
    pub runtime: String,
    /// The refusal that holds the work longest.
    pub quota: Value,
    /// When it lifts by itself, on the supervisor's clock; `None` when the backend did not say.
    pub reset_at: Option<f64>,
    /// When this episode began, on the wall clock comments are stamped with.
    pub since: f64,
    /// Where in the plan usage store's order the last refusal it took was (EO-920).
    pub heard_at: u64,
    pub message_id: Option<String>,
}

#[expect(clippy::cast_precision_loss, reason = "a wall time in milliseconds")]
fn at(ms: i64) -> f64 {
    ms as f64
}

/// The comments on an item since `since` (`listCommentsForItem(db, itemId, { since })`).
fn said_since(supervisor: &Supervisor, item_id: &str, since: f64) -> Outcome<Vec<Value>> {
    Ok(
        comments::list_comments_for_item(&supervisor.store, item_id)?
            .into_iter()
            .filter(|comment| num(comment, "createdAt").unwrap_or(0.0) >= since)
            .filter(|comment| text(comment, "authorType") == "engine")
            .collect(),
    )
}

/// What a tick's input is asked for the items held: the scheduler's blockers on that input.
struct HeldAnswers<'a> {
    supervisor: &'a Supervisor,
    scheduling: PackScheduling<'a>,
}

impl Unported for HeldAnswers<'_> {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        if function != "dispatchBlockers" {
            return Answers {
                supervisor: self.supervisor,
            }
            .call(function, args);
        }
        let raw = args.first().cloned().unwrap_or(Value::Null);
        let input = tick_input(&raw, self.scheduling)?;
        let blocked =
            eo_engine::scheduler::dispatch_blockers(&input.eligibility).map_err(Thrown)?;
        serde_json::to_value(blocked).map_err(|error| Thrown(error.to_string()))
    }
}

impl Supervisor {
    /// `runsOn(agent, item)`: a preview runs on the fake backend (EO-313).
    pub(crate) fn runs_on(&self, agent: &Value, item: &Value) -> Value {
        let mut running = agent.clone();
        if item.get("previewAt").is_some_and(|at| !at.is_null())
            && let Some(fields) = running.as_object_mut()
        {
            fields.insert("provider".into(), json!("fake"));
        }
        running
    }

    /// `heldByBlockedRuntimes(input, blocked)` on a tick's input.
    pub(crate) fn held_by_blocked(
        &self,
        raw: &Value,
        scheduling: PackScheduling<'_>,
        blocked: &[String],
    ) -> Outcome<Vec<Value>> {
        let answers = HeldAnswers {
            supervisor: self,
            scheduling,
        };
        held_by_blocked_runtimes(Deps::new(&self.store, &answers), raw, blocked)
    }

    /// `heldByBlockedRuntimes(tickInputNow(), blocked)`, outside a tick: on the pack's answers of
    /// the last one, as `dispatchBlockerFor` is answered synchronously.
    pub(crate) fn held_now(&self, blocked: &[String]) -> Outcome<Vec<Value>> {
        let answers = self.last_scheduling.borrow().clone().unwrap_or_default();
        self.with_scheduling(&answers, |scheduling| {
            let (unported, store) = self.deps();
            let raw = build_tick_input(
                Deps::new(store, &unported),
                scheduling,
                &self.tick_givens()?,
            )?;
            self.held_by_blocked(&raw, scheduling, blocked)
        })
    }

    /// The tick's part (`runTickOnce`, EO-796, EO-798): each block settled, the items a blocked
    /// runtime holds told so, and the input the record picks from with them left out, so they
    /// hold no slot and the other runtime's work goes on.
    pub(crate) fn hold_blocked_runtimes(
        &self,
        raw: &Value,
        scheduling: PackScheduling<'_>,
    ) -> Outcome<Value> {
        self.seams.guards.settle_blocks();
        let blocked = self.seams.guards.blocked_runtimes();
        if blocked.is_empty() {
            return Ok(raw.clone());
        }
        let held = self.held_by_blocked(raw, scheduling, &blocked)?;
        self.seams.guards.note_runtime_holds(&held);
        Ok(super::runtime_blocks::without_blocked_runtimes(
            raw, &blocked, &held,
        ))
    }
}

impl SupervisorGuards {
    fn runtime_block(&self, runtime: &str) -> Option<Rc<RefCell<RuntimeBlock>>> {
        self.runtime_blocks
            .borrow()
            .iter()
            .find(|block| block.borrow().runtime == runtime)
            .cloned()
    }

    fn limit_block(&self, runtime: &str) -> Option<Rc<RefCell<LimitBlock>>> {
        self.limit_blocks
            .borrow()
            .iter()
            .find(|block| block.borrow().runtime == runtime)
            .cloned()
    }

    /// `isRuntimeBlocked(runtime)`.
    pub(crate) fn is_runtime_blocked(&self, runtime: &str) -> bool {
        self.runtime_block(runtime).is_some() || self.limit_block(runtime).is_some()
    }

    /// `anyRuntimeBlocked()`.
    fn any_runtime_blocked(&self) -> bool {
        !self.runtime_blocks.borrow().is_empty() || !self.limit_blocks.borrow().is_empty()
    }

    /// `blockedRuntimeIds()`: the sign-in blocks', then the limit blocks', each once.
    pub(crate) fn blocked_runtime_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        let sign_in = self.runtime_blocks.borrow();
        let limits = self.limit_blocks.borrow();
        for runtime in sign_in
            .iter()
            .map(|block| block.borrow().runtime.clone())
            .chain(limits.iter().map(|block| block.borrow().runtime.clone()))
        {
            if !ids.contains(&runtime) {
                ids.push(runtime);
            }
        }
        ids
    }

    /// What a message about this runtime says of who is waiting: this item and the ones the
    /// runtime holds, and the names of their agents that run on it.
    fn waiting(
        &self,
        supervisor: &Supervisor,
        runtime: &str,
        agent: &Value,
        item: &Value,
    ) -> Outcome<(usize, Vec<Value>)> {
        // A message that cannot count the others still goes, naming this item (invariant 8).
        let held = supervisor
            .held_now(&[runtime.to_owned()])
            .unwrap_or_else(|error| {
                supervisor.warn(
                    "the items a blocked runtime holds could not be read",
                    &error,
                );
                Vec::new()
            });
        let mut item_ids = vec![text(item, "id").to_owned()];
        let mut names = vec![agent["name"].clone()];
        for one in &held {
            let id = text(&one["item"], "id").to_owned();
            if !item_ids.contains(&id) {
                item_ids.push(id);
            }
            for candidate in one["agents"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                if runtime_of(candidate)?.as_deref() == Some(runtime)
                    && !names.contains(&candidate["name"])
                {
                    names.push(candidate["name"].clone());
                }
            }
        }
        Ok((item_ids.len(), names))
    }

    // ── Not signed in (EO-796, EO-797) ──

    /// `blockRuntime(signedOut, agent, item, cause)`: the runtime blocked here and the person told
    /// once. A block standing is left as it is (a refusal mid-run makes it one only a sign-in or
    /// Try again lifts); a message still open about the runtime is adopted, not repeated.
    pub(crate) fn block_runtime(
        &self,
        supervisor: &Supervisor,
        signed_out: &Value,
        agent: &Value,
        item: &Value,
        mid_run: bool,
    ) -> Outcome<()> {
        let runtime = text(signed_out, "runtime").to_owned();
        if let Some(standing) = self.runtime_block(&runtime) {
            if mid_run {
                standing.borrow_mut().mid_run = true;
            }
            return Ok(());
        }
        let open =
            messages::open_message_about(&supervisor.store, RUNTIME_SIGN_IN_SOURCE, &runtime)?;
        let since = open
            .as_ref()
            .and_then(|message| num(message, "createdAt"))
            .unwrap_or_else(|| at(supervisor.now()));
        let block = Rc::new(RefCell::new(RuntimeBlock {
            runtime: runtime.clone(),
            agent: agent.clone(),
            since,
            checked_at: supervisor.now(),
            message_id: open.as_ref().map(|message| text(message, "id").to_owned()),
            tried_again: false,
            checking: false,
            mid_run,
        }));
        self.runtime_blocks.borrow_mut().push(Rc::clone(&block));
        if open.is_some() {
            return Ok(());
        }
        let (item_count, agent_names) = self.waiting(supervisor, &runtime, agent, item)?;
        let said = runtime_sign_in_message(&json!({
            "runtime": runtime,
            "executablePath": signed_out.get("executablePath").cloned().unwrap_or(Value::Null),
            "itemCount": item_count,
            "agentNames": agent_names,
        }))?;
        let mut message = json!({ "source": RUNTIME_SIGN_IN_SOURCE, "subject": runtime });
        for (key, value) in said.as_object().cloned().unwrap_or_default() {
            message[key] = value;
        }
        let sent =
            messages::send_message_here(&supervisor.store, &message, false, Some(&json!(since)))?;
        block.borrow_mut().message_id = sent
            .get(0)
            .and_then(|message| opt_text(message, "id"))
            .map(str::to_owned);
        Ok(())
    }

    /// `liftRuntimeBlock(runtime)`: the message resolved, and the items it held offered again on
    /// a tick brought forward. Nobody replies on any of them.
    fn lift_runtime_block(&self, supervisor: &Supervisor, runtime: &str) -> Outcome<()> {
        self.runtime_blocks
            .borrow_mut()
            .retain(|block| block.borrow().runtime != runtime);
        messages::resolve_messages_about(&supervisor.store, RUNTIME_SIGN_IN_SOURCE, runtime, None)?;
        supervisor.notify_state_change(true);
        Ok(())
    }

    /// `runtimeSignedIn(runtime)`: a sign-in EO completed lifts the block without asking the CLI
    /// again; a message left open from before a restart, with no block standing, is resolved.
    pub(crate) fn runtime_signed_in(&self, runtime: &str) {
        self.guarded("a runtime's block could not be lifted", |supervisor| {
            if self.runtime_block(runtime).is_some() {
                self.lift_runtime_block(supervisor, runtime)
            } else {
                messages::resolve_messages_about(
                    &supervisor.store,
                    RUNTIME_SIGN_IN_SOURCE,
                    runtime,
                    None,
                )
                .map(|_| ())
            }
        });
    }

    /// The preflight finding the runtime signed in after all, with no block standing: a message
    /// about it left from before a restart is answered by this.
    pub(crate) fn resolve_stale_sign_in(
        &self,
        supervisor: &Supervisor,
        agent: &Value,
        item: &Value,
    ) -> Outcome<()> {
        let Some(runtime) = runtime_of(&supervisor.runs_on(agent, item))? else {
            return Ok(());
        };
        if self.runtime_block(&runtime).is_none() {
            messages::resolve_messages_about(
                &supervisor.store,
                RUNTIME_SIGN_IN_SOURCE,
                &runtime,
                None,
            )?;
        }
        Ok(())
    }

    /// `settleRuntimeBlocks()`: each block asked again when that is due — on the interval, or at
    /// once for a Try again, which forgets the cached answer first. In the background, counted as
    /// the tick's other work is.
    pub(crate) fn settle_runtime_blocks(&self, supervisor: &Rc<Supervisor>) {
        let blocks: Vec<Rc<RefCell<RuntimeBlock>>> = self.runtime_blocks.borrow().clone();
        for block in blocks {
            let (checking, message_id, tried_again, mid_run, checked_at) = {
                let block = block.borrow();
                (
                    block.checking,
                    block.message_id.clone(),
                    block.tried_again,
                    block.mid_run,
                    block.checked_at,
                )
            };
            if checking {
                continue;
            }
            let message = match &message_id {
                Some(id) => messages::get_message(&supervisor.store, id).unwrap_or(None),
                None => None,
            };
            let try_again = !tried_again
                && message.as_ref().is_some_and(|message| {
                    text(message, "handledHow") == "answered"
                        && text(message, "answer") == TRY_AGAIN_OPTION
                });
            if try_again {
                block.borrow_mut().tried_again = true;
            } else if mid_run
                || supervisor.now() - checked_at
                    < i64::try_from(RUNTIME_BLOCK_RECHECK_MS).unwrap_or(i64::MAX)
            {
                continue;
            }
            let Some(guards) = self.me.upgrade() else {
                continue;
            };
            let me = Rc::clone(supervisor);
            supervisor.spawn(async move { guards.recheck_runtime(&me, block, try_again).await });
        }
    }

    /// `recheckRuntime(block, forget)`: anything but signed out lifts a probe's block; a block a
    /// refusal mid-run caused lifts only on Try again, and one the probe still says is signed out
    /// is the probe's from then on (EO-797).
    async fn recheck_runtime(
        &self,
        supervisor: &Rc<Supervisor>,
        block: Rc<RefCell<RuntimeBlock>>,
        forget: bool,
    ) {
        let (runtime, agent) = {
            let mut standing = block.borrow_mut();
            standing.checking = true;
            standing.checked_at = supervisor.now();
            (standing.runtime.clone(), standing.agent.clone())
        };
        if forget {
            supervisor.invalidate_runtime_auth(&runtime);
        }
        let asked = (|| -> Outcome<Value> {
            let current = supervisor.get_agent(text(&agent, "id"))?;
            Ok(match current {
                Some(current) if runtime_of(&current)?.as_deref() == Some(runtime.as_str()) => {
                    current
                }
                _ => agent.clone(),
            })
        })();
        let outcome = match (asked, supervisor.providers()) {
            (Ok(asked), Ok(providers)) => Ok(providers.check_auth.check(&asked, None).await),
            (Err(error), _) | (_, Err(error)) => Err(error),
        };
        match outcome {
            Ok(auth) => {
                let standing = self
                    .runtime_block(&runtime)
                    .is_some_and(|current| Rc::ptr_eq(&current, &block));
                if standing {
                    let signed_out = auth.get("signedOut").is_some_and(|out| !out.is_null());
                    let mid_run = block.borrow().mid_run;
                    if signed_out {
                        block.borrow_mut().mid_run = false;
                    } else if (forget || !mid_run)
                        && let Err(error) = self.lift_runtime_block(supervisor, &runtime)
                    {
                        supervisor.warn("a runtime's block could not be lifted", &error);
                    }
                }
            }
            Err(error) => supervisor.warn(
                &format!("asking whether {runtime} is signed in again failed"),
                &error,
            ),
        }
        block.borrow_mut().checking = false;
    }

    /// `endSignedOut(runId, item, agent, threadId, message)` (EO-797): failed, but no attempt and
    /// no retry owed; the cached answer forgotten; the runtime blocked as a probe's `signed_out`
    /// blocks it; the item told. A run on no runtime EO knows fails as any other.
    pub(crate) fn end_signed_out(&self, supervisor: &Supervisor, ended: &Value) -> Outcome<()> {
        let (run_id, item, agent) = (text(ended, "runId"), &ended["item"], &ended["agent"]);
        let message = text(ended, "message");
        let item_id = text(item, "id");
        let running_on = supervisor.runs_on(agent, item);
        let on_runtime = runtime_of(&running_on)?;
        let Some(runtime) = on_runtime.clone().or(runtime_of(agent)?) else {
            supervisor.update_run(
                run_id,
                json!({ "status": "failed", "error": message, "endedAt": supervisor.now(), "threadId": ended["threadId"] }),
            )?;
            supervisor.post_run_failure(item_id, run_id, message)?;
            supervisor.announce_run(run_id, item_id, "failed");
            return Ok(());
        };
        supervisor.update_run(
            run_id,
            json!({ "status": "failed", "error": sign_in_stop_error(message)?, "endedAt": supervisor.now(), "threadId": ended["threadId"] }),
        )?;
        supervisor.invalidate_runtime_auth(&runtime);
        let blocked_agent = if on_runtime.as_deref() == Some(runtime.as_str()) {
            &running_on
        } else {
            agent
        };
        self.block_runtime(
            supervisor,
            &json!({ "runtime": runtime, "executablePath": null }),
            blocked_agent,
            item,
            true,
        )?;
        supervisor.post_comment(json!({
            "itemId": item_id,
            "runId": run_id,
            "author": { "type": "engine" },
            "kind": "note",
            "body": runtime_sign_in_stop_note(&json!(runtime), message)?,
        }))?;
        supervisor.announce_run(run_id, item_id, "failed");
        Ok(())
    }

    // ── The plan limit (EO-798, EO-920) ──

    /// The `limitReached` end of a run (EO-172, EO-798): not parked and not failed. Cancelled with
    /// the `limit` interruption, so it is no attempt and its thread is kept for the scheduler to
    /// carry it on (`limitContinuation`); the runtime held; a note, not an escalation. A backend
    /// no runtime names fails as an ordinary run.
    pub(crate) fn end_limit_reached(&self, supervisor: &Supervisor, limit: &Value) -> Outcome<()> {
        let (run_id, item, agent, quota) = (
            text(limit, "runId"),
            &limit["item"],
            &limit["agent"],
            &limit["quota"],
        );
        let item_id = text(item, "id");
        let reason = core_quota_rs::port::quota_stop_reason(
            json!({ "agentName": agent["name"], "event": quota, "now": supervisor.now() }),
        )
        .map_err(Thrown)?;
        let now = supervisor.now();
        let Some(limited_on) = runtime_of(&supervisor.runs_on(agent, item))? else {
            supervisor.update_run(
                run_id,
                json!({ "status": "failed", "error": reason, "endedAt": now, "threadId": limit["threadId"] }),
            )?;
            supervisor.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "kind": "note", "body": reason }))?;
            supervisor.announcers.announce_item(item_id);
            supervisor.announce_run(run_id, item_id, "failed");
            return Ok(());
        };
        supervisor.update_run(
            run_id,
            json!({ "status": "cancelled", "error": reason, "interruption": "limit", "endedAt": now, "threadId": limit["threadId"] }),
        )?;
        self.block_runtime_for_limit(supervisor, &limited_on, quota, agent, item)?;
        supervisor.post_comment(json!({
            "itemId": item_id,
            "runId": run_id,
            "author": { "type": "engine" },
            "kind": "note",
            "body": runtime_limit_stop_note(&json!(limited_on), &reason)?,
        }))?;
        supervisor.announcers.announce_item(item_id);
        supervisor.announce_run(run_id, item_id, "cancelled");
        Ok(())
    }

    /// `blockRuntimeForLimit(runtime, quota, agent, item)`: held, and the person told once. A
    /// block standing only takes a later reset, rewriting its open message to name it.
    fn block_runtime_for_limit(
        &self,
        supervisor: &Supervisor,
        runtime: &str,
        quota: &Value,
        agent: &Value,
        item: &Value,
    ) -> Outcome<()> {
        let reset_at = super::quota_refusals::reset_at(quota, at(supervisor.now()));
        if let Some(standing) = self.limit_block(runtime) {
            let revise = {
                let mut standing = standing.borrow_mut();
                standing.heard_at = self.plan_usage.mark();
                match standing.reset_at {
                    Some(held) if reset_at.is_none_or(|at| at > held) => {
                        standing.quota = quota.clone();
                        standing.reset_at = reset_at;
                        standing.message_id.clone()
                    }
                    _ => None,
                }
            };
            if let Some(message_id) = revise {
                let revision = self.limit_message_for(supervisor, runtime, quota, agent, item)?;
                messages::revise_message(&supervisor.store, &message_id, &revision, None)?;
            }
            return Ok(());
        }
        let open = messages::open_message_about(&supervisor.store, RUNTIME_LIMIT_SOURCE, runtime)?;
        let since = open
            .as_ref()
            .and_then(|message| num(message, "createdAt"))
            .unwrap_or_else(|| at(supervisor.now()));
        let block = Rc::new(RefCell::new(LimitBlock {
            runtime: runtime.to_owned(),
            quota: quota.clone(),
            reset_at,
            since,
            heard_at: self.plan_usage.mark(),
            message_id: open.as_ref().map(|message| text(message, "id").to_owned()),
        }));
        self.limit_blocks.borrow_mut().push(Rc::clone(&block));
        if open.is_some() {
            return Ok(());
        }
        let said = self.limit_message_for(supervisor, runtime, quota, agent, item)?;
        let mut message = json!({ "source": RUNTIME_LIMIT_SOURCE, "subject": runtime });
        for (key, value) in said.as_object().cloned().unwrap_or_default() {
            message[key] = value;
        }
        let sent =
            messages::send_message_here(&supervisor.store, &message, false, Some(&json!(since)))?;
        block.borrow_mut().message_id = sent
            .get(0)
            .and_then(|message| opt_text(message, "id"))
            .map(str::to_owned);
        Ok(())
    }

    /// `limitMessageFor(runtime, quota, agent, item)`.
    fn limit_message_for(
        &self,
        supervisor: &Supervisor,
        runtime: &str,
        quota: &Value,
        agent: &Value,
        item: &Value,
    ) -> Outcome<Value> {
        let (item_count, agent_names) = self.waiting(supervisor, runtime, agent, item)?;
        runtime_limit_message(&json!({
            "runtime": runtime,
            "quota": quota,
            "now": supervisor.now(),
            "itemCount": item_count,
            "agentNames": agent_names,
        }))
    }

    /// `liftLimitBlock(runtime)`: a refusal on a window the backend did not name is over with the
    /// hold (EO-920); the message resolved; a tick brought forward.
    fn lift_limit_block(&self, supervisor: &Supervisor, runtime: &str) -> Outcome<()> {
        let block = self.limit_block(runtime);
        self.limit_blocks
            .borrow_mut()
            .retain(|block| block.borrow().runtime != runtime);
        if let Some(block) = block {
            let provider = text(&block.borrow().quota, "provider").to_owned();
            self.plan_usage.limit_lifted(&provider);
        }
        messages::resolve_messages_about(&supervisor.store, RUNTIME_LIMIT_SOURCE, runtime, None)?;
        supervisor.notify_state_change(true);
        Ok(())
    }

    /// `usageRead(provider, takenAt)`: a reading taken after a hold's last refusal that shows the
    /// backend back lifts it.
    pub(crate) fn usage_read(&self, provider: &str, taken_at: u64) {
        let Some(supervisor) = self.supervisor() else {
            return;
        };
        let blocks: Vec<Rc<RefCell<LimitBlock>>> = self.limit_blocks.borrow().clone();
        for block in blocks {
            let (runtime, lifts) = {
                let block = block.borrow();
                (
                    block.runtime.clone(),
                    text(&block.quota, "provider") == provider
                        && taken_at > block.heard_at
                        && self.plan_usage.allowed(provider, at(supervisor.now())),
                )
            };
            if lifts && let Err(error) = self.lift_limit_block(&supervisor, &runtime) {
                supervisor.warn("a runtime's plan limit could not be lifted", &error);
            }
        }
    }

    /// `settleLimitBlocks()`: each block whose reset has passed, or whose message the person
    /// answered Carry on now, lifted. Dismissing the message lifts nothing.
    pub(crate) fn settle_limit_blocks(&self, supervisor: &Supervisor) -> Outcome<()> {
        let blocks: Vec<Rc<RefCell<LimitBlock>>> = self.limit_blocks.borrow().clone();
        for block in blocks {
            let (runtime, message_id, reset_at) = {
                let block = block.borrow();
                (
                    block.runtime.clone(),
                    block.message_id.clone(),
                    block.reset_at,
                )
            };
            let message = match &message_id {
                Some(id) => messages::get_message(&supervisor.store, id)?,
                None => None,
            };
            let carry_on = message.as_ref().is_some_and(|message| {
                text(message, "handledHow") == "answered"
                    && text(message, "answer") == CARRY_ON_NOW_OPTION
            });
            let reset = reset_at.is_some_and(|reset| at(supervisor.now()) >= reset);
            if carry_on || reset {
                self.lift_limit_block(supervisor, &runtime)?;
            }
        }
        Ok(())
    }

    /// `noteLimitHold(item, runtime)`: the item told once per block that it waits for the plan
    /// window, by the first words (the rest names a reset in words that change as it nears).
    fn note_limit_hold(&self, supervisor: &Supervisor, item: &Value, runtime: &str) -> Outcome<()> {
        let Some(block) = self.limit_block(runtime) else {
            return Ok(());
        };
        let item_id = text(item, "id");
        if supervisor.get_item(item_id)?.is_none() {
            return Ok(());
        }
        let (since, quota) = {
            let block = block.borrow();
            (block.since, block.quota.clone())
        };
        let prefix = runtime_limit_hold_prefix(&json!(runtime))?;
        if said_since(supervisor, item_id, since)?
            .iter()
            .any(|comment| text(comment, "body").starts_with(&prefix))
        {
            return Ok(());
        }
        let body = runtime_limit_hold_note(&json!(runtime), &quota, at(supervisor.now()))?;
        supervisor.post_comment(json!({ "itemId": item_id, "author": { "type": "engine" }, "kind": "note", "body": body }))?;
        supervisor.announcers.announce_item(item_id);
        Ok(())
    }

    /// `noteRuntimeHold(item, runtime)`: the item told once per block that it waits for the
    /// runtime — a note, not an escalation: nobody needs to reply (invariant 6).
    pub(crate) fn note_runtime_hold(
        &self,
        supervisor: &Supervisor,
        item: &Value,
        runtime: &str,
    ) -> Outcome<()> {
        self.note_limit_hold(supervisor, item, runtime)?;
        let Some(block) = self.runtime_block(runtime) else {
            return Ok(());
        };
        let item_id = text(item, "id");
        if supervisor.get_item(item_id)?.is_none() {
            return Ok(());
        }
        let since = block.borrow().since;
        let runtime_value = json!(runtime);
        for comment in said_since(supervisor, item_id, since)? {
            if told_of_runtime_hold(text(&comment, "body"), &runtime_value)? {
                return Ok(());
            }
        }
        let body = super::runtime_blocks::runtime_hold_note(&runtime_value)?;
        supervisor.post_comment(json!({ "itemId": item_id, "author": { "type": "engine" }, "kind": "note", "body": body }))?;
        supervisor.announcers.announce_item(item_id);
        Ok(())
    }

    /// `blockedRuntimeFor(agent, item)`: the blocked runtime this agent would run this item on.
    fn blocked_runtime_for(
        &self,
        supervisor: &Supervisor,
        agent: &Value,
        item: &Value,
    ) -> Outcome<Option<String>> {
        if !self.any_runtime_blocked() {
            return Ok(None);
        }
        Ok(runtime_of(&supervisor.runs_on(agent, item))?
            .filter(|runtime| self.is_runtime_blocked(runtime)))
    }

    /// `waitsForRuntime(agent, item)`: a run of this agent on this item waits for a blocked
    /// runtime, and the item is told so, once for the block.
    pub(crate) fn waits_for_runtime_now(
        &self,
        supervisor: &Supervisor,
        agent: &Value,
        item: &Value,
    ) -> Outcome<bool> {
        let Some(runtime) = self.blocked_runtime_for(supervisor, agent, item)? else {
            return Ok(false);
        };
        self.note_runtime_hold(supervisor, item, &runtime)?;
        Ok(true)
    }

    /// `limitContinuation(item, agent, action, stepId, initiationId)` (EO-798): the run a plan
    /// limit stopped, carried on in its own thread, while it is the item's newest and its thread
    /// one the agent can resume; `{ continueThread: { from, threadId, message }, initiationId }`.
    pub(crate) fn limit_continuation_now(
        &self,
        supervisor: &Supervisor,
        item: &Value,
        agent: &Value,
        action: &str,
        step_id: Option<&str>,
        initiation_id: Option<&str>,
    ) -> Outcome<Option<Value>> {
        let mut runs: Vec<Value> = supervisor
            .list_runs_for_item(text(item, "id"))?
            .into_iter()
            .filter(|run| !is_guard_placeholder(run))
            .collect();
        runs.sort_by(|left, right| {
            let started = |run: &Value| num(run, "startedAt").unwrap_or(0.0);
            started(left)
                .partial_cmp(&started(right))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    crate::core::providers::paths::locale_compare(
                        text(left, "id"),
                        text(right, "id"),
                    )
                })
        });
        let Some(latest) = runs.pop() else {
            return Ok(None);
        };
        let thread_id = opt_text(&latest, "threadId");
        let step = step_id.or_else(|| opt_text(item, "stepId"));
        if text(&latest, "interruption") != "limit"
            || text(&latest, "status") != "cancelled"
            || opt_text(&latest, "agentId") != opt_text(agent, "id")
            || text(&latest, "action") != action
            || opt_text(&latest, "stepId") != step
            || thread_id.is_none()
            || latest.get("threadLost").and_then(Value::as_bool) == Some(true)
            || opt_text(&latest, "initiationId").is_none()
            || initiation_id.is_some_and(|wanted| opt_text(&latest, "initiationId") != Some(wanted))
            || supervisor.resume_blocked(&latest, agent)?
        {
            return Ok(None);
        }
        Ok(Some(json!({
            "continueThread": { "from": latest, "threadId": thread_id, "message": LIMIT_RESUME_MESSAGE },
            "initiationId": latest["initiationId"],
        })))
    }
}

impl Supervisor {
    /// `invalidateRuntimeAuth(runtime)`: the core's cached answer forgotten, and every window told
    /// to ask again (`onRuntimeAuthInvalidated`, EO-903).
    pub(crate) fn invalidate_runtime_auth(&self, runtime: &str) {
        if let Some(core) = self.core.upgrade() {
            drop(core.call("core.runtimes.invalidate", json!({ "provider": runtime })));
        }
        self.store
            .push("runtime:changed", json!({ "provider": runtime }));
    }

    /// `resumeBlockedReason(run, agent) !== null`: its backend changed, its tool surface, or the
    /// item's own files.
    pub(crate) fn resume_blocked(&self, run: &Value, agent: &Value) -> Outcome<bool> {
        if let Some(provider) = opt_text(run, "provider")
            && provider != text(agent, "provider")
        {
            return Ok(true);
        }
        let Some(run_item) = self.get_item(text(run, "itemId"))? else {
            return Ok(false);
        };
        let scope = self.ask("skillRunScope", vec![run_item.clone()])?;
        let verdict = {
            let (answers, _) = self.deps();
            crate::core::providers::fingerprint::agent_tool_surface_verdict(
                &answers,
                opt_text(run, "agentAttachmentsHash"),
                text(agent, "id"),
                &scope,
            )?
        };
        if verdict != "same" {
            return Ok(true);
        }
        let recorded = opt_text(run, "itemFilesHash")
            .map_or_else(super::thread_reuse::empty_item_files_hash, str::to_owned);
        let (answers, store) = self.deps();
        Ok(recorded
            != super::thread_reuse::item_files_hash(
                Deps::new(store, &answers),
                text(&run_item, "id"),
            )?)
    }
}
