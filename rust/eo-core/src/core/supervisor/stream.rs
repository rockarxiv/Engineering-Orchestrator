//! `processStream` (`runSupervisor.ts:5366-5808`): one turn's events, read until it says how it
//! ended.
//!
//! Every event a run's log keeps goes through the run's own [`RunEventBuffer`], the one writer of
//! its `seq` (invariant 3: appended, never rewritten). Deltas go to the live drafts, never to the
//! log; heartbeats only say the run is alive. The turn's thread, its usage and its quota are
//! handed back as they arrive. A result ends the stream; so does an error that is fatal, a budget
//! the run may not pass, or a sign-in the backend says it lost.
//!
//! The wait for the next event is the one place the run is not busy: the harness may move time,
//! or release a line, while it waits.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};

use super::run_supervisor::{MAX_DRAIN_EVENTS, Supervisor, WIND_DOWN_EVENT, text};
use super::side_call_slots::AbortSignal;
use crate::core::providers::client::{HostTurn, TurnError};
use crate::core::store::Outcome;
use crate::core::store::run_events::RunEventBuffer;

/// How a turn ended (`StreamOutcome`).
#[derive(Debug, Clone)]
pub enum StreamOutcome {
    Escalated,
    Result(Value),
    GuardTripped(String),
    SignedOut(String),
    Error { message: String, retryable: bool },
    Ended(Option<String>),
}

/// What a turn threw rather than said (`processStream`'s rethrows).
#[derive(Debug, Clone)]
pub enum StreamThrow {
    /// The run's signal was aborted: EO stopped it (`stoppedByEo`).
    Aborted,
    /// The host ended the turn with an error.
    Turn(TurnError),
    /// The store refused a write.
    Store(String),
}

/// What `processStream` is handed.
pub struct StreamContext<'a> {
    pub signal: AbortSignal,
    pub run_id: &'a str,
    pub buffer: Rc<RefCell<RunEventBuffer>>,
    pub item: &'a Value,
    pub agent: &'a Value,
    pub action: &'a str,
    pub expected_servers: &'a [String],
    pub on_thread_id: &'a dyn Fn(&str) -> Outcome<()>,
    pub on_usage: &'a dyn Fn(&Value) -> Outcome<()>,
    pub on_quota: &'a dyn Fn(&Value),
    pub push_event: &'a dyn Fn(&Value),
}

/// `attachedServersMissing(expected, reported)`: each server EO handed the agent that did not
/// start, under its own name or the plugin directory's (`plugin:<plugin>:<name>`), with the
/// backend's own word for it.
pub fn attached_servers_missing(expected: &[String], reported: &Value) -> Vec<(String, String)> {
    let reported = reported.as_array().cloned().unwrap_or_default();
    let mut missing = Vec::new();
    for name in expected {
        let qualified = crate::core::providers::plugin_directory::qualified_server_name(name);
        let found = reported
            .iter()
            .find(|entry| text(entry, "name") == qualified || text(entry, "name") == name);
        match found {
            None => missing.push((
                name.clone(),
                "the backend never reported it at all".to_owned(),
            )),
            Some(entry) if text(entry, "status") != "connected" => missing.push((
                name.clone(),
                format!("the backend reported it as \"{}\"", text(entry, "status")),
            )),
            Some(_) => {}
        }
    }
    missing
}

impl Supervisor {
    /// `processStream(stream, ctx)`.
    pub(crate) async fn process_stream(
        &self,
        stream: &HostTurn,
        ctx: &StreamContext<'_>,
    ) -> Result<StreamOutcome, StreamThrow> {
        // Set once the agent has escalated (S6): from then on the turn is only drained for its
        // accounting (KAN-24), and what it says ends nothing.
        let mut escalated = false;
        let mut remaining_drain = MAX_DRAIN_EVENTS;
        let mut final_text: Option<String> = None;
        let store = |result: Outcome<()>| result.map_err(|error| StreamThrow::Store(error.0));
        // This turn, as the agent write bridge finds it while it is read (`liveTurns`, EO-543).
        let live = self.open_live_turn(ctx.run_id, ctx.item, ctx.agent, &ctx.buffer);
        loop {
            // Not busy while the turn is quiet: the next event is the host's to send, or a
            // blocking comment posted over the bridge ends the turn (`untilTurnEnded`).
            let event = {
                let next = stream.next_event();
                let aborted = ctx.signal.aborted_future();
                let ended = live.ended();
                tokio::select! {
                    biased;
                    () = aborted => {
                        // Cutting a turn short after the escalation is its expected end.
                        if escalated {
                            return Ok(StreamOutcome::Escalated);
                        }
                        return Err(StreamThrow::Aborted);
                    }
                    event = next => Some(event),
                    () = ended, if !escalated => None,
                }
            };
            let _busy = self.busy();
            let Some(event) = event else {
                // The agent posted a blocking comment (invariant 9): its run ends here. The turn
                // is interrupted, then drained for what it spent.
                stream.interrupt().await;
                escalated = true;
                continue;
            };
            let event = match event {
                None => break,
                // A turn whose process could not be confirmed gone ends the run, escalated or not.
                Some(Err(error @ TurnError::TurnNotEnded { .. })) => {
                    return Err(StreamThrow::Turn(error));
                }
                // The backend objecting to being cut short is the wind-down's end, not a failure.
                Some(Err(_)) if escalated => return Ok(StreamOutcome::Escalated),
                Some(Err(error)) => return Err(StreamThrow::Turn(error)),
                Some(Ok(event)) => event,
            };
            if ctx.signal.aborted() {
                if escalated {
                    return Ok(StreamOutcome::Escalated);
                }
                return Err(StreamThrow::Aborted);
            }
            self.note_activity(ctx.run_id, &event);
            let kind = text(&event, "type").to_owned();
            match kind.as_str() {
                "heartbeat" | "prompt_suggestion" => continue,
                "output_delta" => {
                    self.live_drafts.append(
                        ctx.run_id,
                        text(ctx.item, "id"),
                        text(&event, "stream"),
                        text(&event, "text"),
                    );
                    continue;
                }
                "skills_delivered" | "skill_loaded" => {
                    store(self.record_skill_usage(
                        ctx.run_id,
                        &ctx.buffer,
                        ctx.item,
                        ctx.agent,
                        &event,
                    ))?;
                    continue;
                }
                _ => {}
            }
            let logged = if escalated && kind == "error" {
                WIND_DOWN_EVENT
            } else {
                kind.as_str()
            };
            let seq = ctx
                .buffer
                .borrow_mut()
                .append(&self.store, ctx.run_id, &json!(logged), &event)
                .map_err(|error| StreamThrow::Store(error.0))?;
            let seq = seq.as_f64().unwrap_or(0.0);
            match kind.as_str() {
                "output" | "tool_call" => self.live_drafts.settle(ctx.run_id, seq, Some("text")),
                "reasoning" => self.live_drafts.settle(ctx.run_id, seq, Some("reasoning")),
                "error" => self.live_drafts.settle(ctx.run_id, seq, None),
                _ => {}
            }
            (ctx.push_event)(&event);

            if escalated {
                if kind == "usage" {
                    store((ctx.on_usage)(&event))?;
                }
                remaining_drain -= 1;
                if remaining_drain == 0 {
                    return Ok(StreamOutcome::Escalated);
                }
                continue;
            }
            match kind.as_str() {
                "thread_started" => {
                    store((ctx.on_thread_id)(text(&event, "threadId")))?;
                }
                "compacted" => {
                    // The brief restated after a compaction (EO-180), S7's.
                    store(self.restate_brief_after_compaction(
                        stream,
                        ctx.run_id,
                        ctx.item,
                        ctx.action,
                        &ctx.buffer,
                    ))?;
                }
                "server_status" => {
                    let missing = attached_servers_missing(ctx.expected_servers, &event["servers"]);
                    if !missing.is_empty() {
                        let name = text(ctx.agent, "name");
                        let (given, them) = if missing.len() == 1 {
                            ("an MCP server that did not start".to_owned(), "it")
                        } else {
                            (
                                format!("{} MCP servers that did not start", missing.len()),
                                "them",
                            )
                        };
                        let lines: Vec<String> = missing
                            .iter()
                            .map(|(server, detail)| format!("- **{server}** — {detail}"))
                            .collect();
                        let body = format!(
                            "{name} was given {given}, and is running without {them}:\n\n{}\n\nCheck the server's command or URL on the Servers screen, and whether every secret it declares has a value.",
                            lines.join("\n")
                        );
                        store(
                            self.post_comment(json!({ "itemId": text(ctx.item, "id"), "runId": ctx.run_id, "author": { "type": "engine" }, "kind": "note", "body": body }))
                                .map(|_| ()),
                        )?;
                    }
                }
                "tool_call" | "file_edit" => {
                    final_text = None;
                }
                "output" => {
                    final_text = None;
                    let constrained =
                        event.get("schemaConstrained").and_then(Value::as_bool) == Some(true);
                    let said = text(&event, "text").to_owned();
                    let fenced = core_schemas_clarification_rs::port::parse_if_fenced(json!(said))
                        .unwrap_or(Value::Null);
                    if !constrained && !fenced.is_string() {
                        final_text = Some(said);
                    }
                }
                "usage" => {
                    store((ctx.on_usage)(&event))?;
                    if !Self::is_system_agent(ctx.agent)
                        && let Some(reason) = self.seams.guards.budget_stop(text(ctx.item, "id"))
                    {
                        return Ok(StreamOutcome::GuardTripped(reason));
                    }
                }
                "quota" => (ctx.on_quota)(&event),
                "result" => {
                    // A turn that asked for a suggested reply (EO-809) is read on past its
                    // `result` beside the run's ending rather than ended there.
                    self.seams.assistant.after_result(stream);
                    return Ok(StreamOutcome::Result(event["data"].clone()));
                }
                "error" => {
                    let fatal = event.get("fatal").and_then(Value::as_bool) != Some(false);
                    if event.get("budget").and_then(Value::as_bool) == Some(true) {
                        let reason = self.seams.guards.budget_stop(text(ctx.item, "id")).unwrap_or_else(|| {
                            "Stopped at what this run was allowed to spend — the item's budget or the day's — before the turn could go past it. Raise the budget on the Guardrails screen to let it go on.".into()
                        });
                        return Ok(StreamOutcome::GuardTripped(reason));
                    }
                    if event.get("signIn").and_then(Value::as_bool) == Some(true) && fatal {
                        return Ok(StreamOutcome::SignedOut(text(&event, "message").to_owned()));
                    }
                    if fatal {
                        return Ok(StreamOutcome::Error {
                            message: text(&event, "message").to_owned(),
                            retryable: event
                                .get("retryable")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                        });
                    }
                }
                _ => {}
            }
        }
        Ok(if escalated {
            StreamOutcome::Escalated
        } else {
            StreamOutcome::Ended(final_text)
        })
    }

    /// `noteActivity(runId, event)`: what the inactivity guard reads (S9's, [`super::inactivity`]).
    fn note_activity(&self, run_id: &str, event: &Value) {
        self.note_run_activity(run_id, event);
    }

    /// `recordSkillUsage(runId, buffer, item, agent, event)` (EO-718): the skills a run was
    /// given, once, and each it loaded, once.
    fn record_skill_usage(
        &self,
        run_id: &str,
        buffer: &Rc<RefCell<RunEventBuffer>>,
        item: &Value,
        agent: &Value,
        event: &Value,
    ) -> Outcome<()> {
        if text(event, "type") == "skills_delivered" {
            if self.state.borrow().run_skills.contains_key(run_id) {
                return Ok(());
            }
            let slugs = event["slugs"].as_array().cloned().unwrap_or_default();
            let mut by_slug: Vec<(String, String)> = Vec::new();
            let mut hashes = Vec::new();
            if !slugs.is_empty() {
                let scope = self.ask("skillRunScope", vec![item.clone()])?;
                let resolved = self.ask(
                    "resolveAgentAttachmentsForRun",
                    vec![agent["id"].clone(), scope],
                )?;
                let deliverable =
                    crate::core::providers::plugin_directory::deliverable_attachments(&resolved);
                let scoped = deliverable["skills"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                for (index, slug) in slugs.iter().enumerate() {
                    let slug = slug.as_str().unwrap_or_default();
                    let Some(skill) = scoped.iter().find(|skill| text(skill, "slug") == slug)
                    else {
                        continue;
                    };
                    if by_slug.iter().any(|(known, _)| known == slug) {
                        continue;
                    }
                    by_slug.push((slug.to_owned(), text(skill, "id").to_owned()));
                    if let Some(hash) = event["contentHashes"].get(index) {
                        hashes.push(hash.clone());
                    }
                }
            }
            self.state
                .borrow_mut()
                .run_skills
                .insert(run_id.to_owned(), (by_slug.clone(), Vec::new()));
            let changes = event.get("changes").filter(|changes| !changes.is_null());
            if by_slug.is_empty() && changes.is_none() {
                return Ok(());
            }
            let mut delivered = json!({
                "type": "skills_delivered",
                "skillIds": by_slug.iter().map(|(_, id)| json!(id)).collect::<Vec<_>>(),
                "slugs": by_slug.iter().map(|(slug, _)| json!(slug)).collect::<Vec<_>>(),
            });
            if hashes.len() == by_slug.len() && !by_slug.is_empty() {
                delivered["contentHashes"] = Value::Array(hashes);
            }
            if let Some(changes) = changes {
                delivered["changes"] = changes.clone();
            }
            buffer.borrow_mut().append(
                &self.store,
                run_id,
                &json!("skills_delivered"),
                &delivered,
            )?;
            return Ok(());
        }
        let slug = text(event, "slug");
        let skill_id = {
            let mut state = self.state.borrow_mut();
            let Some((by_slug, loaded)) = state.run_skills.get_mut(run_id) else {
                return Ok(());
            };
            let Some((_, skill_id)) = by_slug.iter().find(|(known, _)| known == slug) else {
                return Ok(());
            };
            if loaded.contains(skill_id) {
                return Ok(());
            }
            let skill_id = skill_id.clone();
            loaded.push(skill_id.clone());
            skill_id
        };
        buffer.borrow_mut().append(
            &self.store,
            run_id,
            &json!("skill_loaded"),
            &json!({ "type": "skill_loaded", "skillId": skill_id, "slug": slug }),
        )?;
        Ok(())
    }
}
