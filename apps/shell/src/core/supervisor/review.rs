//! The learning review on a fork of the run's finished thread (`reviewOnFork`,
//! `runSupervisor.ts:3425-3700`, EO-718): the part of S10b a run's own end reaches.
//!
//! The finished thread is forked with the review's prompt, the run's tools and a write-scoped
//! bridge token (only `memory_note` and the skill tools, `refuseCallsExcept` holding every other
//! call), and read to its end. What it wrote is what the write bridge took for it while the review
//! was registered (`reviewTurns`, `reviewWrite`: S6's `supervisor::agent_writes`); the held writes
//! of a quiet chat's review, and the quiet chats' reviews whole, are S10b's.

use serde_json::{Map, Value, json};

use super::dispatch::RunTurns;
use super::run_supervisor::{Supervisor, opt_text, text};
use super::side_call_slots::AbortController;
use super::usage_tally::{UsageTally, session_total_before};
use crate::core::providers::client::{ForkResult, TurnOptions};
use crate::core::providers::engine::BuiltProvider;
use crate::core::store::{Outcome, Thrown};
use crate::core::unported::Deps;

/// `LEARNING_REVIEW_TIMEOUT_MS`.
pub const LEARNING_REVIEW_TIMEOUT_MS: u64 = 5 * 60_000;
/// `REVIEW_STOP_GRACE_MS`.
pub const REVIEW_STOP_GRACE_MS: u64 = 2_000;
/// `MEMORY_NOTE_TOOL_NAME`, `MEMORY_READ_TOOL_NAME`.
pub const MEMORY_NOTE_TOOL_NAME: &str = "memory_note";
pub const MEMORY_READ_TOOL_NAME: &str = "memory_read";
/// `SKILL_WRITE_TOOLS`.
pub const SKILL_WRITE_TOOLS: [&str; 5] = [
    "skill_view",
    "skill_create",
    "skill_patch",
    "skill_file_write",
    "skill_file_remove",
];

impl Supervisor {
    /// `skillsLoadedByRun(db, runId)`: the skills the run loaded, in the order first loaded.
    fn skills_loaded_by_run(&self, run_id: &str) -> Outcome<Vec<String>> {
        let rows = self.store.read(|connection| {
            let mut statement = connection.prepare(
                "select json_extract(payload, '$.skillId') as \"id\" from run_events where type = 'skill_loaded' and run_id = ?1 order by seq",
            )?;
            let rows = statement.query_map([run_id], |row| row.get::<_, Option<String>>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })?;
        let mut loaded = Vec::new();
        for id in rows.into_iter().flatten() {
            if !loaded.contains(&id) {
                loaded.push(id);
            }
        }
        Ok(loaded)
    }

    /// `reviewForkOptions(run, runTurn, agent)`: the run's own turn options, as a resume of its
    /// thread takes them, without a suggested next message.
    async fn review_fork_options(
        &self,
        run: &Value,
        item: &Value,
        agent: &Value,
        action: &str,
        turns: &RunTurns,
    ) -> Outcome<Map<String, Value>> {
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
        let mut discussion = self.discussion_turn_options(item, agent).await?;
        discussion.remove("suggestNextMessage");
        data.extend(discussion);
        Ok(data)
    }

    /// `reviewOnFork(run, item, agent, scopes, kind, runTurn)`: the review's outcome, as
    /// `learningReviewEvent` records it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn review_on_fork(
        &self,
        run: &Value,
        item: &Value,
        agent: &Value,
        scopes: &Value,
        kind: &str,
        run_item: &Value,
        action: &str,
        turns: &RunTurns,
    ) -> Outcome<Value> {
        let backend = self.runs_on_provider(agent, item);
        let Some(thread_id) = opt_text(run, "threadId").map(str::to_owned) else {
            return Ok(json!({ "kind": "fell_back", "reason": "The run has no thread to fork." }));
        };
        if let Some(provider) = opt_text(run, "provider")
            && provider != backend
        {
            return Ok(
                json!({ "kind": "fell_back", "reason": format!("The run's thread is on {provider}, and {} now runs on {backend}.", text(agent, "name")) }),
            );
        }
        let provider = self.provider_for(agent).await?;
        let served: Vec<&str> = if kind == "full" {
            std::iter::once(MEMORY_NOTE_TOOL_NAME)
                .chain(SKILL_WRITE_TOOLS)
                .collect()
        } else {
            SKILL_WRITE_TOOLS.to_vec()
        };
        let bridge = self
            .seams
            .write_bridge
            .address_for_writes(text(item, "id"), &served)
            .await;
        if bridge.is_null() {
            return Ok(
                json!({ "kind": "fell_back", "reason": "EO has nowhere listening for the review's notes." }),
            );
        }
        let started_at = self.now();
        let controller = AbortController::new();
        let skill_scope = self.ask("skillRunScope", vec![item.clone()])?;
        let state = crate::core::memory::review_skills::review_skill_state(
            &json!({ "runId": run["id"], "agentId": agent["id"], "scope": skill_scope, "hold": false }),
        );
        let loaded = self.skills_loaded_by_run(text(run, "id"))?;
        let reviewable = {
            let (answers, store) = self.deps();
            crate::core::memory::review_skills::reviewable_skills(
                Deps::new(store, &answers),
                &state,
            )?
        };
        // What the review's writes over the bridge are made as (`reviewTurns`, S6), until it ends.
        let review = self.open_review_turn(text(run, "id"), text(item, "id"), state);
        let written = || {
            let review = review.review.borrow();
            (
                json!(review.entry_ids),
                json!(review.skills.written),
                !review.entry_ids.is_empty() || !review.skills.written.is_empty(),
            )
        };
        let skills: Vec<Value> = reviewable
            .iter()
            .map(|skill| {
                json!({
                    "slug": skill["slug"],
                    "description": skill["description"],
                    "loaded": loaded.iter().any(|id| id == text(skill, "id")),
                    "locked": skill["locked"],
                })
            })
            .collect();
        let guards = self.read_guards()?;
        let offered = json!({
            "skills": skills,
            "canCreate": !skill_scope["projectId"].is_null(),
            "maxBodyChars": guards["skillMaxBodyChars"],
        });
        // `usageHistoryOnThread(db, run.threadId, uuidv7())`: the whole thread, no run left out
        // (the id is minted as the TypeScript mints it).
        let none = self.store.new_id();
        let mut usage =
            UsageTally::new(session_total_before(&self.thread_usage(&thread_id, &none)?));
        let prompt = if kind == "full" {
            desktop_memory_rs::port::learning_review_prompt(scopes.clone(), offered)
        } else {
            desktop_memory_rs::port::learning_review_skills_prompt(offered)
        }
        .map_err(Thrown)?;
        let mut data = self
            .review_fork_options(run, run_item, agent, action, turns)
            .await?;
        let mut bridge = bridge;
        if super::dispatch::is_conversation_step(opt_text(item, "stepId")) {
            bridge["moduleChanges"] = json!(true);
        }
        data.insert("writeBridge".into(), bridge);
        let mut refuse = vec![json!(MEMORY_READ_TOOL_NAME)];
        refuse.extend(served.iter().map(|tool| json!(tool)));
        data.insert("refuseCallsExcept".into(), Value::Array(refuse));
        data.insert(
            "processScope".into(),
            self.pack("engine", "processScope", json!({ "runId": run["id"] }))
                .await?,
        );
        let options = TurnOptions {
            data,
            signal: Some(controller.signal()),
            ..TurnOptions::default()
        };
        // The review's limit: past it the fork is stopped and the review failed.
        let timed_out = std::rc::Rc::new(std::cell::Cell::new(false));
        {
            let (timers, controller, timed_out) = (
                std::sync::Arc::clone(&self.timers),
                controller.clone(),
                std::rc::Rc::clone(&timed_out),
            );
            let signal = controller.signal();
            tokio::task::spawn_local(async move {
                let limit = timers.sleep(LEARNING_REVIEW_TIMEOUT_MS);
                tokio::select! {
                    () = limit => {
                        timed_out.set(true);
                        controller.abort();
                    }
                    () = signal.aborted_future() => {}
                }
            });
        }
        let forked = match &provider {
            BuiltProvider::Claude(provider) => provider.fork(&thread_id, &prompt, &options).await,
            BuiltProvider::Codex(provider) => provider.fork(&thread_id, &prompt, &options).await,
        };
        let failed = |fork_thread: Value, failure: Option<String>, timed_out: bool| -> Value {
            let reason = if timed_out {
                format!(
                    "The learning review ran past its {}-minute limit and was stopped.",
                    LEARNING_REVIEW_TIMEOUT_MS / 60_000
                )
            } else if self.state.borrow().shutting_down {
                "EO shut down while the learning review was under way.".to_owned()
            } else {
                format!(
                    "The learning review's turn failed: {}",
                    failure.unwrap_or_else(|| "it ended without saying why.".into())
                )
            };
            let (entry_ids, skill_ids, _) = written();
            json!({ "kind": "failed", "entryIds": entry_ids, "skillIds": skill_ids, "reason": reason, "forkThreadId": fork_thread })
        };
        let (fork_thread, read, turn) = match forked {
            Err(message) => {
                return Ok(json!({ "kind": "fell_back", "reason": format!("failed: {message}") }));
            }
            Ok(ForkResult::Failed {
                reason, message, ..
            }) => {
                if timed_out.get() {
                    return Ok(failed(Value::Null, None, true));
                }
                return Ok(
                    json!({ "kind": "fell_back", "reason": format!("{reason}: {message}") }),
                );
            }
            Ok(ForkResult::Opened {
                thread_id,
                read,
                turn,
            }) => (thread_id, read, turn),
        };
        let mut model: Option<String> = None;
        let mut fork_copy: Option<Value> = None;
        let mut failure: Option<String> = None;
        let mut reported = false;
        let mut take = |event: &Value| match text(event, "type") {
            "thread_started" => {
                if let Some(said) = opt_text(event, "model") {
                    model = Some(said.to_owned());
                }
                if let Some(fork) = event.get("fork").filter(|fork| !fork.is_null()) {
                    fork_copy = Some(fork.clone());
                }
            }
            "usage" => {
                if usage.record(event) {
                    reported = true;
                }
            }
            "error"
                if event.get("fatal").and_then(Value::as_bool) != Some(false)
                    && failure.is_none() =>
            {
                failure = Some(text(event, "message").to_owned());
            }
            _ => {}
        };
        for event in &read {
            take(event);
        }
        loop {
            let next = {
                let next = turn.next_event();
                let aborted = controller.signal().aborted_future();
                tokio::select! {
                    biased;
                    () = aborted => None,
                    next = next => Some(next),
                }
            };
            match next {
                None => {
                    // Stopped: the turn interrupted, and given its grace to end.
                    let interrupted = turn.clone();
                    tokio::task::spawn_local(async move { interrupted.interrupt().await });
                    break;
                }
                Some(None) => break,
                Some(Some(Ok(event))) => take(&event),
                Some(Some(Err(error))) => {
                    if failure.is_none() {
                        failure = Some(error.message());
                    }
                    break;
                }
            }
        }
        let _busy = self.busy();
        let _ = turn.return_turn().await;
        if reported {
            let totals = usage.totals().to_json();
            let record = self.pack(
                "engine",
                "recordSideCall",
                json!({
                    "purpose": "learning_review",
                    "projectId": item["projectId"],
                    "itemId": item["id"],
                    "runId": run["id"],
                    "backend": backend,
                    "model": model,
                    "totals": totals,
                    "fork": fork_copy,
                    "costMicrocents": usage.cost_microcents(),
                    "startedAt": started_at,
                    "durationMs": (self.now() - started_at).max(0),
                    "outcome": if failure.is_none() && !timed_out.get() { "succeeded" } else { "failed" },
                    "reason": if failure.is_none() && !timed_out.get() { Value::Null } else if timed_out.get() { json!("timeout") } else { json!("error") },
                }),
            );
            if let Err(error) = record.await {
                eprintln!(
                    "[eo] what the learning review of run {} spent could not be recorded: {error}",
                    text(run, "id")
                );
            }
        }
        if timed_out.get() || self.state.borrow().shutting_down || failure.is_some() {
            let mut outcome = failed(json!(fork_thread), failure, timed_out.get());
            if let Some(copy) = fork_copy {
                outcome["fork"] = copy;
            }
            return Ok(outcome);
        }
        let (entry_ids, skill_ids, wrote) = written();
        let mut outcome = if wrote {
            json!({ "kind": "written", "entryIds": entry_ids, "skillIds": skill_ids, "forkThreadId": fork_thread })
        } else {
            json!({ "kind": "nothing_to_save", "forkThreadId": fork_thread })
        };
        if let Some(copy) = fork_copy {
            outcome["fork"] = copy;
        }
        Ok(outcome)
    }

    /// `usageHistoryOnThread(db, threadId, exceptRunId)`, as `ThreadRunUsage`s.
    fn thread_usage(
        &self,
        thread: &str,
        except: &str,
    ) -> Outcome<Vec<super::usage_tally::ThreadRunUsage>> {
        self.usage_history(thread, except)
    }
}
