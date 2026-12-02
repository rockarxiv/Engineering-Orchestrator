//! A run from its opened turn to its end (`runSupervisor.ts:4952-7302`, `:12029-12117`):
//! `runToCompletion`, `driveToCompletion`, `validateResult`, `settleItem`, `routeOnResult`,
//! `postArtifacts`, the learning review's decision, and the cancel.
//!
//! **Invariant 1.** The item moves only through the record's `applyTransition`, the store's
//! `transitionItem`. **Invariant 5.** A result is held to its action's schema (asked of the
//! registry the pack folds) whatever the agent claims, and a wrong one is sent back with the
//! errors, twice, before EO stops and says so. **Invariant 8.** Every way a run ends that leaves
//! the item where it was is a comment: the guard's escalation, the run's failure, the stop a
//! person asked for. **Invariant 9.** An escalation ends the run: the turn is let go, not held
//! waiting on a person.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::dispatch::RunTurns;
use super::run_supervisor::{
    ASSIST_ACTION, Active, Cancellation, MAX_RESULT_VALIDATION_RETRIES, Supervisor, opt_text, text,
};
use super::side_call_slots::AbortController;
use super::stream::{StreamContext, StreamOutcome, StreamThrow};
use super::usage_tally::{ThreadRunUsage, UsageTally, session_total_before};
use crate::core::providers::client::{HostTurn, TurnError, TurnOptions};
use crate::core::providers::engine::BuiltProvider;
use crate::core::store::run_events::RunEventBuffer;
use crate::core::store::{Outcome, Thrown};
use crate::core::unported::Deps;

/// What `validateResult` answers.
pub enum Validation {
    Clarification(Value),
    Value(Value),
    Refused(String),
}

impl Supervisor {
    /// `validateResult(item, action, raw, role, runId)`: a clarification, the parsed value, or the
    /// errors. The schema is the registry's (the pack's fold), asked of it.
    pub(crate) async fn validate_result(
        &self,
        item: &Value,
        action: &str,
        raw: &Value,
        role: &Value,
        run_id: &str,
    ) -> Outcome<Validation> {
        if let Some(clarification) =
            core_schemas_clarification_rs::port::as_clarification(raw.clone()).map_err(Thrown)?
        {
            return Ok(Validation::Clarification(clarification));
        }
        let parsed = self
            .pack(
                "registry",
                "validateActionResult",
                json!({ "itemId": text(item, "id"), "action": action, "raw": raw, "role": role, "runId": run_id }),
            )
            .await?;
        if parsed.get("ok").and_then(Value::as_bool) != Some(true) {
            return Ok(Validation::Refused(text(&parsed, "error").to_owned()));
        }
        // A conversation's answer is held to what its schema cannot see (S11, `assistant.rs`).
        if (action == ASSIST_ACTION || action == "scenario")
            && let Some(problem) = self
                .conversation_result_problem(item, action, &parsed["value"], run_id)
                .await?
        {
            return Ok(Validation::Refused(problem));
        }
        Ok(Validation::Value(parsed["value"].clone()))
    }

    /// `runToCompletion(...)`: the run driven to its end, then its learning review, with its slot
    /// counted until both are done (EO-479).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn run_to_completion(
        &self,
        run: Value,
        item: Value,
        agent: Value,
        action: String,
        stream: Result<HostTurn, String>,
        thread_id: Option<String>,
        controller: AbortController,
        turns: RunTurns,
    ) {
        let run_id = text(&run, "id").to_owned();
        let item_id = text(&item, "id").to_owned();
        self.slots.drive(&run_id, &item_id);
        if let Err(error) = self
            .drive_to_completion(
                &run, &item, &agent, &action, stream, thread_id, controller, &turns,
            )
            .await
        {
            self.warn(&format!("run {run_id} could not be finished"), &error);
        }
        if let Err(error) = self.close_abandoned_run(&run_id, &item_id) {
            self.warn("an abandoned run could not be closed", &error);
        }
        // Its staging areas; what it froze stays (EO-813).
        self.release_module_staging(&run_id);
        {
            let mut state = self.state.borrow_mut();
            state.last_known_thread_ids.remove(&run_id);
            state.run_activity.remove(&run_id);
        }
        self.settle_skill_usage(&run_id);
        self.state.borrow_mut().run_skills.remove(&run_id);
        if action != ASSIST_ACTION {
            self.review_after_run(&run_id, &item, &agent, &action, &turns)
                .await;
        }
        self.archive_after_run(&item);
        self.slots.driven(&run_id);
        if action == ASSIST_ACTION {
            self.seams.assistant.chat_turn_ended();
            self.seams.reviews.chat_turn_ended();
        }
        if !self.slots.holds(&item_id) {
            self.slots.poke();
            self.notify_state_change(false);
        }
    }

    /// The buffer's flush timer: every `flushIntervalMs` while the run is in flight.
    fn arm_flush(&self, buffer: &Rc<RefCell<RunEventBuffer>>, disposed: &Rc<Cell<bool>>) {
        let interval = buffer.borrow().flush_interval_ms();
        let timers = Arc::clone(&self.timers);
        let me = self.this();
        let (buffer, disposed) = (Rc::clone(buffer), Rc::clone(disposed));
        tokio::task::spawn_local(async move {
            loop {
                timers.sleep(interval).await;
                if disposed.get() {
                    return;
                }
                let busy = me.busy();
                if let Err(error) = buffer.borrow_mut().tick(&me.store) {
                    me.warn("a run's events could not be written", &error);
                }
                drop(busy);
            }
        });
    }

    /// `driveToCompletion(...)`.
    #[allow(clippy::too_many_arguments)]
    async fn drive_to_completion(
        &self,
        run: &Value,
        item: &Value,
        agent: &Value,
        action: &str,
        initial: Result<HostTurn, String>,
        initial_thread_id: Option<String>,
        controller: AbortController,
        turns: &RunTurns,
    ) -> Outcome<()> {
        let run_id = text(run, "id").to_owned();
        let item_id = text(item, "id").to_owned();
        let buffer = Rc::new(RefCell::new(RunEventBuffer::new(&json!({}))));
        let disposed = Rc::new(Cell::new(false));
        // Claimed already where a resume claimed it before its awaits (`claimRunControl`, S7):
        // the same claim, now with its turn and buffer.
        self.state
            .borrow_mut()
            .active
            .retain(|(id, _)| *id != run_id);
        self.state.borrow_mut().active.push((
            run_id.clone(),
            Active {
                controller: controller.clone(),
                stream: initial.as_ref().ok().cloned(),
                buffer: Some(Rc::clone(&buffer)),
                restart_intent: json!({
                    "cancelledRunId": run_id,
                    "itemId": item_id,
                    "agentId": agent["id"],
                    "action": action,
                    "transitionOnSuccess": turns.transition_on_success != Some(false),
                }),
            },
        ));
        self.arm_flush(&buffer, &disposed);

        // The wall-clock guard (`wallClockTimeoutMs`), but for the system agent.
        let guards = self.read_guards()?;
        let wall = guards["wallClockTimeoutMs"].as_u64().unwrap_or(0);
        if wall > 0 && !Self::is_system_agent(agent) {
            let me = self.this();
            let (timers, id, timeout) =
                (Arc::clone(&self.timers), run_id.clone(), controller.clone());
            tokio::task::spawn_local(async move {
                timers.sleep(wall).await;
                if !me.is_active(&id) {
                    return;
                }
                me.state
                    .borrow_mut()
                    .guard_trip_reasons
                    .insert(id, format!("Wall-clock timeout of {wall}ms exceeded."));
                timeout.abort();
            });
        }

        self.state.borrow_mut().run_activity.insert(
            run_id.clone(),
            json!({ "lastAt": self.now(), "events": 0, "agentName": agent["name"], "systemAgent": Self::is_system_agent(agent) }),
        );
        let thread_id = Rc::new(RefCell::new(initial_thread_id.clone()));
        if let Some(thread) = &initial_thread_id {
            self.state
                .borrow_mut()
                .last_known_thread_ids
                .insert(run_id.clone(), thread.clone());
        }
        let earlier = match &initial_thread_id {
            Some(thread) => {
                let history = self.usage_history(thread, &run_id)?;
                session_total_before(&history)
            }
            None => None,
        };
        let usage = RefCell::new(UsageTally::new(earlier));
        let unpriced_noted = Cell::new(false);
        let push_buffer = RefCell::new(0usize);
        let last_push_at = Cell::new(0i64);
        let flush_push = || {
            if std::mem::take(&mut *push_buffer.borrow_mut()) > 0 {
                self.store.push("runs:progress", json!({ "runId": run_id }));
            }
        };
        let push_event = |_: &Value| {
            *push_buffer.borrow_mut() += 1;
            let now = self.now();
            if now - last_push_at.get() >= self.options.push_throttle_ms {
                flush_push();
                last_push_at.set(now);
            }
        };
        let on_thread_id = |id: &str| -> Outcome<()> {
            let differs = thread_id.borrow().as_deref() != Some(id);
            let row_differs = self
                .get_run(&run_id)?
                .is_none_or(|row| opt_text(&row, "threadId") != Some(id));
            if differs || row_differs {
                self.update_run(&run_id, json!({ "threadId": id }))?;
            }
            *thread_id.borrow_mut() = Some(id.to_owned());
            self.state
                .borrow_mut()
                .last_known_thread_ids
                .insert(run_id.clone(), id.to_owned());
            Ok(())
        };
        let on_usage = |event: &Value| -> Outcome<()> {
            let recorded = usage.borrow_mut().record(event);
            if recorded {
                let (totals, session) = {
                    let usage = usage.borrow();
                    (usage.totals().to_json(), usage.session_total())
                };
                let mut patch = totals;
                if let Some(total) = session {
                    let total = total.to_json();
                    patch["sessionTokensIn"] = total["tokensIn"].clone();
                    patch["sessionTokensOut"] = total["tokensOut"].clone();
                    patch["sessionCacheReadTokens"] = total["cacheReadTokens"].clone();
                    patch["sessionCacheWriteTokens"] = total["cacheWriteTokens"].clone();
                    patch["sessionCostCents"] = total["costCents"].clone();
                }
                self.update_run(&run_id, patch)?;
            }
            if let Some(unpriced) = event.get("unpriced").filter(|unpriced| !unpriced.is_null())
                && !unpriced_noted.replace(true)
            {
                let body = format!(
                    "{} ran on {}, which EO has no price for, so what this run cost is not known and no budget can count it.",
                    text(agent, "name"),
                    text(unpriced, "model")
                );
                self.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "kind": "note", "body": body }))?;
            }
            Ok(())
        };
        // The refusals standing against this run (EO-172), across every turn of it, and each
        // reading on the rail's Usage block (EO-896).
        let refusals = RefCell::new(super::quota_refusals::QuotaRefusals::default());
        let on_quota = |event: &Value| {
            refusals.borrow_mut().record(event);
            self.seams.guards.quota(event);
        };
        // The refusal a turn that came back with nothing usable ran into (`limitReached`).
        let mut limited: Option<Value> = None;
        let expected = turns.tool_server_names.clone();
        let role = self.defining_role(item, agent);

        let mut validated: Option<Value> = None;
        let mut asked_for: Option<Value> = None;
        let mut retries = 0;
        let mut stream = initial;
        let outcome: Result<StreamOutcome, StreamThrow> = loop {
            let turn = match &stream {
                Ok(turn) => turn.clone(),
                // `refusedTurn(reason)`: a sandbox that cannot start ends the turn as a guard.
                Err(refusal) => break Ok(StreamOutcome::GuardTripped(refusal.clone())),
            };
            let context = StreamContext {
                signal: controller.signal(),
                run_id: &run_id,
                buffer: Rc::clone(&buffer),
                item,
                agent,
                action,
                expected_servers: &expected,
                on_thread_id: &on_thread_id,
                on_usage: &on_usage,
                on_quota: &on_quota,
                push_event: &push_event,
            };
            let said = self.process_stream(&turn, &context).await;
            // Leaving the read early hands the turn back (`for await`'s `return()`): its
            // processes end, its stdin closed. An escalated turn is let go where the run is
            // parked (`end_escalated_run`, invariant 9).
            // A turn handed on after its `result` to be read for its suggested reply (EO-809)
            // is not the run's to let go of.
            if said.is_ok()
                && !matches!(said, Ok(StreamOutcome::Escalated))
                && !self.seams.assistant.handed_on(&turn)
            {
                let _ = turn.return_turn().await;
            }
            self.live_drafts.end_turn(&run_id);
            let mut said = match said {
                Ok(said) => said,
                Err(thrown) => break Err(thrown),
            };
            if let StreamOutcome::Ended(Some(final_text)) = &said
                && matches!(
                    self.validate_result(item, action, &json!(final_text), &role, &run_id)
                        .await?,
                    Validation::Value(_) | Validation::Clarification(_)
                )
            {
                said = StreamOutcome::Result(json!(final_text));
            }
            // A limit was reached and the turn came back with nothing usable (EO-172): asking
            // again cannot help, and what the item needs told is the limit.
            #[expect(clippy::cast_precision_loss, reason = "a wall time in milliseconds")]
            let blocking = refusals.borrow().blocking(self.now() as f64);
            if blocking.is_some()
                && matches!(said, StreamOutcome::Ended(_) | StreamOutcome::Error { .. })
            {
                limited = blocking;
                break Ok(said);
            }
            let StreamOutcome::Result(data) = &said else {
                break Ok(said);
            };
            match self
                .validate_result(item, action, data, &role, &run_id)
                .await?
            {
                Validation::Clarification(clarification) => {
                    asked_for = Some(clarification);
                    break Ok(said);
                }
                Validation::Value(value) => {
                    validated = Some(value);
                    break Ok(said);
                }
                Validation::Refused(error) => {
                    // Half a result a full window cut off fails its schema for a reason that has
                    // nothing to do with the schema: not corrected against the spent allowance.
                    if blocking.is_some() {
                        limited = blocking;
                        break Ok(said);
                    }
                    let thread = thread_id.borrow().clone();
                    if retries < MAX_RESULT_VALIDATION_RETRIES
                        && let Some(thread) = thread
                    {
                        if controller.signal().aborted() {
                            break Err(StreamThrow::Aborted);
                        }
                        if self.held_back(Some(agent), None)? {
                            break Ok(StreamOutcome::Error {
                                message: "paused".into(),
                                retryable: true,
                            });
                        }
                        retries += 1;
                        usage.borrow_mut().commit();
                        let correction = self.with_memory_writing(
                            &format!("{error}\n\nPlease return a corrected result that matches the schema."),
                            agent,
                            &self.turn_memory_scopes(item)?,
                        )?;
                        let mut options = self
                            .correction_options(run, item, agent, action, turns, &controller)
                            .await?;
                        let provider = self.provider_for(agent).await?;
                        stream = self.open_turn(&turns.attachment, || {
                            self.open_suggesting(item, agent, &run_id, &mut options, |options| {
                                match &provider {
                                    BuiltProvider::Claude(provider) => {
                                        provider.resume(&thread, &correction, options)
                                    }
                                    BuiltProvider::Codex(provider) => {
                                        provider.resume(&thread, &correction, options)
                                    }
                                }
                            })
                        });
                        if let Some(active) = self
                            .state
                            .borrow_mut()
                            .active
                            .iter_mut()
                            .find(|(id, _)| *id == run_id)
                        {
                            active.1.stream = stream.as_ref().ok().cloned();
                        }
                        continue;
                    }
                    break Ok(StreamOutcome::GuardTripped(format!(
                        "The \"{action}\" result still failed validation after {retries} correction attempt(s), so this run stopped rather than acting on it.\n\n{error}"
                    )));
                }
            }
        };
        flush_push();
        let _busy = self.busy();
        disposed.set(true);
        let finish = |me: &Self| -> Outcome<()> {
            let buffer =
                std::mem::replace(&mut *buffer.borrow_mut(), RunEventBuffer::new(&json!({})));
            buffer.dispose(&me.store)?;
            me.live_drafts.clear(&run_id);
            me.state.borrow_mut().active.retain(|(id, _)| *id != run_id);
            Ok(())
        };
        let thread = thread_id.borrow().clone();
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(thrown) => {
                finish(self)?;
                let guard_reason = self.state.borrow_mut().guard_trip_reasons.remove(&run_id);
                let forced = self.take_forced_cancellation(&run_id);
                let survivor = match &thrown {
                    StreamThrow::Turn(TurnError::TurnNotEnded { pids, detail, .. }) => {
                        Some((pids.clone(), detail.clone()))
                    }
                    _ => None,
                };
                let written_off = survivor.is_some() && thread.is_some();
                let stopped =
                    matches!(thrown, StreamThrow::Aborted) || controller.signal().aborted();
                let with_thread = |mut patch: Value| {
                    patch["threadId"] = json!(thread);
                    if written_off {
                        patch["threadLost"] = json!(true);
                    }
                    patch
                };
                if survivor.is_some() && !forced && !stopped {
                    let message = turn_message(&thrown);
                    self.update_run(
                        &run_id,
                        with_thread(
                            json!({ "status": "failed", "error": message, "endedAt": self.now() }),
                        ),
                    )?;
                    self.announce_run(&run_id, &item_id, "failed");
                } else if forced {
                    if survivor.is_some() {
                        self.update_run(&run_id, with_thread(json!({})))?;
                    }
                } else if stopped && guard_reason.is_some() {
                    let reason = guard_reason.unwrap_or_default();
                    self.update_run(&run_id, with_thread(json!({ "status": "awaiting_input", "error": reason, "endedAt": self.now() })))?;
                    self.post_guard_escalation(&item_id, &run_id, &reason)?;
                    self.announce_run(&run_id, &item_id, "awaiting_input");
                } else if stopped {
                    self.update_run(
                        &run_id,
                        with_thread(json!({ "status": "cancelled", "endedAt": self.now() })),
                    )?;
                    self.announce_run(&run_id, &item_id, "cancelled");
                } else if matches!(thrown, StreamThrow::Turn(TurnError::ThreadNotFound { .. }))
                    && thread.is_some()
                {
                    // The backend has no such session (EO-93): written off, and the work
                    // started again on a fresh thread (S7).
                    let dead = thread.clone().unwrap_or_default();
                    self.carry_on_without_the_thread(
                        &run_id,
                        item,
                        agent,
                        action,
                        &dead,
                        turns.transition_on_success,
                    )
                    .await?;
                } else if let Some(report) = self.ran_out_of_memory(&run_id).await {
                    // A CLI the run's scope stopped for running out of memory (EO-738, S8).
                    self.end_out_of_memory(
                        &run_id,
                        item,
                        Some(agent),
                        action,
                        thread.as_deref(),
                        &report,
                    )?;
                } else {
                    // `String(error)` on the row, the message alone in the thread (S9).
                    let message = turn_message(&thrown);
                    self.update_run(&run_id, json!({ "status": "failed", "error": turn_string(&thrown), "endedAt": self.now(), "threadId": thread }))?;
                    self.post_run_failure(&item_id, &run_id, &message)?;
                    self.announce_run(&run_id, &item_id, "failed");
                }
                if let Some((pids, _)) = survivor {
                    let message = turn_message(&thrown);
                    let pids: Vec<String> = pids.iter().map(ToString::to_string).collect();
                    let which = if pids.is_empty() {
                        String::new()
                    } else {
                        format!(" — it is process {} on this machine", pids.join(", "))
                    };
                    self.post_run_failure(
                        &item_id,
                        &run_id,
                        &format!(
                            "{message}\n\nEO could not confirm that {}'s process has stopped, so it has not opened another turn on this conversation and will not resume it: the next run starts a fresh one. If the process is still running it may still be working in the run's workspace{which}; stop it before carrying the work on.",
                            text(agent, "name")
                        ),
                    )?;
                }
                return Ok(());
            }
        };
        self.state.borrow_mut().guard_trip_reasons.remove(&run_id);
        finish(self)?;
        if self.take_forced_cancellation(&run_id) {
            if let (StreamOutcome::Escalated, Ok(turn)) = (&outcome, &stream) {
                let _ = turn.return_turn().await;
            }
            return Ok(());
        }
        if let Some(quota) = limited {
            self.seams.guards.limit_reached(json!({ "runId": run_id, "item": item, "agent": agent, "threadId": thread, "quota": quota }));
            return Ok(());
        }
        let now = self.now();
        match outcome {
            StreamOutcome::Escalated => {
                self.end_escalated_run(stream.as_ref().ok(), &run_id, &item_id, thread)
                    .await?;
            }
            StreamOutcome::Error { message, retryable } => {
                // Out of memory first (EO-738, S8): the backend's word on retrying is about its
                // own error.
                let out_of_memory = if message == "paused" && retryable {
                    None
                } else {
                    self.ran_out_of_memory(&run_id).await
                };
                if let Some(report) = out_of_memory {
                    self.end_out_of_memory(
                        &run_id,
                        item,
                        Some(agent),
                        action,
                        thread.as_deref(),
                        &report,
                    )?;
                } else if message == "paused" && retryable {
                    self.update_run(&run_id, json!({ "status": "failed", "error": "paused before starting a provider retry", "endedAt": now, "threadId": thread }))?;
                    self.announce_run(&run_id, &item_id, "failed");
                } else if !retryable {
                    let reason = format!(
                        "{} was stopped by an error its backend reports as not retryable, so this was not tried again:\n\n{message}\n\nReply to try again.",
                        text(agent, "name")
                    );
                    self.update_run(&run_id, json!({ "status": "awaiting_input", "error": message, "endedAt": now, "threadId": thread }))?;
                    self.post_guard_escalation(&item_id, &run_id, &reason)?;
                    self.announce_run(&run_id, &item_id, "awaiting_input");
                } else {
                    self.update_run(&run_id, json!({ "status": "failed", "error": message, "endedAt": now, "threadId": thread }))?;
                    self.post_run_failure(&item_id, &run_id, &message)?;
                    self.announce_run(&run_id, &item_id, "failed");
                }
            }
            StreamOutcome::Result(data) => {
                if let Some(asked) = asked_for {
                    crate::core::roles::posters::post_clarification_questions(
                        &self.store,
                        item,
                        text(agent, "id"),
                        &run_id,
                        &asked,
                    )?;
                    self.update_run(
                        &run_id,
                        json!({ "status": "awaiting_input", "endedAt": now, "threadId": thread }),
                    )?;
                    self.announce_run(&run_id, &item_id, "awaiting_input");
                    return Ok(());
                }
                let parsed = validated.unwrap_or(Value::Null);
                self.settle_result(run, item, agent, action, data, parsed, thread, turns)
                    .await?;
            }
            StreamOutcome::Ended(_) => {
                self.update_run(&run_id, json!({ "status": "failed", "error": "provider stream ended without a result", "endedAt": now, "threadId": thread }))?;
                let stands = self.where_the_item_stands(&item_id)?;
                self.post_run_failure(
                    &item_id,
                    &run_id,
                    &format!("This run ended without a usable result, so nothing the agent did has been applied. {stands}"),
                )?;
                self.announce_run(&run_id, &item_id, "failed");
            }
            StreamOutcome::SignedOut(message) => {
                self.seams.guards.signed_out(json!({ "runId": run_id, "item": item, "agent": agent, "threadId": thread, "message": message }));
            }
            StreamOutcome::GuardTripped(reason) => {
                self.update_run(&run_id, json!({ "status": "awaiting_input", "error": reason, "endedAt": now, "threadId": thread }))?;
                self.post_guard_escalation(&item_id, &run_id, &reason)?;
                self.announce_run(&run_id, &item_id, "awaiting_input");
            }
        }
        Ok(())
    }

    /// The successful result's half of `driveToCompletion`: the workspace's checks, the row, the
    /// pack's posts and the move.
    #[allow(clippy::too_many_arguments)]
    async fn settle_result(
        &self,
        run: &Value,
        item: &Value,
        agent: &Value,
        action: &str,
        raw: Value,
        parsed: Value,
        thread: Option<String>,
        turns: &RunTurns,
    ) -> Outcome<()> {
        let run_id = text(run, "id").to_owned();
        let item_id = text(item, "id").to_owned();
        let parsed = self.memory_use_held_to_delivery(&run_id, &item_id, thread.as_deref(), parsed);
        let persisted = json!({ "raw": raw, "parsed": parsed });
        let checks = self
            .check_workspace(run, item, action, &parsed, "succeeded", &agent["role"])
            .await?;
        let checks = checks.as_array().cloned().unwrap_or_default();
        let verification = evidence_of(&checks);
        if let Some(blocked) = checks.iter().find(|check| {
            check.get("blocks").and_then(Value::as_bool) == Some(true)
                && check.get("passed").and_then(Value::as_bool) != Some(true)
        }) {
            // G-02: a claim that fails verification does not move the item (S8).
            let mut failed = json!({
                "status": "failed",
                "result": persisted,
                "checks": kept_checks(&checks),
                "error": blocked["describes"],
                "endedAt": self.now(),
                "threadId": thread,
            });
            if let Some(verification) = &verification {
                failed["verification"] = verification.clone();
            }
            self.update_run(&run_id, failed)?;
            let body = blocked
                .get("comment")
                .filter(|comment| !comment.is_null())
                .unwrap_or(&blocked["describes"])
                .clone();
            self.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "kind": "rejection", "body": body }))?;
            // Unless the pipeline has somewhere for a failed verification to go (EO-297): a
            // blocking check is a verifier's, so the kind verifies this action.
            let step = self.step_for_item(item)?;
            let failed_to = match &step {
                Some(step) => {
                    let destination = self.route_on_result(item, step, "verification_failed")?;
                    if destination.get("stepId") == step.get("id") {
                        Value::Null
                    } else {
                        destination
                    }
                }
                None => Value::Null,
            };
            if !failed_to.is_null() && turns.transition_on_success != Some(false) {
                let refused = {
                    let (answers, store) = self.deps();
                    super::route_result::hand_off_refusal(
                        Deps::new(store, &answers),
                        item,
                        &failed_to,
                    )?
                };
                let refused = match refused {
                    Some(refused) => Some(refused),
                    None => self.hand_off_module_refusal(item, &failed_to).await?,
                };
                if let Some(refused) = refused {
                    self.update_run(&run_id, json!({ "status": "awaiting_input", "error": refused, "endedAt": self.now(), "threadId": thread }))?;
                    self.announce_run(&run_id, &item_id, "awaiting_input");
                    return Ok(());
                }
                self.record.apply_transition(
                    &self.store,
                    &json!({
                        "itemId": item_id,
                        "toStepId": failed_to["stepId"],
                        "toPipelineId": failed_to["pipelineId"],
                        "actor": agent["id"],
                        "runId": run_id,
                        "reason": "verification failed",
                        "resultKey": failed_to.get("resultKey").cloned().unwrap_or(Value::Null),
                    }),
                )?;
                self.settle_item(item, text(&failed_to, "stepId")).await?;
            }
            self.announce_run(&run_id, &item_id, "failed");
            return Ok(());
        }
        let mut patch = json!({
            "status": "succeeded",
            "result": persisted,
            "checks": kept_checks(&checks),
            "endedAt": self.now(),
            "threadId": thread,
        });
        if let Some(verification) = verification {
            patch["verification"] = verification;
        }
        self.update_run(&run_id, patch)?;
        let role = self.defining_role(item, agent);
        let defined = self
            .pack(
                "registry",
                "definedActionFor",
                json!({ "itemId": item_id, "role": role, "action": action }),
            )
            .await?;
        if defined.as_bool() == Some(true)
            && let Some(summary) =
                core_schemas_actiondefinition_rs::port::action_answer_summary(parsed.clone())
                    .map_err(Thrown)?
        {
            self.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "agent", "agentId": agent["id"] }, "kind": "note", "body": summary }))?;
        }
        self.pack(
            "pack",
            "onRunSucceeded",
            json!({ "itemId": item_id, "agentId": agent["id"], "action": action, "parsedResult": parsed, "runId": run_id }),
        )
        .await?;
        self.report_plan_mode_skipped(item, action, &role).await?;
        self.post_check_notes(item, &checks, false)?;
        self.post_artifacts(run, item, agent, action, &parsed)
            .await?;
        if turns.transition_on_success == Some(false) {
            self.announce_run(&run_id, &item_id, "succeeded");
            return Ok(());
        }
        let Some(current) = self.step_for_item(item)? else {
            self.announce_run(&run_id, &item_id, "succeeded");
            return Ok(());
        };
        let destination = self
            .next_state_for(&current, &parsed, action, item, &role)
            .await?;
        if let Some(park) = destination.get("park").and_then(Value::as_str) {
            self.update_run(&run_id, json!({ "status": "awaiting_input", "error": park, "endedAt": self.now(), "threadId": thread }))?;
            self.announce_run(&run_id, &item_id, "awaiting_input");
            return Ok(());
        }
        if !destination.is_null() {
            // `syncIndexAtHandover`: the pack's index brought up to date before the next step.
            self.pack(
                "kinds",
                "syncIndexAtHandover",
                json!({ "itemId": item_id, "runId": run_id, "attachment": turns.attachment }),
            )
            .await?;
            if let Some(refused) = self.hand_off_module_refusal(item, &destination).await? {
                self.update_run(&run_id, json!({ "status": "awaiting_input", "error": refused, "endedAt": self.now(), "threadId": thread }))?;
                self.announce_run(&run_id, &item_id, "awaiting_input");
                return Ok(());
            }
            self.record.apply_transition(
                &self.store,
                &json!({
                    "itemId": item_id,
                    "toStepId": destination["stepId"],
                    "toPipelineId": destination["pipelineId"],
                    "actor": agent["id"],
                    "runId": run_id,
                    "reason": "run succeeded",
                    "resultKey": destination.get("resultKey").cloned().unwrap_or(Value::Null),
                }),
            )?;
            self.settle_item(item, text(&destination, "stepId")).await?;
            self.report_queued_messages_handed_on(&run_id, item, text(agent, "name"))?;
        }
        self.announce_run(&run_id, &item_id, "succeeded");
        Ok(())
    }

    /// `handOffModuleRefusal(db, item, destination, enter)` before the move: a move on the same
    /// pipeline enters at once; one to another pipeline is held to its module entry rules, the
    /// door run until each has its verdict (the backend's `moduleEntryRefusal`, F1b), the item
    /// read afresh on every round. `None` lets the caller make the move, with nothing awaited
    /// between the last judgement and it; a refusal asks the person and is the reason to park on.
    pub(crate) async fn hand_off_module_refusal(
        &self,
        item: &Value,
        destination: &Value,
    ) -> Outcome<Option<String>> {
        let pipeline = destination
            .get("pipelineId")
            .filter(|pipeline| !pipeline.is_null());
        let same = pipeline.is_none_or(|pipeline| Some(pipeline) == item.get("pipelineId"));
        let trial = item.get("trialAt").is_some_and(|at| !at.is_null())
            || item.get("previewAt").is_some_and(|at| !at.is_null());
        if same || trial {
            return Ok(None);
        }
        // A pipeline with no `module` entry rule runs no check at its door (`withModuleEntryChecks`),
        // and its data rules were judged already (`handOffRefusal`), so the item enters.
        let pipeline = pipeline
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let module_rules: i64 = self.store.read(|connection| {
            connection.query_row(
                "SELECT count(*) FROM pipelines, json_each(pipelines.entry_rules) r WHERE pipelines.id = ?1 \
                 AND json_valid(pipelines.entry_rules) AND json_type(pipelines.entry_rules) = 'array' \
                 AND json_extract(r.value, '$.kind') = 'module'",
                [&pipeline],
                |row| row.get(0),
            )
        })?;
        if module_rules == 0 {
            return Ok(None);
        }
        let step_id = destination
            .get("stepId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let item_id = item
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let store = Rc::clone(&self.store);
        let fallback = Rc::new(item.clone());
        let refused = crate::core::channels::entry::with_module_entry_checks(
            Rc::clone(&self.store),
            Rc::new(crate::core::channels::entry::DataRulesOnly),
            Rc::clone(&self.seams.pack),
            move |doors| {
                let store = Rc::clone(&store);
                let fallback = Rc::clone(&fallback);
                let (item_id, pipeline, step_id) =
                    (item_id.clone(), pipeline.clone(), step_id.clone());
                async move {
                    let current = store
                        .read(|connection| {
                            crate::core::store::items::get_item(connection, &item_id)
                        })?
                        .unwrap_or_else(|| (*fallback).clone());
                    crate::core::channels::moves::item_entry_refusal(
                        &store,
                        doors.as_ref(),
                        "route",
                        &current,
                        &pipeline,
                        &step_id,
                    )
                }
            },
        )
        .await?;
        match refused {
            None => Ok(None),
            Some(refused) => {
                let (answers, store) = self.deps();
                super::route_result::park_refused_hand_off(
                    crate::core::unported::Deps::new(store, &answers),
                    item,
                    &refused,
                )
                .map(Some)
            }
        }
    }

    /// `nextStateFor(currentStep, steps, parsedResult, action, item, role)`: the pack's reading of
    /// a result where its meaning of the action is in force, else the route of the result key.
    pub(crate) async fn next_state_for(
        &self,
        current: &Value,
        parsed: &Value,
        action: &str,
        item: &Value,
        role: &Value,
    ) -> Outcome<Value> {
        let claimed = self
            .pack(
                "registry",
                "resolveNextState",
                json!({ "currentStepId": current["id"], "parsedResult": parsed, "action": action, "itemId": item["id"], "role": role }),
            )
            .await?;
        if claimed.get("claimed").and_then(Value::as_bool) == Some(true) {
            return Ok(claimed["next"].clone());
        }
        let steps = self.ask("listPipelineSteps", Vec::new())?;
        let steps = steps.as_array().cloned().unwrap_or_default();
        let key = self.preview_aware_result_key(parsed, current, item)?;
        let (answers, store) = self.deps();
        super::route_result::route_result(
            Deps::new(store, &answers),
            current,
            &steps,
            &json!(key),
            item,
        )
    }

    /// `previewAwareResultKey(parsedResult, currentStep, item)`.
    fn preview_aware_result_key(
        &self,
        parsed: &Value,
        current: &Value,
        item: &Value,
    ) -> Outcome<String> {
        if let Some(reported) = parsed.get("result").and_then(Value::as_str) {
            return Ok(reported.to_owned());
        }
        if item.get("previewAt").is_none_or(Value::is_null) {
            return Ok(super::route_result::reported_result_key(parsed));
        }
        let graph = self.ask("graphForItem", vec![item.clone()])?;
        let declared = graph["routes"]
            .as_array()
            .and_then(|routes| {
                routes
                    .iter()
                    .find(|route| route.get("fromStepId") == current.get("id"))
            })
            .and_then(|route| opt_text(route, "resultKey"));
        Ok(declared.map_or_else(
            || super::route_result::reported_result_key(parsed),
            str::to_owned,
        ))
    }

    /// `routeOnResult(item, step, resultKey)`: the step one named result routes to, where the
    /// pipeline says (EO-77, EO-297); `null` otherwise.
    pub fn route_on_result(&self, item: &Value, step: &Value, result_key: &str) -> Outcome<Value> {
        let bound = self.ask("boundGraphForItem", vec![item.clone()])?;
        let routes = match bound.get("routes") {
            Some(routes) if !bound.is_null() => routes.clone(),
            _ => self.ask("listRoutesForPipeline", vec![step["pipelineId"].clone()])?,
        };
        let routed = routes.as_array().is_some_and(|routes| {
            routes.iter().any(|route| {
                route.get("fromStepId") == step.get("id") && text(route, "resultKey") == result_key
            })
        });
        if !routed {
            return Ok(Value::Null);
        }
        let steps = self.ask("listPipelineSteps", Vec::new())?;
        let steps = steps.as_array().cloned().unwrap_or_default();
        let (answers, store) = self.deps();
        let outcome = super::route_result::route_result(
            Deps::new(store, &answers),
            step,
            &steps,
            &json!(result_key),
            item,
        )?;
        Ok(
            if outcome.get("stepId").is_some() && outcome.get("park").is_none() {
                outcome
            } else {
                Value::Null
            },
        )
    }

    /// `settleItem(item, nextStateId)`: an item that reached a terminal step lets its workspace
    /// go.
    pub(crate) async fn settle_item(&self, item: &Value, next_step_id: &str) -> Outcome<()> {
        let moved = self
            .get_item(text(item, "id"))?
            .unwrap_or_else(|| item.clone());
        let mut at = json!({ "pipelineId": moved["pipelineId"], "stepId": next_step_id, "pipelineVersionId": moved["pipelineVersionId"] });
        if let Some(fields) = at.as_object_mut() {
            fields.insert("id".into(), moved["id"].clone());
        }
        let Some(step) = self.step_for_item(&at)? else {
            return Ok(());
        };
        if step.get("isTerminal").and_then(Value::as_bool) != Some(true) {
            return Ok(());
        }
        if let Some(root) = &self.options.tool_directory_root {
            crate::core::providers::plugin_directory::release_item_tool_directories(
                root,
                text(item, "id"),
            );
        }
        let slug = self.kind_slug(item)?;
        let released = match self.core_kind(&slug) {
            Some(kind) => {
                let (answers, store) = self.deps();
                kind.release(Deps::new(store, &answers), &super::builtins::ReleaseRequest::Settled { item, step: &step })
            }
            None => self
                .pack("kinds", "release", json!({ "slug": slug, "what": "settled", "itemId": text(item, "id"), "stepId": step["id"] }))
                .await,
        };
        match released {
            Ok(released) => {
                if let Some(kept) = opt_text(&released, "keptReason") {
                    self.post_comment(json!({ "itemId": text(item, "id"), "author": { "type": "engine" }, "kind": "note", "body": kept }))?;
                }
            }
            Err(error) => {
                self.post_comment(json!({
                    "itemId": text(item, "id"),
                    "author": { "type": "engine" },
                    "kind": "note",
                    "body": format!("Could not release this ticket's workspace: {error}"),
                }))?;
            }
        }
        Ok(())
    }

    /// `checkWorkspace(run, item, action, result, ended, role)`: what the workspace says of the
    /// run (invariant 5).
    pub(crate) async fn check_workspace(
        &self,
        run: &Value,
        item: &Value,
        action: &str,
        result: &Value,
        ended: &str,
        role: &Value,
    ) -> Outcome<Value> {
        let cwd = text(run, "cwd");
        if cwd.is_empty() {
            return Ok(json!([]));
        }
        let slug = self.kind_slug(item)?;
        match self.core_kind(&slug) {
            Some(kind) => {
                let workspace = json!({ "cwd": cwd, "kind": slug, "workspaceId": item["workspaceId"] });
                let verifiable = json!({ "id": run["id"], "action": action, "workspace": workspace, "result": result, "ended": ended });
                let (answers, store) = self.deps();
                super::builtins::verify_run(kind.as_ref(), Deps::new(store, &answers), item, &verifiable)
            }
            None => self
                .pack("kinds", "verify", json!({ "slug": slug, "itemId": text(item, "id"), "runId": run["id"], "cwd": cwd, "action": action, "result": result, "ended": ended, "role": role }))
                .await,
        }
    }

    /// `postArtifacts(run, item, author, action, result, ended, role)`: what the run produced,
    /// kept on the item (EO-299).
    pub(crate) async fn post_artifacts(
        &self,
        run: &Value,
        item: &Value,
        agent: &Value,
        action: &str,
        result: &Value,
    ) -> Outcome<()> {
        let cwd = text(run, "cwd");
        if cwd.is_empty() {
            return Ok(());
        }
        let slug = self.kind_slug(item)?;
        // Whoever produced it: the agent, or (S8) a module or EO itself, handed in as `author`.
        let author = match agent.get("author") {
            Some(author) if !author.is_null() => author.clone(),
            _ => json!({ "type": "agent", "agentId": agent["id"] }),
        };
        let role = agent.get("role").cloned().unwrap_or(Value::Null);
        let workspace = json!({ "cwd": cwd, "kind": slug, "workspaceId": item["workspaceId"] });
        // Gathered, copied, posted and the workspace let go, inside one guard: nothing here may
        // fail a run that has already succeeded (`postArtifacts`).
        let posted: Outcome<()> = async {
            let artifacts = match self.core_kind(&slug) {
                Some(kind) => {
                    let verifiable = json!({ "id": run["id"], "action": action, "workspace": workspace, "result": result, "ended": "succeeded" });
                    let (answers, store) = self.deps();
                    kind.artifacts(Deps::new(store, &answers), item, &verifiable)?
                }
                None => self
                    .pack("kinds", "artifacts", json!({ "slug": slug, "itemId": text(item, "id"), "runId": run["id"], "cwd": cwd, "action": action, "result": result, "role": role }))
                    .await?,
            };
            if artifacts.as_array().is_none_or(Vec::is_empty) {
                return Ok(());
            }
            // The files copied into EO's store and the output comment posted: the backend's,
            // whose attachment store it is (`copyArtifactFiles`, `postOutputComment`).
            let copied = self
                .pack("engine", "postArtifacts", json!({ "itemId": text(item, "id"), "runId": run["id"], "author": author, "artifacts": artifacts }))
                .await?;
            // Only now, and only where every file was kept, may the workspace let go of them.
            if copied.get("complete").and_then(Value::as_bool) == Some(true) {
                let released = match self.core_kind(&slug) {
                    Some(kind) => {
                        let (answers, store) = self.deps();
                        kind.release(
                            Deps::new(store, &answers),
                            &super::builtins::ReleaseRequest::Collected {
                                item,
                                workspace: &workspace,
                            },
                        )
                    }
                    None => {
                        self.pack("kinds", "release", json!({ "slug": slug, "what": "collected", "itemId": text(item, "id"), "workspace": workspace }))
                            .await
                    }
                };
                if let Err(error) = released {
                    eprintln!(
                        "[eo] could not release {}'s workspace after taking its output: {error}",
                        text(item, "key")
                    );
                }
            }
            Ok(())
        }
        .await;
        if let Err(error) = posted {
            self.post_comment(json!({
                "itemId": text(item, "id"),
                "author": { "type": "engine" },
                "kind": "note",
                "body": format!("EO could not record what this run produced, so this ticket has no output from it: {error}"),
            }))?;
        }
        Ok(())
    }

    /// `postCheckNotes(item, checks, including)`.
    pub(crate) fn post_check_notes(
        &self,
        item: &Value,
        checks: &[Value],
        all: bool,
    ) -> Outcome<()> {
        for check in checks {
            if check.get("passed").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            if !all && check.get("blocks").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let body = opt_text(check, "comment").unwrap_or_else(|| text(check, "describes"));
            self.post_comment(json!({ "itemId": text(item, "id"), "author": { "type": "engine" }, "kind": "note", "body": body }))?;
        }
        Ok(())
    }

    /// `reportPlanModeSkipped(item, action, role)`.
    async fn report_plan_mode_skipped(
        &self,
        item: &Value,
        action: &str,
        role: &Value,
    ) -> Outcome<()> {
        if action != "implement" || item.get("projectId").is_none_or(Value::is_null) {
            return Ok(());
        }
        let in_force = self
            .pack(
                "registry",
                "packMeaningInForce",
                json!({ "itemId": text(item, "id"), "role": role, "action": action }),
            )
            .await?;
        if in_force.as_bool() != Some(true) {
            return Ok(());
        }
        let plan_mode = self
            .step_for_item(item)?
            .is_some_and(|step| step.get("planMode").and_then(Value::as_bool) == Some(true));
        if !plan_mode {
            return Ok(());
        }
        let proposed = self
            .list_runs_for_item(text(item, "id"))?
            .iter()
            .any(|run| text(run, "action") == action && text(run, "status") == "awaiting_input");
        if proposed {
            return Ok(());
        }
        self.post_comment(json!({
            "itemId": text(item, "id"),
            "author": { "type": "engine" },
            "body": "This project is in plan mode, so this ticket was meant to be proposed before anything changed — but this run implemented it directly and never stopped to ask.\n\nNothing has been discarded and the ticket has moved on. Review what landed with more care than usual: nobody approved the approach.",
            "kind": "note",
        }))?;
        Ok(())
    }

    /// `reportQueuedMessagesHandedOn(runId, item, fromAgentName)` (EO-176): a person's message
    /// queued for a run that ended without reading it is said on the thread (S7's
    /// `steer::report_queued_messages_handed_on_now`).
    fn report_queued_messages_handed_on(
        &self,
        run_id: &str,
        item: &Value,
        from: &str,
    ) -> Outcome<()> {
        self.report_queued_messages_handed_on_now(run_id, item, from)
    }

    /// `memoryUseHeldToDelivery(runId, itemId, threadId, answer)` (EO-611): the run's `memoryUsed`
    /// held to what it was given, the use recorded.
    fn memory_use_held_to_delivery(
        &self,
        run_id: &str,
        item_id: &str,
        thread: Option<&str>,
        answer: Value,
    ) -> Value {
        let delivered = match self.memory_delivered_to_run(run_id, item_id, thread) {
            Ok(delivered) => delivered,
            Err(error) => {
                eprintln!("[eo] which memory run {run_id} used could not be recorded: {error}");
                return answer;
            }
        };
        match desktop_memory_rs::port::held_to_delivered(answer.clone(), delivered) {
            Ok(held) => {
                if !held["event"].is_null()
                    && let Err(error) = self.record.append_run_event(
                        &self.store,
                        run_id,
                        "memory_used",
                        &held["event"],
                    )
                {
                    eprintln!("[eo] which memory run {run_id} used could not be recorded: {error}");
                }
                held["answer"].clone()
            }
            Err(error) => {
                eprintln!("[eo] which memory run {run_id} used could not be recorded: {error}");
                answer
            }
        }
    }

    /// `memoryDeliveredToRun(db, runId, itemId, threadId)`: the entry ids delivered to this run, or
    /// to the earlier runs on its thread.
    fn memory_delivered_to_run(
        &self,
        run_id: &str,
        item_id: &str,
        thread: Option<&str>,
    ) -> Outcome<Value> {
        let mut runs = vec![run_id.to_owned()];
        if let Some(thread) = thread {
            for run in self.list_runs_for_item(item_id)? {
                if opt_text(&run, "threadId") == Some(thread) && text(&run, "id") != run_id {
                    runs.push(text(&run, "id").to_owned());
                }
            }
        }
        let mut ids = Vec::new();
        for run in runs {
            let events = crate::core::store::run_events::list_run_events(&self.store, &run)?;
            for event in events.as_array().cloned().unwrap_or_default() {
                if text(&event, "type") != "memory_delivered" {
                    continue;
                }
                for id in event["payload"]["entryIds"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
        }
        Ok(Value::Array(ids))
    }

    /// `usageHistoryOnThread(db, threadId, runId)`: the thread's other runs, in the order made,
    /// with what each recorded and where the session stood when it ended.
    pub(crate) fn usage_history(&self, thread: &str, run_id: &str) -> Outcome<Vec<ThreadRunUsage>> {
        let rows = self.store.read(|connection| {
            let mut statement = connection.prepare(
                "SELECT tokens_in, tokens_out, cache_read_tokens, cache_write_tokens, cost_cents, \
                 session_tokens_in, session_tokens_out, session_cache_read_tokens, session_cache_write_tokens, session_cost_cents \
                 FROM runs WHERE thread_id = ?1 AND id <> ?2 ORDER BY id ASC",
            )?;
            let rows = statement.query_map([thread, run_id], |row| {
                let number = |index: usize| -> rusqlite::Result<Option<f64>> { row.get::<_, Option<f64>>(index) };
                let figures = |at: usize| -> rusqlite::Result<Value> {
                    let (tokens_in, tokens_out, cache_read, cache_write, cost) =
                        (number(at)?, number(at + 1)?, number(at + 2)?, number(at + 3)?, number(at + 4)?);
                    if tokens_in.is_none() && tokens_out.is_none() && cost.is_none() {
                        return Ok(Value::Null);
                    }
                    Ok(json!({
                        "tokensIn": tokens_in.unwrap_or(0.0),
                        "tokensOut": tokens_out.unwrap_or(0.0),
                        "cacheReadTokens": cache_read,
                        "cacheWriteTokens": cache_write,
                        "costCents": cost.unwrap_or(0.0),
                    }))
                };
                Ok(json!({ "recorded": figures(0)?, "sessionEndedOn": figures(5)? }))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })?;
        Ok(rows.iter().map(ThreadRunUsage::of).collect())
    }

    /// `correctionOptions()`: the run's resume options with this turn's budget and environment.
    pub(crate) async fn correction_options(
        &self,
        run: &Value,
        item: &Value,
        agent: &Value,
        action: &str,
        turns: &RunTurns,
        controller: &AbortController,
    ) -> Outcome<TurnOptions> {
        let mut data = Map::new();
        let cwd = text(run, "cwd");
        if !cwd.is_empty() {
            data.insert("cwd".into(), json!(cwd));
        }
        let schema = self.output_schema(item, agent, action).await?;
        if !schema.is_null() {
            data.insert("outputSchema".into(), schema);
        }
        if let Some(directory) = &turns.tool_directory {
            data.insert("toolDirectory".into(), json!(directory));
        }
        if let Some(server) = turns.attachment["mcpServers"]
            .as_array()
            .and_then(|servers| servers.first())
        {
            data.insert("repositoryMcp".into(), server.clone());
        }
        for key in ["fence", "sandbox"] {
            if let Some(value) = turns.attachment.get(key).filter(|value| !value.is_null()) {
                data.insert(key.into(), value.clone());
            }
        }
        if let Some(source) = self.attach_source_of(item, run)? {
            data.insert("attachFrom".into(), source);
        }
        let scopes = self.turn_memory_scopes(item)?;
        if !scopes.as_array().is_none_or(Vec::is_empty) {
            data.insert(
                "memoryScopes".into(),
                crate::core::memory::dispatch::memory_read_scopes(&scopes),
            );
        }
        let bridge = self.seams.write_bridge.address_for(text(item, "id")).await;
        if !bridge.is_null() {
            data.insert("writeBridge".into(), bridge);
        }
        for (key, value) in self.discussion_turn_options(item, agent).await? {
            data.insert(key, value);
        }
        let scope = self
            .pack("engine", "processScope", json!({ "runId": run["id"] }))
            .await?;
        data.insert("processScope".into(), scope);
        Ok(TurnOptions {
            data,
            signal: Some(controller.signal()),
            ..TurnOptions::default()
        })
    }

    /// `forcedCancellationRunIds.delete(runId)`.
    pub(crate) fn take_forced_cancellation(&self, run_id: &str) -> bool {
        let mut state = self.state.borrow_mut();
        let before = state.forced_cancellations.len();
        state.forced_cancellations.retain(|id| id != run_id);
        state.forced_cancellations.len() != before
    }

    // ── The comments a run's end leaves ──

    /// `postGuardEscalation(itemId, runId, reason)`: a guard stopped the run, and a person is asked
    /// (invariant 8).
    pub(crate) fn post_guard_escalation(
        &self,
        item_id: &str,
        run_id: &str,
        reason: &str,
    ) -> Outcome<()> {
        self.post_comment(json!({
            "itemId": item_id,
            "runId": run_id,
            "author": { "type": "engine" },
            "kind": "escalation",
            "mentions": [{ "type": "human" }],
            "parseBodyMentions": false,
            "body": reason,
        }))?;
        Ok(())
    }

    /// `postRunFailure(itemId, runId, reason)`.
    pub(crate) fn post_run_failure(
        &self,
        item_id: &str,
        run_id: &str,
        reason: &str,
    ) -> Outcome<()> {
        let attempt = self
            .get_run(run_id)?
            .and_then(|run| run.get("attempt").and_then(Value::as_i64))
            .unwrap_or(1);
        self.post_comment(json!({
            "itemId": item_id,
            "runId": run_id,
            "author": { "type": "engine" },
            "kind": "note",
            "body": format!("Attempt {attempt} stopped.\n\n{reason}"),
        }))?;
        Ok(())
    }

    /// `whereTheItemStands(itemId)`.
    fn where_the_item_stands(&self, item_id: &str) -> Outcome<String> {
        let Some(current) = self.get_item(item_id)? else {
            return Ok("The ticket itself is gone.".into());
        };
        Ok(match self.step_for_item(&current)? {
            Some(step) => format!("The ticket is at \"{}\".", text(&step, "name")),
            None => "The ticket is not on any step.".into(),
        })
    }

    /// `closeAbandonedRun(runId, itemId)`: a run whose stream ended without finalising it is
    /// closed, and said (invariant 8).
    fn close_abandoned_run(&self, run_id: &str, item_id: &str) -> Outcome<()> {
        let Some(current) = self.get_run(run_id)? else {
            return Ok(());
        };
        if text(&current, "status") != "running" {
            return Ok(());
        }
        let reason = "This run's stream ended without finalising it, so EO closed the run rather than leave it open with nothing behind it. Whatever the agent did has not been applied.";
        let thread = self
            .state
            .borrow()
            .last_known_thread_ids
            .get(run_id)
            .cloned();
        let mut patch = json!({ "status": "failed", "error": reason, "endedAt": self.now() });
        if let Some(thread) = thread {
            patch["threadId"] = json!(thread);
        }
        self.update_run(run_id, patch)?;
        let stands = self.where_the_item_stands(item_id)?;
        self.post_run_failure(item_id, run_id, &format!("{reason} {stands}"))?;
        self.announce_run(run_id, item_id, "failed");
        Ok(())
    }

    // ── Skill usage ──

    /// `settleSkillUsage(runId)`.
    fn settle_skill_usage(&self, run_id: &str) {
        let given = self
            .state
            .borrow()
            .run_skills
            .get(run_id)
            .map(|(by_slug, _)| by_slug.len());
        if given.is_none_or(|given| given == 0) {
            return;
        }
        if let Err(error) = self.record.append_run_event(
            &self.store,
            run_id,
            "skills_settled",
            &json!({ "type": "skills_settled" }),
        ) {
            eprintln!("[eo] the end of run {run_id}'s skill usage could not be recorded: {error}");
        }
    }

    /// `settleOwnSkillUsage()`: the runs of this device that ended without settling what they
    /// were given, settled.
    pub(crate) fn settle_own_skill_usage(&self) {
        let owed = self.store.read(|connection| {
            let mut statement = connection.prepare(
                "with deliveries as materialized (select run_id, device_id from run_events where type = 'skills_delivered'), \
                 settled as materialized (select run_id from run_events where type = 'skills_settled') \
                 select distinct d.run_id as \"id\" from deliveries d join runs r on r.id = d.run_id \
                 where d.device_id is null and r.status in ('succeeded', 'failed', 'cancelled', 'orphaned', 'awaiting_input') \
                 and d.run_id not in (select run_id from settled)",
            )?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        });
        match owed {
            Ok(owed) => {
                for run_id in owed {
                    if self.slots.drives(&run_id) {
                        continue;
                    }
                    if let Err(error) = self.record.append_run_event(
                        &self.store,
                        &run_id,
                        "skills_settled",
                        &json!({ "type": "skills_settled" }),
                    ) {
                        eprintln!(
                            "[eo] runs that ended without settling their skill usage could not be settled: {error}"
                        );
                    }
                }
            }
            Err(error) => eprintln!(
                "[eo] runs that ended without settling their skill usage could not be settled: {error}"
            ),
        }
    }

    // ── After the run ──

    /// `reviewAfterRun(runId, item, agent, action, runTurns)`: whether the run is reviewed, and
    /// the review on a fork of its thread where it is (S10b's).
    async fn review_after_run(
        &self,
        run_id: &str,
        item: &Value,
        agent: &Value,
        action: &str,
        turns: &RunTurns,
    ) {
        if self.state.borrow().shutting_down {
            return;
        }
        let busy = self.busy();
        let asked = async {
            let Some(run) = self.get_run(run_id)? else {
                return Ok::<_, Thrown>(None);
            };
            let current = self
                .get_item(text(item, "id"))?
                .unwrap_or_else(|| item.clone());
            let scopes = self.turn_memory_scopes(item)?;
            let produce = {
                let (answers, store) = self.deps();
                crate::core::memory::extraction::run_produce(Deps::new(store, &answers), &run)?
            };
            let role = self.defining_role(&current, agent);
            let reviewed = self
                .pack(
                    "registry",
                    "actionLearningReviewed",
                    json!({ "itemId": text(&current, "id"), "role": role, "action": action }),
                )
                .await?;
            let asked = desktop_memory_rs::port::learning_review_for(
                run.clone(),
                current.clone(),
                produce,
                scopes.clone(),
                reviewed,
            )
            .map_err(Thrown)?;
            Ok(Some((run, current, scopes, asked)))
        }
        .await;
        drop(busy);
        let (run, current, scopes, asked) = match asked {
            Ok(Some(asked)) => asked,
            Ok(None) => return,
            Err(error) => {
                let outcome = json!({ "kind": "failed", "entryIds": [], "skillIds": [], "reason": format!("The learning review could not be run: {error}"), "forkThreadId": null });
                self.record_learning_review(run_id, &outcome, "full");
                return;
            }
        };
        if let Some(skip) = opt_text(&asked, "skip") {
            if skip == "action_off" {
                let event = desktop_memory_rs::port::learning_review_skipped_event(
                    asked["review"].clone(),
                    agent["role"].clone(),
                    json!(action),
                );
                match event {
                    Ok(event) => {
                        if let Err(error) = self.record.append_run_event(
                            &self.store,
                            run_id,
                            "learning_review",
                            &event,
                        ) {
                            eprintln!(
                                "[eo] that the learning review of run {run_id} was skipped could not be recorded: {error}"
                            );
                        }
                    }
                    Err(error) => eprintln!(
                        "[eo] that the learning review of run {run_id} was skipped could not be recorded: {error}"
                    ),
                }
            }
            return;
        }
        let review = text(&asked, "review").to_owned();
        let outcome = match self
            .review_on_fork(
                &run, &current, agent, &scopes, &review, item, action, turns, None,
            )
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                json!({ "kind": "failed", "entryIds": [], "skillIds": [], "reason": format!("The learning review could not be run: {error}"), "forkThreadId": null })
            }
        };
        if text(&outcome, "kind") == "fell_back" && review == "full" {
            eprintln!(
                "[eo] the learning review of run {run_id} fell back to memory extraction: {}",
                text(&outcome, "reason")
            );
            self.seams
                .side_calls
                .extract_after_run(run_id, item, agent)
                .await;
        } else if text(&outcome, "kind") == "fell_back" {
            eprintln!(
                "[eo] the skill review of run {run_id} could not be run, and nothing ran in its place: {}",
                text(&outcome, "reason")
            );
        } else if text(&outcome, "kind") == "failed" {
            eprintln!(
                "[eo] the learning review of run {run_id} failed: {}",
                text(&outcome, "reason")
            );
        }
        self.record_learning_review(run_id, &outcome, &review);
    }

    fn record_learning_review(&self, run_id: &str, outcome: &Value, review: &str) {
        match desktop_memory_rs::port::learning_review_event(outcome.clone(), json!(review)) {
            Ok(event) => {
                if let Err(error) =
                    self.record
                        .append_run_event(&self.store, run_id, "learning_review", &event)
                {
                    eprintln!(
                        "[eo] how the learning review of run {run_id} ended could not be recorded: {error}"
                    );
                }
            }
            Err(error) => eprintln!(
                "[eo] how the learning review of run {run_id} ended could not be recorded: {error}"
            ),
        }
    }

    /// `archiveAfterRun(item)`: agent skills nobody loads archived (EO-718; the pass is the
    /// `Reviews` seam's, S10d); nothing to look at while no live skill is an agent's.
    fn archive_after_run(&self, item: &Value) {
        if self.state.borrow().shutting_down {
            return;
        }
        self.settle_own_skill_usage();
        let project = self
            .get_item(text(item, "id"))
            .ok()
            .flatten()
            .unwrap_or_else(|| item.clone())
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let Some(project) = project else {
            return;
        };
        let agent_skills: i64 = self
            .store
            .read(|connection| {
                connection.query_row(
                    "SELECT count(*) FROM skills WHERE created_by = 'agent' AND archived_at IS NULL",
                    [],
                    |row| row.get(0),
                )
            })
            .unwrap_or(0);
        if agent_skills > 0 {
            self.seams.reviews.archive_after_run(&project);
        }
    }

    // ── Cancel ──

    /// `cancelActiveRun(runId, cancellation, interruptedBy)`: the row closed at once (the person
    /// sees it stop), the initiation ended where a person asked for nothing else, and the turn
    /// aborted.
    pub fn cancel_active_run(
        &self,
        run_id: &str,
        cancellation: Cancellation,
        interrupted_by: Option<&str>,
    ) {
        let interruption = if cancellation == Cancellation::RestartOnResume {
            Some(interrupted_by.unwrap_or("quit"))
        } else {
            interrupted_by
        };
        let (controller, stream, intent) = {
            let state = self.state.borrow();
            match state.active.iter().find(|(id, _)| id == run_id) {
                Some((_, active)) => (
                    active.controller.clone(),
                    active.stream.clone(),
                    active.restart_intent.clone(),
                ),
                None => return,
            }
        };
        let busy = self.busy();
        // A builtin's or a module's run has no intent to carry on (S8): nothing is kept for it.
        if cancellation == Cancellation::RestartOnResume && !intent.is_null() {
            let mut intent = intent;
            if let Some(interruption) = interruption {
                intent["interruption"] = json!(interruption);
            }
            if let Err(error) = self.persist_forced_restart(intent) {
                self.warn("a forced restart could not be kept", &error);
            }
        }
        self.state
            .borrow_mut()
            .forced_cancellations
            .push(run_id.to_owned());
        let closed = (|| -> Outcome<()> {
            let Some(run) = self.get_run(run_id)? else {
                return Ok(());
            };
            let status = text(&run, "status");
            if status != "queued" && status != "running" {
                return Ok(());
            }
            let error = match interruption {
                Some("sleep") => {
                    "its backend went quiet after the computer slept; carried on in the same thread"
                }
                Some("quit") if cancellation == Cancellation::RestartOnResume => {
                    "stopped when EO was closed; carried on when it opens again"
                }
                Some("quit") => "stopped when EO was closed",
                _ => "cancelled before the agent finished",
            };
            let mut patch = json!({ "status": "cancelled", "error": error });
            if let Some(interruption) = interruption {
                patch["interruption"] = json!(interruption);
            }
            if let Some(thread) = self.state.borrow().last_known_thread_ids.get(run_id) {
                patch["threadId"] = json!(thread);
            }
            patch["endedAt"] = json!(self.now());
            self.update_run(run_id, patch)?;
            if cancellation == Cancellation::AskedToStop {
                self.end_initiation(&run)?;
            }
            self.announce_run(run_id, text(&run, "itemId"), "cancelled");
            Ok(())
        })();
        if let Err(error) = closed {
            self.warn("a cancelled run could not be closed", &error);
        }
        controller.abort();
        if let Some(stream) = stream {
            tokio::task::spawn_local(async move { stream.interrupt().await });
        }
        drop(busy);
    }

    /// `cancelRun(runId, cancellation)`.
    pub fn cancel_run(&self, run_id: &str, cancellation: Cancellation) {
        self.cancel_active_run(run_id, cancellation, None);
    }

    /// `persistForcedRestart(intent)`.
    fn persist_forced_restart(&self, intent: Value) -> Outcome<()> {
        let mut existing = self.forced_restart_intents()?;
        if existing
            .iter()
            .any(|known| known.get("cancelledRunId") == intent.get("cancelledRunId"))
        {
            return Ok(());
        }
        existing.push(intent);
        crate::core::repo::settings::set_setting(
            &self.store,
            super::run_supervisor::FORCED_RESTARTS_KEY,
            &Value::Array(existing),
        )
    }

    /// `endInitiation(run)` (EO-175): a person stopped the run and nothing else, so the scheduler
    /// stands off this step until someone hands it back — and says so.
    fn end_initiation(&self, run: &Value) -> Outcome<()> {
        let Some(item) = self.get_item(text(run, "itemId"))? else {
            return Ok(());
        };
        let Some(step) = self.step_for_item(&item)? else {
            return Ok(());
        };
        if step.get("isTerminal").and_then(Value::as_bool) == Some(true)
            || text(&step, "type") == "user"
        {
            return Ok(());
        }
        let initiation = self.workflow_initiation_id(&item, text(run, "action"))?;
        {
            let (answers, store) = self.deps();
            super::stopped_by_hand::record_stop(
                Deps::new(store, &answers),
                text(&item, "id"),
                &initiation,
            )?;
        }
        let (now_at, rerun_with) = self.where_it_stands_now(&item)?;
        let body = super::dispatch_blockers::stopped_by_hand_note(&now_at, &rerun_with)?;
        self.post_comment(json!({ "itemId": item["id"], "runId": run["id"], "author": { "type": "engine" }, "kind": "note", "body": body }))?;
        Ok(())
    }

    /// `whereItStandsNow(item)`: the step's name, and the agent a mention would hand it back to.
    pub(crate) fn where_it_stands_now(&self, item: &Value) -> Outcome<(String, Value)> {
        let step = self.step_for_item(item)?;
        let agents = self.ask("listAgents", Vec::new())?;
        let named = match &step {
            Some(step) if step.get("isTerminal").and_then(Value::as_bool) != Some(true) => {
                let agent =
                    core_domain_rs::port::step_agent_of(agents, step.clone()).map_err(Thrown)?;
                (!crate::core::unported::is_undefined(&agent) && !agent.is_null()).then_some(agent)
            }
            _ => None,
        };
        let owner = match named {
            Some(agent) => {
                match core_domain_rs::port::step_agent_refusal(agent.clone(), item.clone())
                    .map_err(Thrown)?
                {
                    None => Some(agent),
                    Some(_) => None,
                }
            }
            None => None,
        };
        Ok((
            step.map_or_else(
                || "no step".to_owned(),
                |step| text(&step, "name").to_owned(),
            ),
            owner.map_or(Value::Null, |agent| agent["name"].clone()),
        ))
    }
}

/// `keptChecks(checks)`: what a run's row keeps of its checks; `null` for none.
pub(crate) fn kept_checks(checks: &[Value]) -> Value {
    if checks.is_empty() {
        return Value::Null;
    }
    Value::Array(
        checks
            .iter()
            .map(|check| json!({ "key": check["key"], "passed": check["passed"], "describes": check["describes"] }))
            .collect(),
    )
}

/// `evidenceOf(checks)`: what the checks carried as evidence, merged in order.
pub(crate) fn evidence_of(checks: &[Value]) -> Option<Value> {
    let carried: Vec<&Value> = checks
        .iter()
        .filter(|check| check.get("evidence").is_some())
        .collect();
    if carried.is_empty() {
        return None;
    }
    let mut merged = Map::new();
    for check in carried {
        if let Some(fields) = check["evidence"].as_object() {
            for (key, value) in fields {
                merged.insert(key.clone(), value.clone());
            }
        }
    }
    Some(Value::Object(merged))
}

/// What a turn's error says, as `String(error)` or its `message` reads.
/// `String(error)`: the error's name before its message, as the row keeps it.
fn turn_string(thrown: &StreamThrow) -> String {
    let (name, message) = match thrown {
        StreamThrow::Aborted => ("AbortError".to_owned(), turn_message(thrown)),
        StreamThrow::Turn(error) => (error.name(), error.message()),
        StreamThrow::Store(message) => return message.clone(),
    };
    if message.is_empty() {
        name
    } else {
        format!("{name}: {message}")
    }
}

fn turn_message(thrown: &StreamThrow) -> String {
    match thrown {
        StreamThrow::Aborted => "This operation was aborted".into(),
        StreamThrow::Turn(error) => error.message(),
        StreamThrow::Store(message) => message.clone(),
    }
}
