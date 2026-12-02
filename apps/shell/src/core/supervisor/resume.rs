//! A person's reply carrying a parked run on (rust/W7D.md, S7): `resumeItem` and
//! `resumeItemHeld` (`runSupervisor.ts:12586-13158`), with what they share with reconcile's
//! continuation — `resumeBlockedReason`, the parks closed for an archived or re-scoped agent,
//! `closeForChangedFiles`, the device's preflight, and `claimRunControl`/`releaseRunControl`.
//!
//! A reply resumes the parked conversation in its own thread where it can (a new run row on the
//! same step and initiation, the thread's own hashes carried over), and otherwise starts a fresh
//! dispatch under the reply's own claim; either way nothing moves but through the run's result
//! (invariant 1), and every way a reply is turned back is said on the item (invariant 8).

use serde_json::{Value, json};

use super::dispatch::{DispatchOptions, RunTurns};
use super::run_supervisor::{Active, Supervisor, is_guard_placeholder, opt_text, text};
use super::side_call_slots::AbortController;
use crate::core::providers::client::HostTurn;
use crate::core::providers::engine::BuiltProvider;
use crate::core::store::{Outcome, runs};
use crate::core::unported::Deps;

/// What the device's preflight answered (`PreflightOutcome`).
pub(crate) enum Preflight {
    Ready,
    StandDown,
    Refused(String),
}

/// `isManualAction(action)`: a reply, a reading or a scenario, which never moves the item.
pub(crate) fn is_manual_action(action: &str) -> bool {
    matches!(
        action,
        super::manual_dispatch::RESPOND_ACTION
            | super::manual_dispatch::INTERPRET_ACTION
            | crate::core::roles::prompts::SCENARIO_ACTION
    )
}

/// `itemFilesChangedWhilePreparing(agent)` (EO-703).
pub(crate) fn item_files_changed_while_preparing(agent: &Value) -> String {
    format!(
        "The files on this item changed while {}'s conversation was being picked back up. A conversation already under way is not told about the item again, so it couldn't be carried over — starting a fresh run instead, which is how it sees the files as they are now. Nothing is lost: the new run is given the newest word from every step and everything you have said since.",
        text(agent, "name")
    )
}

impl Supervisor {
    // ── The run's control, claimed before the awaits ──

    /// `claimRunControl(run, agentId, action, controller, transitionOnSuccess)` (EO-151): the run
    /// is cancellable, and a pause's restart intent is known, from the moment its row says
    /// `running`.
    pub(crate) fn claim_run_control(
        &self,
        run: &Value,
        agent_id: &Value,
        action: &str,
        controller: &AbortController,
        transition_on_success: bool,
    ) {
        let run_id = text(run, "id").to_owned();
        let mut state = self.state.borrow_mut();
        state.active.retain(|(id, _)| *id != run_id);
        state.active.push((
            run_id.clone(),
            Active {
                controller: controller.clone(),
                stream: None,
                buffer: None,
                restart_intent: json!({
                    "cancelledRunId": run_id,
                    "itemId": run["itemId"],
                    "agentId": agent_id,
                    "action": action,
                    "transitionOnSuccess": transition_on_success,
                }),
            },
        ));
    }

    /// `releaseRunControl(runId)`: a claim whose run never reached a backend.
    pub(crate) fn release_run_control(&self, run_id: &str) {
        self.state
            .borrow_mut()
            .active
            .retain(|(id, _)| id != run_id);
    }

    // ── What a thread can still carry ──

    /// `resumeBlockedReason(run, agent)`: why this run's thread cannot be carried on as the agent
    /// is now — its backend, its tool surface (EO-106, EO-919), the item's files (EO-703) — or
    /// `None`.
    pub(crate) fn resume_blocked_reason(
        &self,
        run: &Value,
        agent: &Value,
    ) -> Outcome<Option<String>> {
        if let Some(provider) = opt_text(run, "provider")
            && provider != text(agent, "provider")
        {
            return Ok(Some(format!(
                "This run was parked on the \"{provider}\" backend, and {} now uses \"{}\". A provider session can't be moved between backends, so the conversation couldn't be carried over — starting a fresh run instead. Nothing is lost: the new run is given the newest word from every step and everything you have said since, and can search the rest.",
                text(agent, "name"),
                text(agent, "provider")
            )));
        }
        let run_item = self.get_item(text(run, "itemId"))?;
        let scope = match &run_item {
            Some(item) => self.ask("skillRunScope", vec![item.clone()])?,
            None => Value::Null,
        };
        let surface = {
            let (answers, _) = self.deps();
            crate::core::providers::fingerprint::agent_tool_surface_verdict(
                &answers,
                opt_text(run, "agentAttachmentsHash"),
                text(agent, "id"),
                &scope,
            )?
        };
        if surface != "same" {
            let what = if surface == "changed" {
                "MCP servers or command-line tools"
            } else {
                "MCP servers, command-line tools or skills"
            };
            return Ok(Some(format!(
                "The {what} attached to {} have changed since this run started. A provider session keeps the tools it was started with, so the conversation couldn't be carried over — starting a fresh run instead, which is how it picks the new ones up. Nothing is lost: the new run is given the newest word from every step and everything you have said since.",
                text(agent, "name")
            )));
        }
        if let Some(item) = &run_item
            && !self.item_files_unchanged_for(run, text(item, "id"))?
        {
            return Ok(Some("The files on this item have changed since this run started. A conversation already under way is not told about the item again, so it couldn't be carried over — starting a fresh run instead, which is how it sees the files as they are now. Nothing is lost: the new run is given the newest word from every step and everything you have said since.".into()));
        }
        Ok(None)
    }

    /// `itemFilesUnchangedFor(run)` (EO-703).
    pub(crate) fn item_files_unchanged_for(&self, run: &Value, item_id: &str) -> Outcome<bool> {
        let recorded = opt_text(run, "itemFilesHash")
            .map_or_else(super::thread_reuse::empty_item_files_hash, str::to_owned);
        Ok(recorded == self.item_files_hash(item_id)?)
    }

    /// `closeForChangedFiles(run, itemId)`: a resume's run that never reached a backend, closed
    /// without a thread of its own.
    pub(crate) fn close_for_changed_files(&self, run_id: &str, item_id: &str) -> Outcome<()> {
        self.update_run(
            run_id,
            json!({
                "status": "cancelled",
                "endedAt": self.now(),
                "threadId": null,
                "interruption": "restart",
                "error": "The item's files changed before this resume reached the backend, so nothing was started; a fresh run was dispatched instead.",
            }),
        )?;
        self.release_run_control(run_id);
        self.announce_run(run_id, item_id, "cancelled");
        Ok(())
    }

    /// `closeParkOfArchivedAgent(item, priorRun, agent)` (EO-186).
    fn close_park_of_archived_agent(
        &self,
        item: &Value,
        prior: &Value,
        agent: &Value,
    ) -> Outcome<()> {
        let prior_id = text(prior, "id");
        self.update_run(
            prior_id,
            json!({ "status": "cancelled", "endedAt": self.now() }),
        )?;
        self.post_comment(json!({
            "itemId": item["id"],
            "runId": prior_id,
            "author": { "type": "engine" },
            "kind": "note",
            "body": format!(
                "{} was waiting for your answer here, and has since been archived. An archived agent is dispatched to nothing and nothing brings one back, so that run is closed and this ticket is free to carry on — choose another agent on the step if it is still to be run.",
                text(agent, "name")
            ),
        }))?;
        self.announce_run(prior_id, text(item, "id"), "cancelled");
        Ok(())
    }

    /// `closeParkOfOutOfProjectAgent(item, priorRun, agent)` (EO-474).
    fn close_park_of_out_of_project_agent(
        &self,
        item: &Value,
        prior: &Value,
        agent: &Value,
    ) -> Outcome<()> {
        let prior_id = text(prior, "id");
        self.update_run(
            prior_id,
            json!({ "status": "cancelled", "endedAt": self.now() }),
        )?;
        let words = self.out_of_project_words(agent, item)?;
        let body = super::dispatch_blockers::out_of_project_recovery_note(
            &words,
            "The run that was waiting for your answer here",
            text(agent, "role"),
        )?;
        self.post_comment(json!({ "itemId": item["id"], "runId": prior_id, "author": { "type": "engine" }, "kind": "note", "body": body }))?;
        self.announce_run(prior_id, text(item, "id"), "cancelled");
        Ok(())
    }

    /// The device's preflight (`device.preflight`): the runtime installed, not blocked here
    /// (EO-796), and signed in.
    pub(crate) async fn preflight(&self, item: &Value, agent: &Value) -> Outcome<Preflight> {
        if self.seams.guards.waits_for_runtime(agent, item) {
            return Ok(Preflight::StandDown);
        }
        let auth = self
            .pack(
                "engine",
                "checkAuth",
                json!({ "agentId": text(agent, "id"), "itemId": self.turn_item_of(item) }),
            )
            .await?;
        if auth.get("signedOut").is_some_and(|out| !out.is_null()) {
            self.seams.guards.signed_out(
                json!({ "signedOut": auth["signedOut"], "agent": agent, "item": item, "cause": "probe" }),
            );
            return Ok(Preflight::StandDown);
        }
        if auth.get("ok").and_then(Value::as_bool) == Some(true) {
            self.seams.guards.signed_in_here(agent, item);
            return Ok(Preflight::Ready);
        }
        Ok(Preflight::Refused(opt_text(&auth, "reason").map_or_else(
            || {
                format!(
                    "The \"{}\" backend is not available.",
                    text(agent, "provider")
                )
            },
            str::to_owned,
        )))
    }

    /// `isAgentAvailable(agent)`, asked of the engine's composition.
    pub(crate) async fn agent_available(&self, agent: &Value) -> Outcome<bool> {
        let answer = self
            .pack(
                "engine",
                "isAgentAvailable",
                json!({ "agentId": text(agent, "id") }),
            )
            .await?;
        Ok(answer.as_bool().unwrap_or(false))
    }

    /// The reply's initiation (`followUpComments(...).at(-1)?.id ?? reauthorized:<run>`): named
    /// after the last thing said that this agent has not seen.
    fn reply_initiation_id(&self, item_id: &str, agent: &Value, prior: &Value) -> Outcome<String> {
        let follow_up = {
            let (answers, store) = self.deps();
            super::build_dispatch_context::follow_up_comments(
                Deps::new(store, &answers),
                item_id,
                &agent["id"],
                prior,
            )?
        };
        Ok(follow_up
            .last()
            .and_then(|comment| opt_text(comment, "id"))
            .map_or_else(
                || format!("reauthorized:{}", text(prior, "id")),
                str::to_owned,
            ))
    }

    /// `runSubject(db, run)` (`modules/runName.ts`): the run as the subject of a sentence.
    pub(crate) fn run_subject(&self, run: &Value) -> Outcome<String> {
        let action = text(run, "action");
        let module_run = run.get("agentId").is_none_or(Value::is_null)
            && (text(run, "provider") == "module"
                || (run.get("provider").is_none_or(Value::is_null) && looks_like_uuid(action)));
        if !module_run {
            return Ok(format!("\"{action}\""));
        }
        let module_name: Option<String> = self.store.read(|connection| {
            use rusqlite::OptionalExtension;
            connection
                .query_row("SELECT name FROM modules WHERE id = ?1", [action], |row| {
                    row.get(0)
                })
                .optional()
        })?;
        if let Some(name) = module_name {
            return Ok(format!("\"{name}\""));
        }
        let step = match opt_text(run, "stepId") {
            Some(step_id) => self.step_by_id(step_id)?,
            None => None,
        };
        let step_name = match step {
            Some(step) => Some(text(&step, "name").to_owned()),
            None => self.store.read(|connection| {
                use rusqlite::OptionalExtension;
                connection
                    .query_row(
                        "SELECT name FROM pipeline_steps WHERE entry_action = ?1 LIMIT 1",
                        [action],
                        |row| row.get(0),
                    )
                    .optional()
            })?,
        };
        Ok(match step_name {
            Some(name) => format!("The module on \"{name}\""),
            None => "A module".into(),
        })
    }

    /// `carryOnWithoutTheThread(run, item, agent, action, deadThreadId, runOpts)` (EO-93): the
    /// backend has no such session, so the thread is written off on the run that found it gone,
    /// said once, and the same work dispatched again on a fresh thread under the claim the run
    /// already holds.
    pub(crate) fn carry_on_without_the_thread(
        &self,
        run_id: &str,
        item: &Value,
        agent: &Value,
        action: &str,
        dead_thread_id: &str,
        transition_on_success: Option<bool>,
    ) -> super::seams::LocalFuture<Outcome<()>> {
        let me = self.this();
        let (run_id, item, agent, action, dead) = (
            run_id.to_owned(),
            item.clone(),
            agent.clone(),
            action.to_owned(),
            dead_thread_id.to_owned(),
        );
        Box::pin(async move {
            let provider = text(&agent, "provider").to_owned();
            me.update_run(
                &run_id,
                json!({
                    "status": "cancelled",
                    "error": format!("The \"{provider}\" backend had no conversation with session id \"{dead}\", so this run was abandoned and the work restarted on a fresh thread."),
                    "endedAt": me.now(),
                    "threadId": dead,
                    "threadLost": true,
                }),
            )?;
            me.post_comment(json!({
                "itemId": item["id"],
                "runId": run_id,
                "author": { "type": "engine" },
                "kind": "note",
                "body": format!(
                    "The conversation {} had going on this ticket is no longer available on the \"{provider}\" backend. Provider sessions live outside EO — under the backend's own directory — and can be cleaned up, which is what appears to have happened here.\n\nNothing is lost: this ticket is starting a fresh conversation, which is given the newest word from every step and everything you have said since, and can search the rest.",
                    text(&agent, "name")
                ),
            }))?;
            me.announce_run(&run_id, text(&item, "id"), "cancelled");
            let initiation = me
                .get_run(&run_id)?
                .and_then(|run| opt_text(&run, "initiationId").map(str::to_owned));
            me.dispatch_run(
                item,
                agent,
                action,
                DispatchOptions {
                    initiation_id: initiation,
                    transition_on_success,
                    holding_item_lock: true,
                    ..DispatchOptions::default()
                },
            )
            .await;
            Ok(())
        })
    }

    // ── resumeItem ──

    /// `resumeItem(itemId, { requestedBy })`: a reply claims the item like any other work
    /// (EO-132). A person whose reply found the item busy is told so; the scheduler's own pass is
    /// not.
    pub(crate) async fn resume_item(&self, item_id: &str, requested_by: Option<&str>) {
        let Some(hold) = self.item_lock.acquire(item_id) else {
            if requested_by == Some("scheduler") {
                return;
            }
            let said = (|| -> Outcome<()> {
                let body = super::item_lock::blocked_by_active_run_refusal(
                    "pick this ticket back up after your reply",
                    None,
                )?;
                self.post_comment(json!({ "itemId": item_id, "author": { "type": "engine" }, "kind": "note", "body": body }))?;
                self.announcers.announce_item(item_id);
                Ok(())
            })();
            if let Err(error) = said {
                self.warn("a reply could not be refused", &error);
            }
            return;
        };
        let resumed = self.resume_item_held(item_id, requested_by).await;
        hold.release();
        if let Err(error) = resumed {
            self.warn(&format!("resuming {item_id} after a reply failed"), &error);
        }
    }

    /// `resumeItemHeld(itemId, requestedBy)`: the reply resumed, with the item already claimed.
    async fn resume_item_held(&self, item_id: &str, requested_by: Option<&str>) -> Outcome<()> {
        if self.shelved(item_id)? {
            return Ok(());
        }
        let Some(prior) = self.newest_parked_run(item_id)? else {
            return Ok(());
        };
        let Some(item) = self.get_item(item_id)? else {
            return Ok(());
        };
        let parked_agent = self.agent_of(Some(&prior))?;
        let interpret = self.interpret_replies()?;
        if self.held_back(parked_agent.as_ref(), Some(item_id))? {
            if crate::core::roles::interpretation::pending_interpretation(
                &self.store,
                &item,
                &prior,
                interpret,
            )?
            .is_some()
            {
                self.notify_state_change(false);
            }
            return Ok(());
        }
        let action = text(&prior, "action").to_owned();
        // A step a trial plan mocks is mocked on a reply too (EO-584): S8's.
        if self.mocked_on_trial(&item, None)? {
            self.seams
                .builtins
                .run_mocked_step(json!({ "item": item, "agent": parked_agent, "action": action, "stepId": null, "parked": prior }))
                .await;
            return Ok(());
        }
        // A parked builtin or module re-runs its function (S8's runner).
        if prior.get("agentId").is_none_or(Value::is_null) {
            return self
                .resume_parked_builtin(&item, &prior, requested_by, interpret)
                .await;
        }
        let Some(agent) = self.get_agent(text(&prior, "agentId"))? else {
            return Ok(());
        };
        if agent.get("archivedAt").is_some_and(|at| !at.is_null()) {
            return self.close_park_of_archived_agent(&item, &prior, &agent);
        }
        if !self.serves_project(&agent, &item) {
            return self.close_park_of_out_of_project_agent(&item, &prior, &agent);
        }
        if !self.agent_available(&agent).await? {
            return Ok(());
        }
        if self.seams.guards.waits_for_runtime(&agent, &item) {
            return Ok(());
        }
        let not_resumable = self.resume_blocked_reason(&prior, &agent)?;
        if let Some(body) = &not_resumable {
            self.post_comment(json!({ "itemId": item_id, "runId": prior["id"], "author": { "type": "engine" }, "kind": "note", "body": body }))?;
        }
        let thread_lost = prior.get("threadLost").and_then(Value::as_bool) == Some(true);
        let resumable = if is_guard_placeholder(&prior) || not_resumable.is_some() || thread_lost {
            None
        } else {
            opt_text(&prior, "threadId").map(str::to_owned)
        };
        let Some(thread_id) = resumable else {
            // Nothing to resume: a fresh initiation, named after the reply, under this claim.
            let initiation = self.reply_initiation_id(item_id, &agent, &prior)?;
            self.dispatch_run(
                item,
                agent,
                action,
                DispatchOptions {
                    initiation_id: Some(initiation),
                    holding_item_lock: true,
                    ..DispatchOptions::default()
                },
            )
            .await;
            return Ok(());
        };

        // The device's preflight, as a fresh dispatch has it (EO-802).
        let preflight = self.preflight(&item, &agent).await?;
        if !self.still_resumable(&agent, item_id).await? {
            return Ok(());
        }
        match preflight {
            Preflight::Ready => {}
            Preflight::StandDown => return Ok(()),
            Preflight::Refused(reason) => {
                let initiation = self.reply_initiation_id(item_id, &agent, &prior)?;
                if self.already_refused(item_id, &initiation)? {
                    return Ok(());
                }
                self.seams.guards.refuse_dispatch(json!({
                    "item": item,
                    "agent": agent,
                    "action": action,
                    "reason": reason,
                    "initiationId": initiation,
                    "attempt": 1,
                }));
                return Ok(());
            }
        }

        // What the resumed conversation is told: the comments this agent has not seen.
        let message = self
            .pack(
                "context",
                "buildTurnContext",
                json!({ "itemId": item_id, "agentId": agent["id"], "action": action, "resumingRunId": prior["id"] }),
            )
            .await?;
        let message = message.as_str().unwrap_or_default().to_owned();
        if !self.still_resumable(&agent, item_id).await? {
            return Ok(());
        }
        if self.seams.guards.waits_for_runtime(&agent, &item) {
            return Ok(());
        }
        let Some(agent_now) = self.get_agent(text(&agent, "id"))? else {
            return Ok(());
        };
        if agent_now.get("archivedAt").is_some_and(|at| !at.is_null()) {
            return self.close_park_of_archived_agent(&item, &prior, &agent_now);
        }
        if let Some(item_now) = self.get_item(item_id)?
            && !self.serves_project(&agent_now, &item_now)
        {
            return self.close_park_of_out_of_project_agent(&item_now, &prior, &agent_now);
        }
        if let Some(body) = self.resume_blocked_reason(&prior, &agent)? {
            self.post_comment(json!({ "itemId": item_id, "runId": prior["id"], "author": { "type": "engine" }, "kind": "note", "body": body }))?;
            let initiation = self.reply_initiation_id(item_id, &agent, &prior)?;
            self.dispatch_run(
                item,
                agent,
                action,
                DispatchOptions {
                    initiation_id: Some(initiation),
                    holding_item_lock: true,
                    ..DispatchOptions::default()
                },
            )
            .await;
            return Ok(());
        }

        let mut create = carried_run(&prior, self.ask("dispatchOf", vec![prior["id"].clone()])?);
        create["runtimeSource"] = self
            .pack(
                "engine",
                "runtimeSource",
                json!({ "agentId": agent["id"], "itemId": item_id }),
            )
            .await?;
        create["attempt"] = json!(prior.get("attempt").and_then(Value::as_i64).unwrap_or(1) + 1);
        let run = runs::create_run(&self.store, &create)?;
        let run_id = text(&run, "id").to_owned();
        // The memory this reply's turn is given, chosen against the new run.
        let scopes = self.turn_memory_scopes(&item)?;
        let Some(memory) = self
            .memory_before_start(&run, &item, &agent_now, &action, &scopes)
            .await?
        else {
            return Ok(());
        };
        let reply_message = match memory {
            Some(section) => format!("{message}\n\n{section}"),
            None => message,
        };
        self.update_run(
            &run_id,
            json!({ "status": "running", "startedAt": self.now() }),
        )?;
        self.announce_run(&run_id, item_id, "running");
        let controller = AbortController::new();
        let transition = !is_manual_action(&action);
        self.claim_run_control(&run, &agent["id"], &action, &controller, transition);
        let workspace = workspace_of_run(&prior);
        let attachment = self.attach_workspace(&item, &agent, &workspace).await?;
        if controller.signal().aborted() {
            self.release_run_control(&run_id);
            return Ok(());
        }
        // A close or a pause landed while that resolved (EO-615): back to waiting, on this row.
        if self.held_back(Some(&agent), Some(item_id))? {
            self.update_run(
                &run_id,
                json!({ "status": "awaiting_input", "endedAt": prior["endedAt"], "error": prior["error"], "interruption": "quit" }),
            )?;
            self.release_run_control(&run_id);
            self.announce_run(&run_id, item_id, "awaiting_input");
            return Ok(());
        }
        if self
            .get_agent(text(&agent, "id"))?
            .is_none_or(|row| row.get("archivedAt").is_some_and(|at| !at.is_null()))
        {
            self.update_run(
                &run_id,
                json!({ "status": "cancelled", "endedAt": self.now(), "error": format!("{} was archived before this resume reached the \"{}\" backend, so nothing was started.", text(&agent, "name"), text(&agent, "provider")) }),
            )?;
            self.release_run_control(&run_id);
            self.announce_run(&run_id, item_id, "cancelled");
            return self.close_park_of_archived_agent(&item, &prior, &agent);
        }
        if let (Some(agent_at), Some(item_at)) =
            (self.get_agent(text(&agent, "id"))?, self.get_item(item_id)?)
            && !self.serves_project(&agent_at, &item_at)
        {
            self.update_run(
                &run_id,
                json!({ "status": "cancelled", "endedAt": self.now(), "error": format!("{} was moved to another project before this resume reached the \"{}\" backend, so nothing was started.", text(&agent, "name"), text(&agent, "provider")) }),
            )?;
            self.release_run_control(&run_id);
            self.announce_run(&run_id, item_id, "cancelled");
            return self.close_park_of_out_of_project_agent(&item_at, &prior, &agent_at);
        }
        if !self.item_files_unchanged_for(&prior, item_id)? {
            self.close_for_changed_files(&run_id, item_id)?;
            let initiation = self.reply_initiation_id(item_id, &agent, &prior)?;
            self.dispatch_run(
                item,
                agent.clone(),
                action,
                DispatchOptions {
                    initiation_id: Some(initiation),
                    holding_item_lock: true,
                    fresh_because: Some(item_files_changed_while_preparing(&agent)),
                    ..DispatchOptions::default()
                },
            )
            .await;
            return Ok(());
        }
        for notice in attachment["notices"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            self.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "kind": "note", "body": notice }))?;
        }
        let (stream, turns) = self
            .open_resumed_turn(
                &run,
                &item,
                &agent,
                &action,
                &prior,
                &thread_id,
                &reply_message,
                attachment,
                &controller,
            )
            .await?;
        self.run_to_completion(
            run,
            item,
            agent,
            action,
            stream,
            Some(thread_id),
            controller,
            turns,
        )
        .await;
        Ok(())
    }

    /// The checks a reply repeats after an await: not held back, the item still there and on a
    /// live project, the runtime installed.
    async fn still_resumable(&self, agent: &Value, item_id: &str) -> Outcome<bool> {
        Ok(!self.held_back(Some(agent), Some(item_id))?
            && self.get_item(item_id)?.is_some()
            && !self.shelved(item_id)?
            && self.agent_available(agent).await?)
    }

    /// The resumed turn opened in its thread: what `resumeItemHeld` and `continueOnThread` share
    /// past the provider boundary. The caller drives it to its end (`runToCompletion`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn open_resumed_turn(
        &self,
        run: &Value,
        item: &Value,
        agent: &Value,
        action: &str,
        prior: &Value,
        thread_id: &str,
        message: &str,
        attachment: Value,
        controller: &AbortController,
    ) -> Outcome<(Result<HostTurn, String>, RunTurns)> {
        let scope = self.ask("skillRunScope", vec![item.clone()])?;
        let tool_directory = self.prepare_tool_directory(item, agent, &scope)?;
        let turns = RunTurns {
            tool_directory: tool_directory.as_ref().map(|directory| directory.0.clone()),
            tool_server_names: tool_directory
                .map(|directory| directory.1)
                .unwrap_or_default(),
            attachment,
            transition_on_success: Some(!is_manual_action(action)),
        };
        let mut options = self
            .correction_options(run, item, agent, action, &turns, controller)
            .await?;
        let before = self
            .pack(
                "engine",
                "skillsGivenBefore",
                json!({ "runId": prior["id"] }),
            )
            .await?;
        options.data.insert("skillsBefore".into(), before);
        let provider = self.provider_for(agent).await?;
        let stream = self.open_turn(&turns.attachment, || {
            self.open_suggesting(item, agent, text(run, "id"), &mut options, |options| {
                match &provider {
                    BuiltProvider::Claude(provider) => provider.resume(thread_id, message, options),
                    BuiltProvider::Codex(provider) => provider.resume(thread_id, message, options),
                }
            })
        });
        Ok((stream, turns))
    }

    /// A reply to a parked builtin or module step (`resumeItemHeld`'s first half): re-run where
    /// the item still is on the step that parked; a sentence that matched none of the step's
    /// answers goes to the system agent instead (EO-184).
    async fn resume_parked_builtin(
        &self,
        item: &Value,
        prior: &Value,
        requested_by: Option<&str>,
        interpret: bool,
    ) -> Outcome<()> {
        let parked_step = self.step_for_item(item)?;
        let still_there = parked_step.as_ref().is_some_and(|step| {
            matches!(text(step, "type"), "builtin" | "module")
                && step.get("entryAction") == prior.get("action")
        });
        let Some(parked_step) = parked_step.filter(|_| still_there) else {
            let prior_id = text(prior, "id");
            self.update_run(
                prior_id,
                json!({ "status": "cancelled", "endedAt": self.now() }),
            )?;
            let subject = self.run_subject(prior)?;
            self.post_comment(json!({
                "itemId": item["id"],
                "runId": prior_id,
                "author": { "type": "engine" },
                "kind": "note",
                "body": format!("{subject} was waiting for you here, but this ticket has moved to another step. That run is closed and this ticket is free to carry on."),
            }))?;
            self.announce_run(prior_id, text(item, "id"), "cancelled");
            return Ok(());
        };
        if crate::core::roles::interpretation::pending_interpretation(
            &self.store,
            item,
            prior,
            interpret,
        )?
        .is_some()
        {
            self.notify_state_change(false);
            return Ok(());
        }
        let watched = parked_step
            .get("watch")
            .is_some_and(|watch| !watch.is_null());
        let hold = if watched {
            self.seams.builtins.watch_hold()
        } else {
            Value::Null
        };
        if !hold.is_null() {
            if requested_by != Some("scheduler") {
                // Said once, to the person who has just written (EO-457).
                let name = text(&parked_step, "name");
                let body = if text(&hold, "reason") == "offline" {
                    format!(
                        "\"{name}\" will start checking again from your reply, but EO is offline, so it waits until the connection is back rather than spend a check that cannot reach anything."
                    )
                } else {
                    let until = super::route_limits::locale_string(
                        hold["until"].as_f64().unwrap_or(f64::NAN),
                    );
                    let time = until
                        .split_once(", ")
                        .map_or(until.as_str(), |(_, time)| time)
                        .to_owned();
                    format!(
                        "\"{name}\" will start checking again from your reply, but the computer has just woken, so it waits until {time} for the network to come back first."
                    )
                };
                self.post_comment(json!({
                    "itemId": item["id"],
                    "runId": prior["id"],
                    "author": { "type": "engine" },
                    "kind": "note",
                    "body": body,
                }))?;
                self.announcers.announce_item(text(item, "id"));
            }
            return Ok(());
        }
        let mut dispatch = json!({ "item": item, "agent": null, "action": prior["action"], "stepId": null, "holdingItemLock": true });
        if watched {
            dispatch["resumingWatch"] = json!(true);
        }
        self.seams.builtins.run_builtin(dispatch).await;
        Ok(())
    }
}

/// `workspaceOfRun(item, run)`: the workspace a run recorded, `{ cwd }` (`null` where it recorded
/// no directory).
pub(crate) fn workspace_of_run(run: &Value) -> Value {
    match opt_text(run, "cwd").filter(|cwd| !cwd.is_empty()) {
        Some(cwd) => json!({ "cwd": cwd }),
        None => Value::Null,
    }
}

/// The row a run carried on in its own thread is created as: the prior run's step, place,
/// thread, provider, the hashes its thread was born with, initiation, attempt and directory.
pub(crate) fn carried_run(prior: &Value, place: Value) -> Value {
    json!({
        "itemId": prior["itemId"],
        "agentId": prior["agentId"],
        "action": prior["action"],
        "stepId": prior["stepId"],
        "dispatchedIn": place["dispatchedIn"],
        "dispatchBasis": place["dispatchBasis"],
        "status": "queued",
        "threadId": prior["threadId"],
        "provider": prior["provider"],
        "instructionsHash": prior["instructionsHash"],
        "agentAttachmentsHash": prior["agentAttachmentsHash"],
        "itemFilesHash": prior["itemFilesHash"],
        "initiationId": prior["initiationId"],
        "attempt": prior["attempt"],
        "cwd": prior["cwd"],
    })
}

/// A UUID's shape (`runName.ts`'s `UUID`).
fn looks_like_uuid(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(&parts)
            .all(|(len, part)| part.len() == *len && part.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_a_reading_and_a_scenario_never_move_the_item() {
        assert!(is_manual_action("respond"));
        assert!(is_manual_action("interpret"));
        assert!(is_manual_action("scenario"));
        assert!(!is_manual_action("implement"));
        assert!(!is_manual_action("review"));
    }

    #[test]
    fn a_module_run_is_told_by_the_shape_of_its_action() {
        assert!(looks_like_uuid("0190f3a2-7b1c-7d4e-8f00-0123456789ab"));
        assert!(!looks_like_uuid("check-workspace"));
        assert!(!looks_like_uuid("0190f3a2-7b1c-7d4e-8f00-0123456789"));
    }

    #[test]
    fn a_continuation_carries_the_thread_it_was_born_with() {
        let prior = json!({
            "id": "run-1", "itemId": "item", "agentId": "agent", "action": "implement",
            "stepId": "todo", "threadId": "thread", "provider": "claude",
            "instructionsHash": "i", "agentAttachmentsHash": "a", "itemFilesHash": "f",
            "initiationId": "init", "attempt": 2, "cwd": "/work",
        });
        let row = carried_run(
            &prior,
            json!({ "dispatchedIn": ["/work"], "dispatchBasis": "stamped" }),
        );
        assert_eq!(row["status"], json!("queued"));
        for key in [
            "itemId",
            "agentId",
            "action",
            "stepId",
            "threadId",
            "provider",
            "instructionsHash",
            "agentAttachmentsHash",
            "itemFilesHash",
            "initiationId",
            "attempt",
            "cwd",
        ] {
            assert_eq!(row[key], prior[key], "{key}");
        }
        assert_eq!(row["dispatchedIn"], json!(["/work"]));
        assert_eq!(row["dispatchBasis"], json!("stamped"));
        assert_eq!(workspace_of_run(&prior), json!({ "cwd": "/work" }));
        assert_eq!(workspace_of_run(&json!({ "cwd": null })), Value::Null);
    }
}
