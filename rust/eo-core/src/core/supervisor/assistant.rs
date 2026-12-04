//! The assistant (rust/W7D.md, S11): what `runSupervisor.ts` does for a conversation's turns
//! besides running them — `prewarmConversation` and `warmedProviders` (`:7354-7431`), the
//! suggested replies' wiring (`suggestedReplies.wrap`, `reading.afterResult`, `suggestedReplyMade`,
//! `dropSuggestedReply`, with `suggestionSpendReported`'s two reports, `:4160-4245`), and
//! `validateResult`'s checks of a conversation's answer (`:5105-5160`). The live drafts were
//! wired with the spine (S5, `stream.rs`); `liveDrafts.ts` and `suggestedReplies.ts` themselves
//! are S2's.
//!
//! A warm backend is a process with no turn in it: nothing is recorded and no run exists. Every
//! decision it is started with is the one `dispatchHeld` makes for that turn, from the same
//! functions, so the dispatch can adopt it — the provider host adopts a warm process only when
//! the options match exactly.
//!
//! The assistant is not step-owning (invariant 4): what it writes here is what the TypeScript
//! writes, and nothing else — a suggestion's spend as a `prompt_suggestion` side call, what became
//! of one as a `suggested_reply` event on its run. A suggestion itself is pushed and never stored.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::dispatch::is_conversation_step;
use super::manual_dispatch::conversation_action_for;
use super::run_supervisor::{ASSIST_ACTION, Supervisor, opt_text, text};
use super::seams::{Assistant, LocalFuture};
use super::suggested_replies::{self, Asked, SuggestedReplies, TurnStream};
use crate::core::actor::Core;
use crate::core::bus::{Announcement, Kind};
use crate::core::providers::client::{HostTurn, ReportingFn, TurnOptions};
use crate::core::providers::engine::BuiltProvider;
use crate::core::store::{Outcome, runs};
use crate::core::timers::Timers;
use crate::core::unported::Deps;

/// `SUGGESTED_REPLY_EVENT` (`@eo/core`): what became of a run's suggested next message.
pub const SUGGESTED_REPLY_EVENT: &str = "suggested_reply";
/// `SCENARIO_ACTION`.
const SCENARIO_ACTION: &str = "scenario";
/// `MICROCENTS_PER_CENT` (`@eo/core`'s `side-calls.ts`).
const MICROCENTS_PER_CENT: f64 = 1_000_000.0;

/// S5's [`Assistant`] seam made real.
pub struct SupervisorAssistant {
    supervisor: Rc<RefCell<Weak<Supervisor>>>,
    /// `warmedProviders`: every provider asked to warm a backend and for whom, in the order asked
    /// (a `Map` keyed by provider), so a pause can let go of what it holds and a quit of all of it.
    warmed: Rc<RefCell<Vec<(BuiltProvider, Value)>>>,
    /// `createSuggestedReplies({ onSuggestion })`, pushing each as `assist:suggestion`.
    replies: SuggestedReplies,
    /// `asked`: the turns that asked for a suggestion, by the turn (a `WeakMap` by stream there).
    asked: RefCell<HashMap<String, Asked>>,
    /// The turns handed on after their `result`: the run's letting go is not the turn's end.
    handed: RefCell<HashSet<String>>,
}

impl SupervisorAssistant {
    pub fn new(timers: Arc<dyn Timers>) -> Rc<Self> {
        let supervisor: Rc<RefCell<Weak<Supervisor>>> = Rc::new(RefCell::new(Weak::new()));
        let pushing = Rc::clone(&supervisor);
        // A suggested reply for an assistant chat (EO-809), to whichever window has it open.
        // Shown and never stored, so the push carries the text (`engine.ts`'s `onSuggestedReply`).
        let replies = SuggestedReplies::new(
            move |reply: Value| {
                if let Some(supervisor) = pushing.borrow().upgrade() {
                    supervisor.store.push("assist:suggestion", reply);
                }
            },
            None,
            timers,
        );
        Rc::new(Self {
            supervisor,
            warmed: Rc::new(RefCell::new(Vec::new())),
            replies,
            asked: RefCell::new(HashMap::new()),
            handed: RefCell::new(HashSet::new()),
        })
    }

    /// The supervisor these answer for, once it is made, and what the engine heard on the bus: a
    /// person saying anything in a chat is past the reply a suggestion was for (EO-809) — one
    /// still being made is stopped, and one that comes later is not shown (`engine.ts:624-630`).
    pub fn bind(self: &Rc<Self>, core: &Rc<Core>, supervisor: &Rc<Supervisor>) {
        *self.supervisor.borrow_mut() = Rc::downgrade(supervisor);
        let weak = Rc::downgrade(self);
        let _ = core
            .bus
            .subscribe(Kind::CommentPosted, move |announcement| {
                let (Some(assistant), Announcement::CommentPosted { comment_id, .. }) =
                    (weak.upgrade(), announcement)
                else {
                    return Ok(());
                };
                let Some(supervisor) = assistant.supervisor() else {
                    return Ok(());
                };
                let comment =
                    crate::core::store::comments::get_comment(&supervisor.store, comment_id)
                        .map_err(|error| error.0)?;
                if let Some(comment) = comment
                    && opt_text(&comment, "authorType") == Some("human")
                {
                    assistant.replies.drop_chat(text(&comment, "itemId"));
                }
                Ok(())
            });
    }

    fn supervisor(&self) -> Option<Rc<Supervisor>> {
        self.supervisor.borrow().upgrade()
    }
}

/// `warmedProviders.set(provider, agent)`.
fn note_warmed(
    warmed: &RefCell<Vec<(BuiltProvider, Value)>>,
    provider: BuiltProvider,
    agent: Value,
) {
    let mut warmed = warmed.borrow_mut();
    if let Some(entry) = warmed
        .iter_mut()
        .find(|(held, _)| same_provider(held, &provider))
    {
        entry.1 = agent;
    } else {
        warmed.push((provider, agent));
    }
}

fn same_provider(a: &BuiltProvider, b: &BuiltProvider) -> bool {
    a.same(b)
}

/// A run's turn, as the suggested replies read it: its events, and its letting go.
struct HostTurnStream(HostTurn);

impl TurnStream for HostTurnStream {
    fn next(&mut self) -> suggested_replies::LocalFuture<Option<Result<Value, String>>> {
        let turn = self.0.clone();
        Box::pin(async move {
            turn.next_event()
                .await
                .map(|event| event.map_err(|error| error.message()))
        })
    }

    fn finish(&mut self) -> suggested_replies::LocalFuture<()> {
        let turn = self.0.clone();
        Box::pin(async move {
            let _ = turn.return_turn().await;
        })
    }
}

impl Assistant for SupervisorAssistant {
    fn drop_warm(&self, all: bool) {
        let supervisor = self.supervisor();
        let warmed = std::mem::take(&mut *self.warmed.borrow_mut());
        let mut kept = Vec::new();
        for (provider, agent) in warmed {
            // `pause` lets go of what is warmed for a turn that no longer starts (`heldBack`);
            // a quit of all of it.
            let drop = all
                || supervisor.as_ref().is_none_or(|supervisor| {
                    supervisor.held_back(Some(&agent), None).unwrap_or(true)
                });
            if drop {
                provider.drop_warm();
            } else {
                kept.push((provider, agent));
            }
        }
        self.warmed.borrow_mut().extend(kept);
    }

    fn prewarm(&self, item_id: String, agent_id: String) -> LocalFuture<Result<bool, String>> {
        let supervisor = self.supervisor();
        let warmed = Rc::clone(&self.warmed);
        Box::pin(async move {
            let Some(supervisor) = supervisor else {
                return Ok(false);
            };
            match supervisor.prewarm_conversation(&item_id, &agent_id).await {
                Ok(Some((provider, agent))) => {
                    note_warmed(&warmed, provider, agent);
                    Ok(true)
                }
                Ok(None) => Ok(false),
                Err(error) => Err(error.0),
            }
        })
    }

    fn opening_turn(
        &self,
        item: &Value,
        agent: &Value,
        run_id: &str,
        turn: &mut TurnOptions,
    ) -> Option<Asked> {
        // `suggestionSpendReported`: every run's turn reports what making a suggestion spent, and
        // what became of it, where its backend makes one.
        let reports = self.supervisor.clone();
        let (spent_item, spent_agent, spent_run) = (item.clone(), agent.clone(), run_id.to_owned());
        let on_spend: ReportingFn = Rc::new(move |spend: &Value| {
            if let Some(supervisor) = reports.borrow().upgrade() {
                supervisor.record_suggestion_spend(&spent_run, &spent_agent, &spent_item, spend);
            }
            Ok(())
        });
        let reports = self.supervisor.clone();
        let outcome_run = run_id.to_owned();
        let on_outcome: ReportingFn = Rc::new(move |outcome: &Value| {
            if let Some(supervisor) = reports.borrow().upgrade() {
                supervisor.record_suggestion_outcome(&outcome_run, outcome);
            }
            Ok(())
        });
        turn.on_suggestion_spend = Some(on_spend);
        turn.on_suggestion_outcome = Some(on_outcome);
        // `suggestedReplies.wrap(provider, item.id, run.id)`: a newer turn on the item stops a
        // suggestion still being made after the last one; one asking for a suggestion is opened
        // so that it can be stopped after its result (EO-809).
        let suggest = turn.data.get("suggestNextMessage") == Some(&Value::Bool(true));
        let opened = self
            .replies
            .open(text(item, "id"), run_id, suggest, turn.signal.as_ref());
        if let Some(signal) = opened.signal {
            turn.signal = Some(signal);
        }
        opened.asked
    }

    fn opened_turn(&self, turn: &HostTurn, asked: Asked) {
        self.asked.borrow_mut().insert(turn.id().to_owned(), asked);
    }

    fn after_result(&self, turn: &HostTurn) {
        let Some(asked) = self.asked.borrow_mut().remove(turn.id()) else {
            return;
        };
        if !self.handed.borrow_mut().insert(turn.id().to_owned()) {
            return;
        }
        let mut reading = self
            .replies
            .reading(Box::new(HostTurnStream(turn.clone())), Some(asked));
        reading.after_result();
    }

    fn handed_on(&self, turn: &HostTurn) -> bool {
        self.asked.borrow_mut().remove(turn.id());
        self.handed.borrow_mut().remove(turn.id())
    }

    fn suggested_reply_made(&self, conversation_id: &str, run_id: &str) -> bool {
        self.replies.made(conversation_id, run_id)
    }

    fn drop_suggested_reply(&self, conversation_id: &str) {
        self.replies.drop_chat(conversation_id);
    }
}

impl Supervisor {
    /// Opens a run's turn through the suggested replies (`suggestedReplies.wrap`): `open` is the
    /// provider's `start` or `resume` with the options as they leave here.
    pub(crate) fn open_suggesting(
        &self,
        item: &Value,
        agent: &Value,
        run_id: &str,
        turn: &mut TurnOptions,
        open: impl FnOnce(&TurnOptions) -> Result<HostTurn, String>,
    ) -> Result<HostTurn, String> {
        let asked = self.seams.assistant.opening_turn(item, agent, run_id, turn);
        let opened = open(turn);
        if let (Ok(turn), Some(asked)) = (&opened, asked) {
            self.seams.assistant.opened_turn(turn, asked);
        }
        opened
    }

    /// `prewarmConversation(itemId, agentId)`: the backend for the turn a person is typing,
    /// started (`AgentProvider.prewarm`); the provider and agent to keep, where it was.
    pub(crate) async fn prewarm_conversation(
        &self,
        item_id: &str,
        agent_id: &str,
    ) -> Outcome<Option<(BuiltProvider, Value)>> {
        if self.shelved(item_id)? {
            return Ok(None);
        }
        let item = self.get_item(item_id)?;
        let action =
            conversation_action_for(item.as_ref().and_then(|item| opt_text(item, "stepId")));
        let agent = self.get_agent(agent_id)?;
        let (Some(item), Some(action), Some(agent)) = (item, action, agent) else {
            return Ok(None);
        };
        if !self.is_agent_available(&agent).await? || self.held_back(Some(&agent), Some(item_id))? {
            return Ok(None);
        }
        if self.item_has_active_run(item_id)? {
            return Ok(None);
        }
        let provider = self.provider_for(&agent, &item).await?;
        // A dispatch already in its preflight holds the lock and is about to start this turn
        // itself; and the tool directory is its to write.
        if self.item_lock.is_held(item_id) {
            return Ok(None);
        }

        let prepared = self.prepare_workspace(&item, action).await?;
        if prepared.get("ok").and_then(Value::as_bool) != Some(true) {
            return Ok(None);
        }
        let workspace = prepared["workspace"].clone();
        let cwd = text(&workspace, "cwd").to_owned();
        let reuses = self
            .pack(
                "registry",
                "reusesThreadPerItem",
                json!({ "agentId": agent_id, "action": action }),
            )
            .await?
            .as_bool()
            .unwrap_or(false);
        let reuse = if reuses {
            let (answers, store) = self.deps();
            Some(super::thread_reuse::find_reusable_thread(
                Deps::new(store, &answers),
                &json!({ "itemId": item_id, "agent": agent, "cwd": cwd }),
            )?)
        } else {
            None
        };
        let scope = self.ask("skillRunScope", vec![item.clone()])?;
        let attachments = {
            let (answers, _) = self.deps();
            crate::core::providers::fingerprint::agent_attachments_hash(&answers, agent_id, &scope)?
        };
        let resuming = match &reuse {
            Some(reuse)
                if text(reuse, "kind") == "resume" && !reuse["run"]["threadId"].is_null() =>
            {
                let verdict = {
                    let (answers, _) = self.deps();
                    crate::core::providers::fingerprint::agent_tool_surface_verdict(
                        &answers,
                        opt_text(&reuse["run"], "agentAttachmentsHash"),
                        agent_id,
                        &scope,
                    )?
                };
                (verdict == "same").then(|| text(&reuse["run"], "threadId").to_owned())
            }
            _ => None,
        };
        // Not asked whether the sandbox can start: a prewarm never launches a sandboxed turn.
        let attachment = self.attach_unchecked(&item, &agent, &workspace).await?;
        // What the turn is told that has to be asked, asked before the recheck, so that nothing
        // waits between the recheck and the warm start.
        let output_schema = self.output_schema(&item, &agent, action).await?;
        let conversation = self.discussion_turn_options(&item, &agent).await?;
        let bridge = self.seams.write_bridge.address_for(item_id).await;
        // In a scope of its own with the run's memory limit (EO-738); no run exists yet, so it is
        // filed under the conversation.
        let process_scope = self.process_scope(&format!("warm:{item_id}")).await?;
        if self.held_back(Some(&agent), Some(item_id))? || self.item_has_active_run(item_id)? {
            return Ok(None);
        }
        let tool_directory = self.prepare_tool_directory(&item, &agent, &scope)?;

        let mut turn = Map::new();
        match &resuming {
            Some(thread_id) => {
                turn.insert("kind".into(), json!("resume"));
                turn.insert("threadId".into(), json!(thread_id));
            }
            None => {
                turn.insert("kind".into(), json!("start"));
                turn.insert("instructions".into(), agent["instructions"].clone());
            }
        }
        turn.insert("cwd".into(), json!(cwd));
        if !output_schema.is_null() {
            turn.insert("outputSchema".into(), output_schema);
        }
        for (key, value) in conversation {
            turn.insert(key, value);
        }
        if let Some((path, _)) = &tool_directory {
            turn.insert("toolDirectory".into(), json!(path));
        }
        if let Some(server) = attachment["mcpServers"]
            .as_array()
            .and_then(|servers| servers.first())
        {
            turn.insert("repositoryMcp".into(), server.clone());
        }
        for key in ["fence", "sandbox"] {
            if let Some(value) = attachment.get(key).filter(|value| !value.is_null()) {
                turn.insert(key.into(), value.clone());
            }
        }
        if let Some(source) = self.attach_source_of(&item, &json!({ "id": item_id, "cwd": cwd }))? {
            turn.insert("attachFrom".into(), source);
        }
        let memory_scopes = self.turn_memory_scopes(&item)?;
        if !memory_scopes.as_array().is_none_or(Vec::is_empty) {
            turn.insert(
                "memoryScopes".into(),
                crate::core::memory::dispatch::memory_read_scopes(&memory_scopes),
            );
        }
        if !bridge.is_null() {
            let mut bridge = bridge;
            if is_conversation_step(opt_text(&item, "stepId")) {
                bridge["moduleChanges"] = json!(true);
            }
            turn.insert("writeBridge".into(), bridge);
        }
        turn.insert("processScope".into(), process_scope);
        turn.insert("warmKey".into(), json!(attachments));
        let warm = TurnOptions::of(Value::Object(turn));
        provider.prewarm(&warm);
        Ok(Some((provider, agent)))
    }

    /// Whether a run of the item's is queued or going.
    fn item_has_active_run(&self, item_id: &str) -> Outcome<bool> {
        let active = runs::list_active_runs(&self.store)?;
        Ok(active
            .as_array()
            .is_some_and(|active| active.iter().any(|run| text(run, "itemId") == item_id)))
    }

    /// `attachWorkspace(item, agent, workspace, { checkSandbox: false })`: what the workspace
    /// lends the agent, its sandbox on it, and nothing asked about whether that sandbox starts.
    async fn attach_unchecked(
        &self,
        item: &Value,
        agent: &Value,
        workspace: &Value,
    ) -> Outcome<Value> {
        let slug = self.kind_slug(item)?;
        let attached = match self.core_kind(&slug) {
            Some(kind) => {
                let (answers, store) = self.deps();
                kind.attach(Deps::new(store, &answers))?
            }
            None => {
                self.pack("kinds", "attach", json!({ "slug": slug, "itemId": text(item, "id"), "agentId": text(agent, "id"), "workspace": workspace }))
                    .await?
            }
        };
        self.pack(
            "engine",
            "withAgentSandbox",
            json!({ "attachment": attached, "agentId": text(agent, "id"), "itemId": text(item, "id"), "cwd": workspace["cwd"], "checkSandbox": false }),
        )
        .await
    }

    /// `validateResult`'s checks of a conversation's answer, once it has passed its schema: a
    /// scenario report held to the stored run of its case (EO-356), a change named by reference
    /// resolved as posting would (EO-814), and for the assistant the action definitions a draft
    /// proposes (EO-426), the pipelines its proposals name (EO-440, EO-441) and the trial its
    /// design card would make (EO-833). The sentence the turn is sent back with, or none.
    pub(crate) async fn conversation_result_problem(
        &self,
        item: &Value,
        action: &str,
        value: &Value,
        run_id: &str,
    ) -> Outcome<Option<String>> {
        if action == SCENARIO_ACTION
            && let Some(problem) =
                crate::core::roles::scenario::scenario_result_problem(&self.store, item, value)?
        {
            return Ok(Some(problem));
        }
        if action == ASSIST_ACTION || action == SCENARIO_ACTION {
            let room = if action == ASSIST_ACTION {
                "assist"
            } else {
                "scenario"
            };
            if let Some(problem) = self.change_reference_problem(item, run_id, room, value)? {
                return Ok(Some(problem));
            }
        }
        if action != ASSIST_ACTION {
            return Ok(None);
        }
        // `proposedActionsProblem(registryFor(item), reply)`: the registry is the pack's fold,
        // asked of it; nothing to ask of a reply proposing no action.
        let proposes_actions = value.get("actions").is_some_and(|actions| {
            !actions.is_null() && actions.as_array().is_none_or(|list| !list.is_empty())
        });
        if value.is_object() && proposes_actions {
            let problem = self
                .pack(
                    "registry",
                    "proposedActionsProblem",
                    json!({ "itemId": text(item, "id"), "value": value }),
                )
                .await?;
            if let Some(problem) = problem.as_str() {
                return Ok(Some(problem.to_owned()));
            }
        }
        let problem = crate::core::roles::discussion_apply::proposed_pipeline_problem(
            &self.store,
            &item["projectId"],
            value,
        )?;
        if let Some(problem) = problem.as_str() {
            return Ok(Some(problem.to_owned()));
        }
        // The turn's lines so far, written down first: a draft of a pipeline is read as its card
        // will be, against the pipeline this turn read.
        self.flush_run_events(run_id);
        self.proposed_trial_problem(item, run_id, value).await
    }

    /// `changeReferenceProblem(db, item, runId, room, value)` (EO-814).
    fn change_reference_problem(
        &self,
        item: &Value,
        run_id: &str,
        room: &str,
        value: &Value,
    ) -> Outcome<Option<String>> {
        if !value.is_object() {
            return Ok(None);
        }
        let Some(proposal_id) = value
            .get("changeProposalId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            return Ok(None);
        };
        let module_id = if room == "scenario" {
            crate::core::roles::scenario::scenario_module_id_of(item)
        } else {
            None
        };
        if room == "scenario" && module_id.is_none() {
            return Ok(Some("`changeProposalId` names a change, but this conversation is not about a module, so there is nothing to apply one to. Set it to null.".into()));
        }
        let mut expected = json!({ "itemId": item["id"], "runId": run_id, "room": room });
        if let Some(module_id) = module_id {
            expected["moduleId"] = json!(module_id);
        }
        let drawn = {
            let (answers, store) = self.deps();
            crate::core::roles::module_change_proposals::draw_referenced_module_change(
                Deps::new(store, &answers),
                proposal_id,
                &expected,
            )?
        };
        Ok((drawn.get("ok") != Some(&Value::Bool(true))).then(|| {
            format!(
                "`changeProposalId` is \"{proposal_id}\", which EO cannot offer as a card: {}",
                text(&drawn, "reason")
            )
        }))
    }

    /// `proposedTrialProblem(db, conversation, runId, reply)` (EO-833): only a reply with a draft
    /// and a trial plan has a trial to make, and making one is Approve design's own work in a
    /// transaction always rolled back — the trial design's, asked of the backend where the core
    /// does not answer Approve design (C8b).
    async fn proposed_trial_problem(
        &self,
        item: &Value,
        run_id: &str,
        value: &Value,
    ) -> Outcome<Option<String>> {
        let Some(output) = crate::core::roles::assist_output::assist_output(value) else {
            return Ok(None);
        };
        if output.get("trial").is_none_or(Value::is_null) || output.get("draft").is_none() {
            return Ok(None);
        }
        // Where the core answers the assistant's presses itself (no backend behind it, W8 C8b),
        // Approve design is the core's, and so is this: its own work, done and taken back.
        if crate::core::channels::assist_view::installed().is_some() {
            let (answers, store) = self.deps();
            return crate::core::trials::design::proposed_trial_problem(
                Deps::new(store, &answers),
                item,
                run_id,
                value,
            );
        }
        let problem = self
            .pack(
                "assist",
                "proposedTrialProblem",
                json!({ "itemId": text(item, "id"), "runId": run_id, "value": value }),
            )
            .await?;
        Ok(problem.as_str().map(str::to_owned))
    }

    /// `activeEventBuffers.get(runId)?.flush()`.
    fn flush_run_events(&self, run_id: &str) {
        let buffer = self
            .state
            .borrow()
            .active
            .iter()
            .find(|(id, _)| id == run_id)
            .and_then(|(_, active)| active.buffer.clone());
        if let Some(buffer) = buffer
            && let Err(error) = buffer.borrow_mut().flush(&self.store)
        {
            self.warn("a run's events could not be written", &error);
        }
    }

    /// `recordSuggestionSpend(runId, agent, item, spend)` (EO-808): what making a run's suggested
    /// next message spent, as a `prompt_suggestion` side call's row. Never throws.
    fn record_suggestion_spend(&self, run_id: &str, agent: &Value, item: &Value, spend: &Value) {
        let usage = &spend["usage"];
        let completed = spend.get("completed").and_then(Value::as_bool) == Some(true);
        let cost_microcents = match usage.get("costMicrocents").filter(|cost| !cost.is_null()) {
            Some(cost) => cost.clone(),
            None => json!(
                (usage
                    .get("costCents")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    * MICROCENTS_PER_CENT)
                    .round()
            ),
        };
        let row = json!({
            "purpose": "prompt_suggestion",
            "projectId": item.get("projectId").cloned().unwrap_or(Value::Null),
            "itemId": item["id"],
            "runId": run_id,
            "backend": self.runs_on_provider(agent, item),
            "model": usage.get("model").cloned().unwrap_or(Value::Null),
            "totals": {
                "tokensIn": usage["tokensIn"],
                "tokensOut": usage["tokensOut"],
                "cacheReadTokens": usage.get("cacheReadTokens").cloned().unwrap_or(Value::Null),
                "cacheWriteTokens": usage.get("cacheWriteTokens").cloned().unwrap_or(Value::Null),
            },
            "fork": spend.get("fork").cloned().unwrap_or(Value::Null),
            "costMicrocents": cost_microcents,
            "startedAt": spend["startedAt"],
            "durationMs": spend["durationMs"],
            "outcome": if completed { "succeeded" } else { "failed" },
            "reason": if completed { Value::Null } else { json!("error") },
        });
        let me = self.this();
        let run_id = run_id.to_owned();
        self.spawn(async move {
            if let Err(error) = me.pack("engine", "recordSideCall", row).await {
                eprintln!(
                    "[eo] what the suggested reply after run {run_id} spent could not be recorded: {error}"
                );
            }
        });
    }

    /// `recordSuggestionOutcome(runId, outcome)` (EO-810): a `suggested_reply` event on the run,
    /// through its buffer while it has one (`appendDebugRow`). Never throws.
    fn record_suggestion_outcome(&self, run_id: &str, outcome: &Value) {
        if let Err(error) = self.append_debug_row(run_id, SUGGESTED_REPLY_EVENT, outcome) {
            eprintln!(
                "[eo] what became of the suggested reply after run {run_id} could not be recorded: {error}"
            );
        }
    }

    /// `appendDebugRow(runId, type, payload)`: through the run's buffer, flushed, while it is
    /// driven; straight to the record otherwise. Then the run's progress is pushed.
    fn append_debug_row(&self, run_id: &str, kind: &str, payload: &Value) -> Outcome<()> {
        let buffer = self
            .state
            .borrow()
            .active
            .iter()
            .find(|(id, _)| id == run_id)
            .and_then(|(_, active)| active.buffer.clone());
        match buffer {
            Some(buffer) => {
                let mut buffer = buffer.borrow_mut();
                buffer.append(&self.store, run_id, &json!(kind), payload)?;
                buffer.flush(&self.store)?;
            }
            None => self
                .record
                .append_run_event(&self.store, run_id, kind, payload)?,
        }
        self.store.push("runs:progress", json!({ "runId": run_id }));
        Ok(())
    }
}
