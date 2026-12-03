//! What a relaunch finds and what a close promised (rust/W7D.md, S7): reconcile's per-run half
//! (`reconcileNow`, `runSupervisor.ts:10469-10690`) with `continueOnThread`, and the forced
//! restarts "Stop agents and close" persisted (`restartableIntents`, `restartForcedRuns`,
//! `letGoIfRefused`, `clearForcedRestart`).
//!
//! A run left `queued` or `running` by a process that is gone is carried on in its own thread
//! where it can be (a new row, same step, initiation and attempt), and otherwise orphaned: its
//! item handed back where it stands through the record's `applyTransition` (invariant 1), with a
//! comment that says so (invariant 8). An interruption is not an attempt, and the ceiling on them
//! is what stops a run that takes EO down with it being resumed into the same crash for ever.

use serde_json::{Value, json};

use super::dispatch::DispatchOptions;
use super::item_lock::ItemHold;
use super::resume::{
    carried_run, is_manual_action, item_files_changed_while_preparing, workspace_of_run,
};
use super::run_supervisor::{
    Cancellation, FORCED_RESTARTS_KEY, MAX_INTERRUPTIONS_PER_INITIATION, Supervisor, opt_text, text,
};
use super::side_call_slots::AbortController;
use crate::core::store::{Outcome, runs};

/// `RECONCILE_RESUME_MESSAGE`.
pub const RECONCILE_RESUME_MESSAGE: &str =
    "(EO restarted after an interruption; continuing this thread from where it left off.)";
/// `QUIT_RESUME_MESSAGE`: what a run cut short by "Stop agents and close" is told.
pub const QUIT_RESUME_MESSAGE: &str = "(EO was closed while you were working and has just been opened again. Continue from where you left off.)";
/// `SLEEP_RESUME_MESSAGE`: what a run whose backend went quiet across a sleep is told.
pub const SLEEP_RESUME_MESSAGE: &str = "(The computer went to sleep while you were working, and your session did not pick up again after it woke. Continue from where you left off.)";

impl Supervisor {
    /// Until the `reconciling` barrier is down: what `core.supervisor.start` answers after, as
    /// `engine.start()`'s reconcile has written what it found before the backend's next read.
    pub(crate) async fn reconciled(&self) {
        loop {
            let notified = self.settled.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.state.borrow().reconciling {
                return;
            }
            notified.await;
        }
    }

    // ── reconcileNow's per-run half ──

    /// The runs a restart left `queued` or `running` (already filtered for those this process
    /// drives and those a pause holds): each carried on in its thread, or orphaned.
    /// `{ reattached, resumed, orphaned }`.
    pub(crate) async fn reconcile_stale_runs(&self, stale: Vec<Value>) -> Outcome<Value> {
        let (mut resumed, mut orphaned) = (0, 0);
        for run in stale {
            let run_id = text(&run, "id").to_owned();
            let item_id = text(&run, "itemId").to_owned();
            // `isOurLiveProcess(run)` is never true: no run records this process's pid.
            let agent = match opt_text(&run, "agentId") {
                Some(agent_id) => self.get_agent(agent_id)?,
                None => None,
            };
            let archived = |agent: &Value| agent.get("archivedAt").is_some_and(|at| !at.is_null());
            let retired = agent.clone().filter(|agent| archived(agent));
            let run_item = self.get_item(&item_id)?;
            let out_of_project = match (&retired, &agent, &run_item) {
                (None, Some(agent), Some(item)) if !self.serves_project(agent, item) => {
                    Some(agent.clone())
                }
                _ => None,
            };
            let not_resumable = match (&retired, &out_of_project, &agent) {
                (None, None, Some(agent)) => self.resume_blocked_reason(&run, agent)?,
                _ => None,
            };
            let system = agent.as_ref().is_some_and(Self::is_system_agent);
            let interrupted_too_often = !system
                && self.count_interruptions(&item_id, text(&run, "initiationId"))? + 1
                    >= MAX_INTERRUPTIONS_PER_INITIATION;
            let thread = if not_resumable.is_some()
                || retired.is_some()
                || out_of_project.is_some()
                || interrupted_too_often
            {
                None
            } else {
                opt_text(&run, "threadId").map(str::to_owned)
            };
            let hold = thread
                .as_ref()
                .and_then(|_| self.item_lock.acquire(&item_id));
            let claimed_elsewhere = thread.is_some() && hold.is_none();
            if let (Some(hold), Some(thread)) = (hold, thread) {
                self.update_run(
                    &run_id,
                    json!({
                        "status": "cancelled",
                        "error": "interrupted by an app restart; resumed on the same thread",
                        "interruption": "restart",
                        "endedAt": self.now(),
                    }),
                )?;
                if self
                    .continue_on_thread(&run, agent, &thread, hold, RECONCILE_RESUME_MESSAGE)
                    .await?
                {
                    resumed += 1;
                }
                continue;
            }

            // No usable thread: orphaned, and the item handed back where it stands.
            let error = if claimed_elsewhere {
                "interrupted by an app restart; another interrupted run on this ticket was picked up instead".to_owned()
            } else if retired.is_some() {
                "interrupted by an app restart; its agent has been archived since, so it was not resumed".to_owned()
            } else if out_of_project.is_some() {
                "interrupted by an app restart; its agent works for another project since, so it was not resumed".to_owned()
            } else if not_resumable.is_some() {
                "interrupted by an app restart; what the thread was opened with has changed, so it was not resumable".to_owned()
            } else if interrupted_too_often {
                format!(
                    "interrupted by an app restart; interrupted {MAX_INTERRUPTIONS_PER_INITIATION} times without finishing, so not carried on again"
                )
            } else {
                "interrupted by an app restart; no thread to resume".to_owned()
            };
            self.update_run(
                &run_id,
                json!({ "status": "orphaned", "error": error, "interruption": "restart", "endedAt": self.now() }),
            )?;
            if let Some(item) = self.get_item(&item_id)?
                && let Some(step_id) = opt_text(&item, "stepId")
            {
                self.record.apply_transition(
                    &self.store,
                    &json!({
                        "itemId": item_id,
                        "toStepId": step_id,
                        "actor": "engine",
                        "runId": run_id,
                        "reason": "orphaned: run interrupted by an app restart with no thread to resume",
                    }),
                )?;
                let attempt = run.get("attempt").and_then(Value::as_i64).unwrap_or(1);
                let body = if claimed_elsewhere {
                    format!(
                        "Two runs on this ticket were interrupted by an app restart. Only one of them can carry on — a ticket has one checkout, and two agents in it is a diff nobody wrote — so attempt {attempt} is marked orphaned and the other one continues. The ticket stays in \"{step_id}\"."
                    )
                } else if let Some(retired) = &retired {
                    format!(
                        "{} was archived while EO was not running, so the run it was interrupted in the middle of (attempt {attempt}) is marked orphaned rather than resumed: an archived agent is dispatched to nothing, and nothing brings one back. The ticket stays in \"{step_id}\" until its step names another agent.",
                        text(retired, "name")
                    )
                } else if let Some(moved) = &out_of_project {
                    let words = self.out_of_project_words(moved, &item)?;
                    super::dispatch_blockers::out_of_project_recovery_note(
                        &words,
                        &format!("The run interrupted by the restart (attempt {attempt})"),
                        text(moved, "role"),
                    )?
                } else if let Some(reason) = &not_resumable {
                    reason.clone()
                } else {
                    format!(
                        "A run on this ticket (attempt {attempt}) was interrupted and had no thread to resume, so it's marked orphaned. The ticket stays in \"{step_id}\"."
                    )
                };
                let mut comment =
                    json!({ "itemId": item_id, "author": { "type": "engine" }, "body": body });
                if not_resumable.is_none()
                    && !claimed_elsewhere
                    && retired.is_none()
                    && out_of_project.is_none()
                {
                    comment["mentions"] = json!([{ "type": "human" }]);
                }
                self.post_comment(comment)?;
            }
            self.announce_run(&run_id, &item_id, "orphaned");
            orphaned += 1;
        }
        Ok(json!({ "reattached": 0, "resumed": resumed, "orphaned": orphaned }))
    }

    /// `continueOnThread(run, agentForRun, resumableThreadId, hold, message)` (E-04): the
    /// interrupted run carried on in its own thread as a new row on the same step, initiation and
    /// attempt. `hold` is the item's lock, given back when the continuation ends or does not
    /// start. False when nothing was started.
    pub(crate) async fn continue_on_thread(
        &self,
        run: &Value,
        agent: Option<Value>,
        thread_id: &str,
        hold: ItemHold,
        message: &str,
    ) -> Outcome<bool> {
        let item = self.get_item(text(run, "itemId"))?;
        let (Some(item), Some(agent)) = (item, agent) else {
            hold.release();
            return Ok(false);
        };
        let item_id = text(&item, "id").to_owned();
        let action = text(run, "action").to_owned();
        let mut create = carried_run(run, self.ask("dispatchOf", vec![run["id"].clone()])?);
        create["threadId"] = json!(thread_id);
        create["runtimeSource"] = self
            .pack(
                "engine",
                "runtimeSource",
                json!({ "agentId": agent["id"], "itemId": item_id }),
            )
            .await?;
        let new_run = runs::create_run(&self.store, &create)?;
        let new_id = text(&new_run, "id").to_owned();
        self.update_run(
            &new_id,
            json!({ "status": "running", "startedAt": self.now() }),
        )?;
        self.announce_run(&new_id, &item_id, "running");
        let controller = AbortController::new();
        self.claim_run_control(
            &new_run,
            &agent["id"],
            &action,
            &controller,
            !is_manual_action(&action),
        );
        let attachment = self
            .attach_workspace(&item, &agent, &workspace_of_run(run))
            .await?;
        if controller.signal().aborted() {
            self.release_run_control(&new_id);
            hold.release();
            return Ok(false);
        }
        // A close or a pause landed while that resolved (EO-615): the promise kept by the intent
        // `cancelActiveRun` persists.
        if self.held_back(Some(&agent), Some(&item_id))? {
            self.cancel_active_run(&new_id, Cancellation::RestartOnResume, None);
            self.release_run_control(&new_id);
            hold.release();
            return Ok(false);
        }
        let name = text(&agent, "name");
        let provider = text(&agent, "provider");
        if self
            .get_agent(text(&agent, "id"))?
            .is_none_or(|row| row.get("archivedAt").is_some_and(|at| !at.is_null()))
        {
            self.update_run(
                &new_id,
                json!({ "status": "cancelled", "endedAt": self.now(), "error": format!("{name} was archived before this recovery reached the \"{provider}\" backend, so nothing was started.") }),
            )?;
            self.release_run_control(&new_id);
            self.announce_run(&new_id, &item_id, "cancelled");
            self.post_comment(json!({
                "itemId": item_id,
                "runId": new_id,
                "author": { "type": "engine" },
                "kind": "note",
                "body": format!(
                    "{name} was archived while EO was picking this ticket back up after a restart, so the run it was interrupted in the middle of was not resumed after all: an archived agent is dispatched to nothing, and nothing brings one back. This ticket waits where it stands for the next agent on the \"{}\" role.",
                    text(&agent, "role")
                ),
            }))?;
            hold.release();
            return Ok(false);
        }
        if let (Some(agent_now), Some(item_now)) = (
            self.get_agent(text(&agent, "id"))?,
            self.get_item(&item_id)?,
        ) && !self.serves_project(&agent_now, &item_now)
        {
            self.update_run(
                &new_id,
                json!({ "status": "cancelled", "endedAt": self.now(), "error": format!("{name} was moved to another project before this recovery reached the \"{provider}\" backend, so nothing was started.") }),
            )?;
            self.release_run_control(&new_id);
            self.announce_run(&new_id, &item_id, "cancelled");
            let words = self.out_of_project_words(&agent_now, &item_now)?;
            let body = super::dispatch_blockers::out_of_project_recovery_note(
                &words,
                &format!(
                    "The run interrupted by the restart (attempt {})",
                    run.get("attempt").and_then(Value::as_i64).unwrap_or(1)
                ),
                text(&agent_now, "role"),
            )?;
            self.post_comment(json!({ "itemId": item_id, "runId": new_id, "author": { "type": "engine" }, "kind": "note", "body": body }))?;
            hold.release();
            return Ok(false);
        }
        // The item's files changed while that resolved (EO-703): a fresh dispatch of the same
        // work, under this recovery's claim.
        if !self.item_files_unchanged_for(run, &item_id)? {
            self.close_for_changed_files(&new_id, &item_id)?;
            let options = DispatchOptions {
                initiation_id: opt_text(run, "initiationId").map(str::to_owned),
                transition_on_success: Some(!is_manual_action(&action)),
                holding_item_lock: true,
                fresh_because: Some(item_files_changed_while_preparing(&agent)),
                ..DispatchOptions::default()
            };
            let me = self.this();
            self.spawn(async move {
                me.dispatch_run(item, agent, action, options).await;
                hold.release();
            });
            return Ok(true);
        }
        for notice in attachment["notices"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            self.post_comment(json!({ "itemId": item_id, "runId": new_id, "author": { "type": "engine" }, "kind": "note", "body": notice }))?;
        }
        let scopes = self.turn_memory_scopes(&item)?;
        let message = self.with_memory_writing(message, &agent, &scopes)?;
        let (stream, turns) = self
            .open_resumed_turn(
                &new_run,
                &item,
                &agent,
                &action,
                run,
                thread_id,
                &message,
                attachment,
                &controller,
            )
            .await?;
        let me = self.this();
        let thread_id = thread_id.to_owned();
        self.spawn(async move {
            me.run_to_completion(
                new_run,
                item,
                agent,
                action,
                stream,
                Some(thread_id),
                controller,
                turns,
            )
            .await;
            hold.release();
        });
        Ok(true)
    }

    // ── The forced restarts ──

    /// `restartableIntents()`: every forced restart but those on an archived project (EO-347),
    /// those of an agent a pause holds (EO-615), and those whose runtime is held here (EO-796).
    pub(crate) fn restartable_intents(&self) -> Outcome<Vec<Value>> {
        let shelved = super::asked::JsSet::of(&self.ask("itemsOnArchivedProjects", Vec::new())?);
        let blocked = self.seams.guards.blocked_runtimes();
        let mut restartable = Vec::new();
        for intent in self.forced_restart_intents()? {
            let item_id = text(&intent, "itemId");
            if shelved.has(&json!(item_id)) {
                continue;
            }
            let agent = self.get_agent(text(&intent, "agentId"))?;
            if self.held_back(agent.as_ref(), Some(item_id))? {
                continue;
            }
            if !blocked.is_empty()
                && let (Some(agent), Some(item)) = (&agent, self.get_item(item_id)?)
                && super::runtime_blocks::runtime_of(&self.runs_on(agent, &item))?
                    .is_some_and(|runtime| blocked.contains(&runtime))
            {
                continue;
            }
            restartable.push(intent);
        }
        Ok(restartable)
    }

    /// `clearForcedRestart(cancelledRunId)`.
    pub(crate) fn clear_forced_restart(&self, cancelled_run_id: &str) -> Outcome<()> {
        let remaining: Vec<Value> = self
            .forced_restart_intents()?
            .into_iter()
            .filter(|intent| text(intent, "cancelledRunId") != cancelled_run_id)
            .collect();
        if remaining.is_empty() {
            crate::core::repo::settings::clear_setting(&self.store, FORCED_RESTARTS_KEY)
        } else {
            crate::core::repo::settings::set_setting(
                &self.store,
                FORCED_RESTARTS_KEY,
                &Value::Array(remaining),
            )
        }
    }

    /// `letGoIfRefused(intent, initiationId)`: a refused restart's intent is forgotten, its
    /// placeholder and comment being the account of it; one turned back without a refusal keeps
    /// it.
    fn let_go_if_refused(&self, intent: &Value, initiation_id: &str) -> Outcome<()> {
        if self.already_refused(text(intent, "itemId"), initiation_id)? {
            self.clear_forced_restart(text(intent, "cancelledRunId"))?;
        }
        Ok(())
    }

    /// `restartForcedRuns()`: each restartable intent dispatched, side by side.
    pub(crate) async fn restart_forced_runs_now(&self) {
        let intents = match self.restartable_intents() {
            Ok(intents) => intents,
            Err(error) => {
                self.warn("the forced restarts could not be read", &error);
                return;
            }
        };
        let mut restarting = Vec::new();
        for intent in intents {
            let me = self.this();
            restarting.push(tokio::task::spawn_local(async move {
                if let Err(error) = me.restart_forced_run(&intent).await {
                    me.warn("a forced restart could not be dispatched", &error);
                }
            }));
        }
        for restart in restarting {
            let _ = restart.await;
        }
    }

    /// One forced restart: carried on in its own thread where it can be, else a fresh
    /// initiation, through every check a dispatch makes.
    async fn restart_forced_run(&self, intent: &Value) -> Outcome<()> {
        let cancelled = text(intent, "cancelledRunId").to_owned();
        let (Some(item), Some(agent)) = (
            self.get_item(text(intent, "itemId"))?,
            self.get_agent(text(intent, "agentId"))?,
        ) else {
            return self.clear_forced_restart(&cancelled);
        };
        // Moved to another project since its run was stopped (EO-474).
        if !self.serves_project(&agent, &item) {
            self.clear_forced_restart(&cancelled)?;
            let words = self.out_of_project_words(&agent, &item)?;
            let body = super::dispatch_blockers::out_of_project_recovery_note(
                &words,
                "The run that was stopped here",
                text(&agent, "role"),
            )?;
            self.post_comment(json!({ "itemId": item["id"], "author": { "type": "engine" }, "kind": "note", "body": body }))?;
            self.announcers.announce_item(text(&item, "id"));
            return Ok(());
        }
        let action = text(intent, "action").to_owned();
        let transition = intent
            .get("transitionOnSuccess")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let admitted: std::rc::Rc<dyn Fn()> = {
            let (me, cancelled) = (self.me.clone(), cancelled.clone());
            std::rc::Rc::new(move || {
                if let Some(me) = me.upgrade()
                    && let Err(error) = me.clear_forced_restart(&cancelled)
                {
                    me.warn("a forced restart could not be cleared", &error);
                }
            })
        };
        let stopped = self.get_run(&cancelled)?;
        let thread = match &stopped {
            Some(stopped)
                if stopped.get("threadLost").and_then(Value::as_bool) != Some(true)
                    && agent.get("archivedAt").is_none_or(Value::is_null) =>
            {
                match opt_text(stopped, "threadId") {
                    Some(thread) if self.resume_blocked_reason(stopped, &agent)?.is_none() => {
                        Some(thread.to_owned())
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let within_ceiling = match &stopped {
            Some(stopped) => {
                Self::is_system_agent(&agent)
                    || self.count_interruptions(
                        text(stopped, "itemId"),
                        text(stopped, "initiationId"),
                    )? < MAX_INTERRUPTIONS_PER_INITIATION
            }
            None => false,
        };
        let stopped_initiation = stopped
            .as_ref()
            .and_then(|stopped| opt_text(stopped, "initiationId"))
            .map(str::to_owned);
        if let (Some(stopped), Some(thread), true, Some(initiation)) =
            (&stopped, &thread, within_ceiling, &stopped_initiation)
        {
            let message = if text(intent, "interruption") == "sleep" {
                SLEEP_RESUME_MESSAGE
            } else {
                QUIT_RESUME_MESSAGE
            };
            let options = DispatchOptions {
                initiation_id: Some(initiation.clone()),
                transition_on_success: Some(transition),
                on_run_admitted: Some(admitted),
                continue_thread: Some(
                    json!({ "from": stopped, "threadId": thread, "message": message }),
                ),
                ..DispatchOptions::default()
            };
            self.dispatch_run(item, agent, action, options).await;
            return self.let_go_if_refused(intent, initiation);
        }
        // A replacement for this exact job, under a fresh initiation; or, past the ceiling, under
        // its own, so the ceiling's refusal answers it.
        let initiation = match (&stopped, within_ceiling, &stopped_initiation) {
            (Some(_), false, Some(initiation)) => initiation.clone(),
            _ => format!("forced-restart:{cancelled}"),
        };
        let options = DispatchOptions {
            initiation_id: Some(initiation.clone()),
            transition_on_success: Some(transition),
            on_run_admitted: Some(admitted),
            ..DispatchOptions::default()
        };
        self.dispatch_run(item, agent, action, options).await;
        self.let_go_if_refused(intent, &initiation)
    }
}
