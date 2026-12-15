//! Mentions and replies (rust/W7D.md, S7): the scheduler's second door (`runSupervisor.ts`,
//! R-02) — `executeRespond`, `executeInterpret` and `executeRerun` with the refusals that close a
//! mention as they answer it (`deferRerun`, `refuseRerun`, `refuseArchivedMention`,
//! `refuseOutOfProjectMention`, `refuseMentionDepth`), `stepAuthorisationBlocker`, and
//! `deferredReplyItemIds`, the parked items a reply is waiting on.
//!
//! Nothing here moves an item (invariant 1): a reply and an interpretation are dispatched with
//! `transitionOnSuccess: false`, and a rerun routes only through the run's own result. Every way a
//! person's request is turned back is a comment, the mention closed with it so the next tick does
//! not say it again (invariant 8).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use serde_json::{Value, json};

use super::asked::JsSet;
use super::dispatch::DispatchOptions;
use super::run_supervisor::{Supervisor, opt_text, text};
use super::seams::{LocalFuture, Mentions};
use crate::core::store::{Outcome, comments};
use crate::core::unported::Deps;

/// S5's [`Mentions`] seam made real: each method the supervisor's own, reached while it is held.
pub struct SupervisorMentions {
    supervisor: RefCell<Weak<Supervisor>>,
}

impl SupervisorMentions {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            supervisor: RefCell::new(Weak::new()),
        })
    }

    /// The supervisor these answer for, once it is made.
    pub fn bind(&self, supervisor: &Rc<Supervisor>) {
        *self.supervisor.borrow_mut() = Rc::downgrade(supervisor);
    }

    fn supervisor(&self) -> Option<Rc<Supervisor>> {
        self.supervisor.borrow().upgrade()
    }
}

impl Mentions for SupervisorMentions {
    fn respond(&self, pending: Value) -> LocalFuture<()> {
        let supervisor = self.supervisor();
        Box::pin(async move {
            let Some(supervisor) = supervisor else {
                return;
            };
            match opt_text(&pending, "rerunStepId").map(str::to_owned) {
                Some(step_id) => supervisor.execute_rerun(&pending, &step_id).await,
                None => supervisor.execute_respond(&pending).await,
            }
        })
    }

    fn interpret(&self, pending: Value) -> LocalFuture<()> {
        let supervisor = self.supervisor();
        Box::pin(async move {
            if let Some(supervisor) = supervisor {
                supervisor.execute_interpret(&pending).await;
            }
        })
    }

    fn resume_item(&self, item_id: String, requested_by: Option<String>) -> LocalFuture<()> {
        let supervisor = self.supervisor();
        Box::pin(async move {
            if let Some(supervisor) = supervisor {
                supervisor
                    .resume_item(&item_id, requested_by.as_deref())
                    .await;
            }
        })
    }

    fn restart_forced_runs(&self, _intents: Value) -> LocalFuture<()> {
        let supervisor = self.supervisor();
        Box::pin(async move {
            if let Some(supervisor) = supervisor {
                supervisor.restart_forced_runs_now().await;
            }
        })
    }

    fn reconcile_stale(&self, stale: Value) -> LocalFuture<Value> {
        let supervisor = self.supervisor();
        Box::pin(async move {
            let Some(supervisor) = supervisor else {
                return Value::Null;
            };
            let stale = stale.as_array().cloned().unwrap_or_default();
            supervisor
                .reconcile_stale_runs(stale)
                .await
                .unwrap_or_else(|error| {
                    supervisor.warn("the interrupted runs could not be reconciled", &error);
                    Value::Null
                })
        })
    }

    fn steer_run(&self, run_id: String, message: Value) -> LocalFuture<Value> {
        let supervisor = self.supervisor();
        Box::pin(async move {
            let Some(supervisor) = supervisor else {
                return json!("no-live-run");
            };
            supervisor
                .steer_run_now(&run_id, &message)
                .await
                .unwrap_or_else(|error| {
                    supervisor.warn("a message could not be said into its run", &error);
                    json!("turn-over")
                })
        })
    }
}

impl Supervisor {
    /// A step by its id (`getStep`).
    pub(crate) fn step_by_id(&self, step_id: &str) -> Outcome<Option<Value>> {
        self.store
            .read(|connection| crate::core::repo::pipelines::get_step(connection, step_id))
    }

    /// A project's name, where there is one.
    fn project_name(&self, project_id: Option<&str>) -> Outcome<Option<Value>> {
        let Some(project_id) = project_id else {
            return Ok(None);
        };
        Ok(self
            .store
            .read(|connection| crate::core::repo::projects::get_project(connection, project_id))?
            .map(|project| project["name"].clone()))
    }

    /// `outOfProjectWords(agent, item)` (EO-474): who the agent works for and where the item is.
    pub(crate) fn out_of_project_words(&self, agent: &Value, item: &Value) -> Outcome<Value> {
        let agent_project = self
            .project_name(opt_text(agent, "projectId"))?
            .unwrap_or_else(|| json!("another"));
        let item_project = self
            .project_name(opt_text(item, "projectId"))?
            .unwrap_or(Value::Null);
        Ok(
            json!({ "agentName": agent["name"], "agentProject": agent_project, "itemProject": item_project }),
        )
    }

    /// The asking comment's mention of this agent closed, a note said, the item announced.
    fn close_mention_with(
        &self,
        item_id: &str,
        agent_id: &str,
        comment_id: &str,
        kind: &str,
        body: String,
    ) -> Outcome<()> {
        if self.get_item(item_id)?.is_none() {
            return Ok(());
        }
        comments::dismiss_open_mention_for_agent(&self.store, comment_id, agent_id)?;
        let mut comment = json!({ "itemId": item_id, "author": { "type": "engine" }, "kind": kind, "body": body });
        if kind == "escalation" {
            comment["mentions"] = json!([{ "type": "human" }]);
        }
        self.post_comment(comment)?;
        self.announcers.announce_item(item_id);
        Ok(())
    }

    // ── executeRespond ──

    /// `executeRespond(pending)`: a person (or an agent) asked this agent, and it answers in the
    /// thread. Nothing moves.
    pub(crate) async fn execute_respond(&self, pending: &Value) {
        if let Err(error) = self.execute_respond_now(pending).await {
            self.warn("a mention could not be answered", &error);
        }
    }

    async fn execute_respond_now(&self, pending: &Value) -> Outcome<()> {
        let (Some(item), Some(agent)) = (
            self.get_item(text(pending, "itemId"))?,
            self.get_agent(text(pending, "agentId"))?,
        ) else {
            return Ok(());
        };
        let comment_id = text(pending, "commentId").to_owned();
        let (item_id, agent_id) = (text(&item, "id").to_owned(), text(&agent, "id").to_owned());
        // Archived since the mention was written (EO-186): refused out loud, the mention closed.
        if agent.get("archivedAt").is_some_and(|at| !at.is_null()) {
            let body = super::dispatch_blockers::archived_agent_refusal(
                &json!({ "kind": "agent_archived", "agentName": agent["name"], "role": agent["role"] }),
                "answer this mention",
            )?;
            return self.close_mention_with(&item_id, &agent_id, &comment_id, "note", body);
        }
        // Another project's own agent (EO-474).
        if !self.serves_project(&agent, &item) {
            let words = self.out_of_project_words(&agent, &item)?;
            let body = super::dispatch_blockers::out_of_project_mention_refusal(&words)?;
            return self.close_mention_with(&item_id, &agent_id, &comment_id, "note", body);
        }
        let action = text(pending, "action").to_owned();
        // A turn a plan limit cut off answering this same request is carried on (EO-798).
        let carried =
            self.seams
                .guards
                .limit_continuation(&item, &agent, &action, None, Some(&comment_id));
        let me = self.me.clone();
        let still_eligible: Rc<dyn Fn() -> bool> = Rc::new(move || {
            let Some(me) = me.upgrade() else {
                return false;
            };
            let (Ok(Some(agent)), Ok(Some(item))) =
                (me.get_agent(&agent_id), me.get_item(&item_id))
            else {
                return false;
            };
            agent.get("archivedAt").is_none_or(Value::is_null) && me.serves_project(&agent, &item)
        });
        let options = DispatchOptions {
            initiation_id: Some(
                carried
                    .as_ref()
                    .and_then(|carried| opt_text(carried, "initiationId"))
                    .map_or(comment_id, str::to_owned),
            ),
            continue_thread: carried.map(|carried| carried["continueThread"].clone()),
            transition_on_success: Some(false),
            still_eligible: Some(still_eligible),
            ..DispatchOptions::default()
        };
        self.dispatch_run(item, agent, action, options).await;
        Ok(())
    }

    // ── executeInterpret ──

    /// `executeInterpret(pending)` (EO-184): a reply to a parked builtin or module step, read by
    /// the system agent. Nothing is resumed from here: the next tick reads what it decided.
    pub(crate) async fn execute_interpret(&self, pending: &Value) {
        if let Err(error) = self.execute_interpret_now(pending).await {
            self.warn("a reply could not be read", &error);
        }
        self.notify_state_change(false);
    }

    async fn execute_interpret_now(&self, pending: &Value) -> Outcome<()> {
        let (Some(item), Some(agent)) = (
            self.get_item(text(pending, "itemId"))?,
            self.get_agent(text(pending, "agentId"))?,
        ) else {
            return Ok(());
        };
        let comment_id = text(pending, "commentId").to_owned();
        let action = text(pending, "action").to_owned();
        let carried =
            self.seams
                .guards
                .limit_continuation(&item, &agent, &action, None, Some(&comment_id));
        let me = self.me.clone();
        let (item_id, wanted) = (text(&item, "id").to_owned(), comment_id.clone());
        let still_eligible: Rc<dyn Fn() -> bool> = Rc::new(move || {
            let Some(me) = me.upgrade() else {
                return false;
            };
            me.interpretation_still_pending(&item_id, &wanted)
                .unwrap_or(false)
        });
        let options = DispatchOptions {
            initiation_id: Some(
                carried
                    .as_ref()
                    .and_then(|carried| opt_text(carried, "initiationId"))
                    .map_or(comment_id, str::to_owned),
            ),
            continue_thread: carried.map(|carried| carried["continueThread"].clone()),
            transition_on_success: Some(false),
            still_eligible: Some(still_eligible),
            ..DispatchOptions::default()
        };
        self.dispatch_run(item, agent, action, options).await;
        Ok(())
    }

    /// Whether the reply `comment_id` is still the one an interpretation is pending for.
    fn interpretation_still_pending(&self, item_id: &str, comment_id: &str) -> Outcome<bool> {
        let Some(current) = self.get_item(item_id)? else {
            return Ok(false);
        };
        let Some(parked) = self.newest_parked_run(item_id)? else {
            return Ok(false);
        };
        let pending = crate::core::roles::interpretation::pending_interpretation(
            &self.store,
            &current,
            &parked,
            self.interpret_replies()?,
        )?;
        Ok(pending.is_some_and(|pending| text(&pending, "commentId") == comment_id))
    }

    /// `readGuards().interpretReplies`.
    pub(crate) fn interpret_replies(&self) -> Outcome<bool> {
        Ok(self
            .read_guards()?
            .get("interpretReplies")
            .and_then(Value::as_bool)
            .unwrap_or(true))
    }

    /// `newestParkedRun(db, itemId)`.
    pub(crate) fn newest_parked_run(&self, item_id: &str) -> Outcome<Option<Value>> {
        let (answers, store) = self.deps();
        super::manual_dispatch::newest_parked_run(Deps::new(store, &answers), item_id)
    }

    // ── executeRerun ──

    /// `executeRerun(pending, rerunStepId)` (EO-135): a mention that handed the step back to its
    /// own agent runs the step's own action at the step, and routes on its result. Every way out
    /// starts a run or says why not, and closes the mention either way.
    pub(crate) async fn execute_rerun(&self, pending: &Value, rerun_step_id: &str) {
        let comment_id = text(pending, "commentId").to_owned();
        {
            let mut state = self.state.borrow_mut();
            if state.reruns_in_flight.contains(&comment_id) {
                return;
            }
            state.reruns_in_flight.push(comment_id.clone());
        }
        if let Err(error) = self.execute_rerun_now(pending, rerun_step_id).await {
            self.warn("a rerun could not be dispatched", &error);
        }
        self.state
            .borrow_mut()
            .reruns_in_flight
            .retain(|id| *id != comment_id);
    }

    async fn execute_rerun_now(&self, pending: &Value, rerun_step_id: &str) -> Outcome<()> {
        let item = self.get_item(text(pending, "itemId"))?;
        let agent = self.get_agent(text(pending, "agentId"))?;
        // By the item's own version (EO-327).
        let step = match &item {
            Some(item) if text(item, "stepId") == rerun_step_id => self.step_for_item(item)?,
            _ => self.step_by_id(rerun_step_id)?,
        };
        let (Some(item), Some(agent), Some(step)) = (item, agent, step) else {
            return Ok(());
        };
        let comment_id = text(pending, "commentId").to_owned();
        let action = text(pending, "action").to_owned();
        let item_id = text(&item, "id").to_owned();
        let agent_id = text(&agent, "id").to_owned();
        if let Some(blocker) =
            self.step_authorisation_blocker(&item_id, Some(&agent), rerun_step_id, &action)?
        {
            return self.rerun_turned_back(&item_id, &agent, &step, &comment_id, &blocker);
        }
        let Some(hold) = self.item_lock.acquire(&item_id) else {
            // Lost the item between reading the board and claiming it: a person asked, and is
            // owed the refusal (EO-132).
            return self.refuse_rerun(
                &item_id,
                &agent,
                &step,
                &comment_id,
                &json!({ "kind": "run_active" }),
            );
        };
        let turned_back: Rc<RefCell<Option<Value>>> = Rc::new(RefCell::new(None));
        let still_eligible: Rc<dyn Fn() -> bool> = {
            let (me, turned_back) = (self.me.clone(), Rc::clone(&turned_back));
            let (item_id, agent, step_id, action) = (
                item_id.clone(),
                agent.clone(),
                rerun_step_id.to_owned(),
                action.clone(),
            );
            Rc::new(move || {
                let Some(me) = me.upgrade() else {
                    return false;
                };
                let blocker = me
                    .step_authorisation_blocker(&item_id, Some(&agent), &step_id, &action)
                    .unwrap_or_else(|error| {
                        me.warn("a rerun could not be checked", &error);
                        Some(json!({ "kind": "paused" }))
                    });
                let eligible = blocker.is_none();
                *turned_back.borrow_mut() = blocker;
                eligible
            })
        };
        let on_run_admitted: Rc<dyn Fn()> = {
            let (me, comment_id, agent_id) =
                (self.me.clone(), comment_id.clone(), agent_id.clone());
            Rc::new(move || {
                if let Some(me) = me.upgrade()
                    && let Err(error) =
                        comments::dismiss_open_mention_for_agent(&me.store, &comment_id, &agent_id)
                {
                    me.warn("a rerun's mention could not be closed", &error);
                }
            })
        };
        let options = DispatchOptions {
            initiation_id: Some(comment_id.clone()),
            step_id: Some(rerun_step_id.to_owned()),
            holding_item_lock: true,
            still_eligible: Some(still_eligible),
            on_run_admitted: Some(on_run_admitted),
            ..DispatchOptions::default()
        };
        self.dispatch_run(item.clone(), agent.clone(), action, options)
            .await;
        hold.release();
        // Did anything durable come of it: a run, or the placeholder a refusal wrote.
        if self
            .list_runs_for_item(&item_id)?
            .iter()
            .any(|run| text(run, "initiationId") == comment_id)
        {
            comments::dismiss_open_mention_for_agent(&self.store, &comment_id, &agent_id)?;
            return Ok(());
        }
        let turned_back = turned_back.borrow().clone();
        if let Some(blocker) = turned_back {
            return self.rerun_turned_back(&item_id, &agent, &step, &comment_id, &blocker);
        }
        self.defer_rerun(&item_id, &agent, &step, &comment_id)
    }

    /// `deferRerun(itemId, agent, step, commentId)`: not yet, and said once per request.
    fn defer_rerun(
        &self,
        item_id: &str,
        agent: &Value,
        step: &Value,
        comment_id: &str,
    ) -> Outcome<()> {
        if self.get_item(item_id)?.is_none() {
            return Ok(());
        }
        let step_name = text(step, "name");
        let body = if self.held_back(Some(agent), Some(item_id))? {
            format!(
                "Not running \"{step_name}\" again just yet: EO was paused before the run could start. Your request is still queued — resume the engine and it runs from there. Nothing has been lost."
            )
        } else {
            format!(
                "Not running \"{step_name}\" again just yet: {} is not ready — EO installs and updates these backends in the background. Your request is still queued and runs as soon as it is back. Nothing has been lost.",
                text(agent, "name")
            )
        };
        let asked_at = comments::get_comment(&self.store, comment_id)?
            .and_then(|comment| comment.get("createdAt").and_then(Value::as_f64))
            .unwrap_or(0.0);
        let said = comments::list_comments_for_item(&self.store, item_id)?
            .iter()
            .any(|comment| {
                text(comment, "authorType") == "engine"
                    && text(comment, "body") == body
                    && comment
                        .get("createdAt")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                        >= asked_at
            });
        if said {
            return Ok(());
        }
        self.post_comment(json!({ "itemId": item_id, "author": { "type": "engine" }, "kind": "note", "body": body }))?;
        self.announcers.announce_item(item_id);
        Ok(())
    }

    /// `refuseRerun(itemId, agent, step, commentId, blocker)`: no, in the thread, once.
    fn refuse_rerun(
        &self,
        item_id: &str,
        agent: &Value,
        step: &Value,
        comment_id: &str,
        blocker: &Value,
    ) -> Outcome<()> {
        let body = super::dispatch_blockers::rerun_refusal(step, blocker)?;
        self.close_mention_with(item_id, text(agent, "id"), comment_id, "note", body)
    }

    /// `rerunTurnedBack(...)`: a hold or the kill switch keeps the request in silence; anything
    /// else refuses it.
    fn rerun_turned_back(
        &self,
        item_id: &str,
        agent: &Value,
        step: &Value,
        comment_id: &str,
        blocker: &Value,
    ) -> Outcome<()> {
        if matches!(text(blocker, "kind"), "held" | "paused") {
            return Ok(());
        }
        self.refuse_rerun(item_id, agent, step, comment_id, blocker)
    }

    /// `stepAuthorisationBlocker(itemId, agent, stepId, action)` (EO-135, EO-175): what stands
    /// between a dispatch decided against one step and its run, or `None`.
    pub(crate) fn step_authorisation_blocker(
        &self,
        item_id: &str,
        agent: Option<&Value>,
        step_id: &str,
        action: &str,
    ) -> Outcome<Option<Value>> {
        if let Some(agent) = agent {
            let current = self.get_agent(text(agent, "id"))?;
            if let Some(current) = &current
                && current.get("archivedAt").is_some_and(|at| !at.is_null())
            {
                return Ok(Some(
                    json!({ "kind": "agent_archived", "agentName": agent["name"], "role": current["role"] }),
                ));
            }
            if current
                .is_none_or(|current| current.get("enabled").and_then(Value::as_bool) != Some(true))
            {
                return Ok(Some(
                    json!({ "kind": "agent_disabled", "agentName": agent["name"] }),
                ));
            }
        }
        let Some(item) = self.get_item(item_id)? else {
            return Ok(None);
        };
        let shelved = {
            let (answers, store) = self.deps();
            super::build_tick_input::archived_project_blocker(Deps::new(store, &answers), item_id)?
        };
        if !shelved.is_null() {
            return Ok(Some(shelved));
        }
        let requested = if text(&item, "stepId") == step_id {
            self.step_for_item(&item)?
        } else {
            self.step_by_id(step_id)?
        };
        let moved_pipeline = requested
            .as_ref()
            .is_some_and(|step| item.get("pipelineId") != step.get("pipelineId"));
        if text(&item, "stepId") != step_id || moved_pipeline {
            let (now_at, rerun_with) = self.where_it_stands_now(&item)?;
            return Ok(Some(
                json!({ "kind": "step_moved", "nowAt": now_at, "rerunWith": rerun_with }),
            ));
        }
        let contract = match agent {
            None => requested.as_ref().and_then(|step| {
                (step.get("isTerminal").and_then(Value::as_bool) != Some(true)
                    && matches!(text(step, "type"), "builtin" | "module"))
                .then(|| json!({ "action": step["entryAction"] }))
            }),
            Some(agent) => {
                let (answers, store) = self.deps();
                super::manual_dispatch::rerun_contract(
                    Deps::new(store, &answers),
                    item_id,
                    text(agent, "id"),
                    &json!(step_id),
                )?
            }
        };
        if contract.is_none_or(|contract| text(&contract, "action") != action) {
            let (now_at, rerun_with) = self.where_it_stands_now(&item)?;
            return Ok(Some(
                json!({ "kind": "step_reassigned", "stepName": now_at, "rerunWith": rerun_with }),
            ));
        }
        let blocker = self.dispatch_blocker_now(item_id)?;
        Ok(
            (!blocker.is_null() && !matches!(text(&blocker, "kind"), "retry_backoff" | "watching"))
                .then_some(blocker),
        )
    }

    // ── The mention-depth cap (EO-212) ──

    /// `mentionDepthBlocker(pending)`: an agent-to-agent chain past the cap, or `None`. A mention
    /// of the system agent is answered however deep it is (EO-616).
    pub(crate) fn mention_depth_blocker(&self, pending: &Value) -> Outcome<Option<Value>> {
        if self
            .get_agent(text(pending, "agentId"))?
            .is_some_and(|agent| Self::is_system_agent(&agent))
        {
            return Ok(None);
        }
        let cap = self
            .read_guards()?
            .get("agentMentionDepth")
            .and_then(Value::as_f64)
            .unwrap_or(3.0);
        let chain = {
            let (answers, store) = self.deps();
            super::escalation::agent_mention_chain(
                Deps::new(store, &answers),
                text(pending, "itemId"),
                text(pending, "commentId"),
            )?
        };
        let hops = chain["hops"].as_f64().unwrap_or(0.0);
        if hops <= cap {
            return Ok(None);
        }
        Ok(Some(
            json!({ "kind": "mention_depth", "agents": chain["agents"], "hops": chain["hops"], "cap": self.read_guards()?["agentMentionDepth"] }),
        ))
    }

    /// `refuseMentionDepth(pending, blocker)`: an escalation, the mention closed.
    pub(crate) fn refuse_mention_depth(&self, pending: &Value, blocker: &Value) -> Outcome<()> {
        let body = super::dispatch_blockers::mention_depth_refusal(blocker)?;
        self.close_mention_with(
            text(pending, "itemId"),
            text(pending, "agentId"),
            text(pending, "commentId"),
            "escalation",
            body,
        )
    }

    // ── deferredReplyItemIds ──

    /// `deferredReplyItemIds()`: the parked items with something the step that parked has not
    /// read — a person's reply, or an interpretation of one that resumes it (EO-184) — and whose
    /// park no pause holds.
    pub(crate) fn deferred_reply_item_ids(&self) -> Outcome<Vec<String>> {
        let awaiting = self.ask("listAwaitingInputItemIds", Vec::new())?;
        let shelved = JsSet::of(&self.ask("itemsOnArchivedProjects", Vec::new())?);
        let interpret = self.interpret_replies()?;
        let mut deferred = Vec::new();
        for item_id in JsSet::of(&awaiting).iter() {
            let Some(item_id) = item_id.as_str() else {
                continue;
            };
            if shelved.has(&json!(item_id)) {
                continue;
            }
            if !crate::core::roles::posters::unanswered_questions(&self.store, item_id)?.is_empty()
            {
                continue;
            }
            let Some(prior) = self.newest_parked_run(item_id)? else {
                continue;
            };
            let parked_agent = self.agent_of(Some(&prior))?;
            if self.held_back(parked_agent.as_ref(), Some(item_id))? {
                continue;
            }
            let pending = match self.get_item(item_id)? {
                Some(item) => crate::core::roles::interpretation::pending_interpretation(
                    &self.store,
                    &item,
                    &prior,
                    interpret,
                )?,
                None => None,
            };
            let interpretations =
                crate::core::roles::interpretation::interpretations_on(&self.store, item_id)?;
            let ended = prior.get("endedAt").and_then(Value::as_f64).unwrap_or(0.0);
            let prior_id = text(&prior, "id");
            let waiting = comments::list_comments_for_item(&self.store, item_id)?
                .iter()
                .any(|comment| {
                    let created = comment
                        .get("createdAt")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    crate::core::roles::interpretation::awaits_the_step(
                        comment,
                        &interpretations,
                        pending.as_ref(),
                    ) && (created > ended || (created == ended && text(comment, "id") > prior_id))
                });
            if waiting {
                deferred.push(item_id.to_owned());
            }
        }
        Ok(deferred)
    }

    /// `waitsForRuntime(agent, itemId)`: a run of this agent on this item waits for a runtime
    /// blocked here, and the item is told so once (S9's).
    pub(crate) fn waits_for_runtime_of(
        &self,
        agent: Option<&Value>,
        item_id: &str,
    ) -> Outcome<bool> {
        let Some(agent) = agent else {
            return Ok(false);
        };
        if self.seams.guards.blocked_runtimes().is_empty() {
            return Ok(false);
        }
        Ok(match self.get_item(item_id)? {
            Some(item) => self.seams.guards.waits_for_runtime(agent, &item),
            None => false,
        })
    }
}
