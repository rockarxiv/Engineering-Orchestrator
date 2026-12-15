//! From the record's offer to the opened turn (`runSupervisor.ts:3952-4300`, `:7381-8256`):
//! `executeDispatch`, `dispatchRun`, `dispatchHeld`, the device's preflight, `memoryBeforeStart`,
//! `openTurn` and `sendingProvider`, on S4's provider client.
//!
//! Every refusal a guard makes before a run exists is S9's (`refuseDispatch`, with its placeholder
//! run and its comment): reached here, it is handed to the guards' seam. What only the developer
//! pack or the engine's composition can answer — the context a turn opens with, the action's
//! schema, the workspace a pack's kind prepares, a turn's environment, the sign-in check — is
//! asked of it over `call pack.<kind>.<method>`.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::run_supervisor::{
    ASSIST_STEP, MAX_INTERRUPTIONS_PER_INITIATION, REVIEW_ACTION, SCENARIO_STEP, Supervisor,
    opt_text, text,
};
use super::side_call_slots::AbortController;
use super::tick::NONE_KIND;
use crate::core::providers::client::{HostTurn, TurnOptions};
use crate::core::providers::engine::BuiltProvider;
use crate::core::store::{Outcome, Thrown, comments, runs};
use crate::core::unported::Deps;

/// What a dispatch carries besides its subject (`DispatchOptions`).
#[derive(Clone, Default)]
pub struct DispatchOptions {
    pub step_id: Option<String>,
    pub initiation_id: Option<String>,
    /// `transitionOnSuccess`: `false` leaves the item where it is when the run succeeds.
    pub transition_on_success: Option<bool>,
    /// `continueThread`: a run stopped part way, carried on in its own thread with only why it is
    /// being spoken to again (`{ from, threadId, message }`; S9's plan limit, EO-798).
    pub continue_thread: Option<Value>,
    /// `stillEligible`: asked again after every preflight await, in place of the scheduler's own
    /// question (EO-135); `false` turns the dispatch back having written nothing (S7's callers).
    pub still_eligible: Option<Rc<dyn Fn() -> bool>>,
    /// `holdingItemLock`: the caller already holds the item's lock for this work (EO-132).
    pub holding_item_lock: bool,
    /// `onRunAdmitted`: called the moment the run row is `running`.
    pub on_run_admitted: Option<Rc<dyn Fn()>>,
    /// `freshBecause`: the thread this would have carried on was refused already, and why (EO-703).
    pub fresh_because: Option<String>,
}

/// What `runToCompletion` is handed about the turn's tools.
#[derive(Clone, Default)]
pub struct RunTurns {
    pub tool_directory: Option<String>,
    pub tool_server_names: Vec<String>,
    pub attachment: Value,
    pub transition_on_success: Option<bool>,
}

/// Whether a step is one of the conversation steps (`CONVERSATION_SETTINGS_KEY`).
pub(crate) fn is_conversation_step(step_id: Option<&str>) -> bool {
    matches!(step_id, Some(ASSIST_STEP | SCENARIO_STEP))
}

impl Supervisor {
    /// A call to the pack, the core held busy while the backend answers it.
    pub(crate) async fn pack(&self, kind: &str, method: &str, args: Value) -> Outcome<Value> {
        let busy = self.busy();
        let answer = self.seams.pack.call(kind, method, args, None).await;
        // What the backend wrote while answering reached the core as effects ahead of the answer
        // (the link keeps their order); the actor takes them before this goes on.
        tokio::task::yield_now().await;
        drop(busy);
        answer.map_err(Thrown)
    }

    /// `executeDispatch(dispatch, lease)`: the claim registered so the tick renews it, the run,
    /// and the claim released whatever happened.
    pub(crate) async fn execute_dispatch(&self, dispatch: Value, lease: Value) {
        let item = dispatch["item"].clone();
        let action = text(&dispatch, "action").to_owned();
        let stands = (|| -> Outcome<bool> {
            let initiation = self.workflow_initiation_id(&item, &action)?;
            let (answers, store) = self.deps();
            super::stopped_by_hand::stop_stands(
                Deps::new(store, &answers),
                text(&item, "id"),
                &initiation,
            )
        })();
        match stands {
            Ok(true) => return,
            Ok(false) => {}
            Err(error) => {
                self.warn("a dispatch could not be checked against a stop", &error);
                return;
            }
        }
        self.slots.adopt(lease.clone());
        let step_id = opt_text(&dispatch, "stepId").map(str::to_owned);
        if dispatch["agent"].is_null() {
            // `stillEligible` is the scheduler's (EO-175): S8's runner asks it as it starts.
            let mut builtin = dispatch.clone();
            builtin["fromScheduler"] = json!(true);
            self.seams.builtins.run_builtin(builtin).await;
        } else {
            // A run a plan limit stopped is carried on in its thread (EO-798).
            let carried = self.seams.guards.limit_continuation(
                &item,
                &dispatch["agent"],
                &action,
                step_id.as_deref(),
                None,
            );
            let options = DispatchOptions {
                step_id,
                initiation_id: carried
                    .as_ref()
                    .and_then(|carried| opt_text(carried, "initiationId"))
                    .map(str::to_owned),
                continue_thread: carried.map(|carried| carried["continueThread"].clone()),
                ..DispatchOptions::default()
            };
            self.dispatch_run(item.clone(), dispatch["agent"].clone(), action, options)
                .await;
        }
        // `device.release(lease)`.
        self.slots.forget_lease(text(&lease, "itemId"));
        self.slots.poke();
        // …and the pipeline may be idle now, when a consolidation queued behind it starts (S10c).
        self.consolidator.poke();
        if let Err(error) = self.release_lease_now(&lease).await {
            self.warn("a lease could not be released", &error);
        }
    }

    /// `dispatchRun(item, agent, action, opts)`: under the item lock (EO-132).
    pub(crate) async fn dispatch_run(
        &self,
        item: Value,
        agent: Value,
        action: String,
        options: DispatchOptions,
    ) {
        let hold = if options.holding_item_lock {
            None
        } else {
            let Some(hold) = self.item_lock.acquire(text(&item, "id")) else {
                return;
            };
            Some(hold)
        };
        let done = self.dispatch_held(&item, &agent, &action, &options).await;
        if let Some(hold) = hold {
            hold.release();
        }
        if let Err(error) = done {
            self.warn(
                &format!("dispatching {} failed", text(&item, "key")),
                &error,
            );
        }
    }

    /// `stillEligible()`: the step this was decided from is still the item's, its agent still
    /// the one to run it (EO-175).
    fn still_eligible(
        &self,
        item_id: &str,
        agent: &Value,
        step_id: Option<&str>,
        action: &str,
    ) -> Outcome<bool> {
        let Some(step_id) = step_id else {
            return Ok(true);
        };
        if let Some(current) = self.get_agent(text(agent, "id"))? {
            if current.get("archivedAt").is_some_and(|at| !at.is_null()) {
                return Ok(false);
            }
            if current.get("enabled").and_then(Value::as_bool) == Some(false) {
                return Ok(false);
            }
        } else {
            return Ok(false);
        }
        let Some(item) = self.get_item(item_id)? else {
            return Ok(true);
        };
        let (answers, store) = self.deps();
        let deps = Deps::new(store, &answers);
        if !super::build_tick_input::archived_project_blocker(deps, item_id)?.is_null() {
            return Ok(false);
        }
        if text(&item, "stepId") != step_id {
            return Ok(false);
        }
        let contract = super::manual_dispatch::rerun_contract(
            deps,
            item_id,
            text(agent, "id"),
            &json!(step_id),
        )?;
        if contract.is_none_or(|contract| text(&contract, "action") != action) {
            return Ok(false);
        }
        // What the scheduler says of the item now, but a backoff or a watch, which only say when.
        let blocker = self.dispatch_blocker_now(item_id)?;
        Ok(blocker.is_null() || matches!(text(&blocker, "kind"), "retry_backoff" | "watching"))
    }

    /// `agentRetiredMidPreflight()`.
    fn agent_retired(&self, agent: &Value, item_id: &str) -> Outcome<bool> {
        let Some(row) = self.get_agent(text(agent, "id"))? else {
            return Ok(true);
        };
        if row.get("archivedAt").is_some_and(|at| !at.is_null()) {
            return Ok(true);
        }
        match self.get_item(item_id)? {
            Some(item) => Ok(!self.serves_project(&row, &item)),
            None => Ok(false),
        }
    }

    /// `servesProject(agent, item)` (EO-857): an agent with a project serves only that project's
    /// items.
    pub(crate) fn serves_project(&self, agent: &Value, item: &Value) -> bool {
        match agent.get("projectId") {
            None | Some(Value::Null) => true,
            Some(project) => item.get("projectId") == Some(project),
        }
    }

    /// The checks `dispatchHeld` repeats after each await: still not held back, the item still
    /// there and on a live project, the agent still able to run and serving it.
    async fn still_dispatchable(
        &self,
        item_id: &str,
        agent: &Value,
        options: &DispatchOptions,
        action: &str,
    ) -> Outcome<bool> {
        let step_id = options.step_id.as_deref();
        if self.held_back(Some(agent), Some(item_id))?
            || self.get_item(item_id)?.is_none()
            || self.shelved(item_id)?
        {
            return Ok(false);
        }
        if !self.is_agent_available(agent).await? || self.agent_retired(agent, item_id)? {
            return Ok(false);
        }
        match &options.still_eligible {
            Some(still_eligible) => Ok(still_eligible()),
            None => self.still_eligible(item_id, agent, step_id, action),
        }
    }

    /// `isAgentAvailable(agent)`: its runtime is there to run (`managedProviderReady`).
    pub(crate) async fn is_agent_available(&self, agent: &Value) -> Outcome<bool> {
        let answer = self
            .pack(
                "engine",
                "isAgentAvailable",
                json!({ "agentId": text(agent, "id") }),
            )
            .await?;
        Ok(answer.as_bool().unwrap_or(false))
    }

    /// Hands a refusal before any run to S9 (`refuseDispatch`), unless one was already made.
    fn refuse(
        &self,
        item: &Value,
        agent: &Value,
        action: &str,
        reason: String,
        initiation_id: &str,
        attempt: usize,
    ) -> Outcome<()> {
        if self.already_refused(text(item, "id"), initiation_id)? {
            return Ok(());
        }
        self.seams.guards.refuse_dispatch(json!({
            "item": item,
            "agent": agent,
            "action": action,
            "reason": reason,
            "initiationId": initiation_id,
            "attempt": attempt,
        }));
        Ok(())
    }

    /// `dispatchHeld(item, agent, action, opts)`: the guards, the preflight, the workspace, the
    /// context, the run row, the memory and the turn.
    async fn dispatch_held(
        &self,
        item: &Value,
        agent: &Value,
        action: &str,
        options: &DispatchOptions,
    ) -> Outcome<()> {
        let item_id = text(item, "id").to_owned();
        let step_id = options.step_id.as_deref();
        if self.held_back(Some(agent), Some(&item_id))? || self.shelved(&item_id)? {
            return Ok(());
        }
        if self.mocked_on_trial(item, step_id)? {
            self.seams
                .builtins
                .run_mocked_step(
                    json!({ "item": item, "agent": agent, "action": action, "stepId": step_id }),
                )
                .await;
            return Ok(());
        }
        if !self.is_agent_available(agent).await? {
            return Ok(());
        }
        let initiation_id = match &options.initiation_id {
            Some(initiation) => initiation.clone(),
            None => self.workflow_initiation_id(item, action)?,
        };
        let prior_attempts = self.count_attempts(&item_id, &initiation_id)?;
        let next_attempt = prior_attempts + 1;

        let current_agent = self.get_agent(text(agent, "id"))?;
        if let Some(current) = &current_agent
            && current.get("archivedAt").is_some_and(|at| !at.is_null())
        {
            let reason = super::dispatch_blockers::archived_agent_refusal(
                &json!({ "kind": "agent_archived", "agentName": agent["name"], "role": current["role"] }),
                "start this run",
            )?;
            return self.refuse(item, agent, action, reason, &initiation_id, next_attempt);
        }
        let current_item = self.get_item(&item_id)?.unwrap_or_else(|| item.clone());
        if let Some(current) = &current_agent
            && !self.serves_project(current, &current_item)
        {
            let words = self
                .pack(
                    "engine",
                    "outOfProjectWords",
                    json!({ "agentId": text(agent, "id"), "itemId": item_id }),
                )
                .await?;
            let reason = super::dispatch_blockers::out_of_project_dispatch_refusal(&words)?;
            return self.refuse(item, agent, action, reason, &initiation_id, next_attempt);
        }
        if action == REVIEW_ACTION {
            let shape = self.shape_of(&current_item)?;
            if super::review_criteria::declares_no_criteria(&current_item, &shape)? {
                let reason =
                    super::review_criteria::missing_criteria_refusal(&current_item, &shape)?;
                return self.refuse(item, agent, action, reason, &initiation_id, next_attempt);
            }
        }
        let guards = self.read_guards()?;
        let interruptions = self.count_interruptions(&item_id, &initiation_id)?;
        if interruptions >= MAX_INTERRUPTIONS_PER_INITIATION && !Self::is_system_agent(agent) {
            let reason = format!(
                "Stopped after this \"{action}\" was interrupted {interruptions} times — by EO being closed or restarting, or the computer sleeping, while it ran — without finishing. EO no longer carries it on by itself, in case what keeps interrupting it is the work itself. Reply to start a new initiation."
            );
            return self.refuse(item, agent, action, reason, &initiation_id, next_attempt);
        }
        let limit = guards
            .get("perItemAttemptLimit")
            .and_then(Value::as_f64)
            .unwrap_or(f64::INFINITY);
        if prior_attempts as f64 >= limit {
            let reason = desktop_supervisor_rs::port::attempt_limit_stop(
                prior_attempts as f64,
                action.to_owned(),
                limit,
            )
            .map_err(Thrown)?;
            return self.refuse(item, agent, action, reason, &initiation_id, next_attempt);
        }
        // A job occurrence's budget, the organisation's backends, the item's budget and the day's,
        // and the owner's day (S9's guards, in the TypeScript's order).
        if let Some(over) = self.seams.guards.over_budget(item, agent) {
            if self.already_refused(&item_id, &initiation_id)? {
                return Ok(());
            }
            self.seams.guards.budget_refused(item, &over);
            let reason = text(&over, "reason").to_owned();
            return self.refuse(item, agent, action, reason, &initiation_id, next_attempt);
        }
        if !self
            .still_dispatchable(&item_id, agent, options, action)
            .await?
        {
            return Ok(());
        }
        let unavailable = self
            .pack(
                "registry",
                "dispatchRefusal",
                json!({ "role": agent["role"], "action": action }),
            )
            .await?;
        if let Some(unavailable) = unavailable.as_str() {
            return self.refuse(
                item,
                agent,
                action,
                unavailable.to_owned(),
                &initiation_id,
                next_attempt,
            );
        }

        // The device's preflight (`device.preflight`): a runtime already blocked here is not asked
        // again per dispatch (EO-796); the item waits, told so once.
        if self.seams.guards.waits_for_runtime(agent, item) {
            return Ok(());
        }
        // Its runtime signed in here.
        let auth = self
            .pack(
                "engine",
                "checkAuth",
                json!({ "agentId": text(agent, "id"), "itemId": self.turn_item_of(item) }),
            )
            .await?;
        if !self
            .still_dispatchable(&item_id, agent, options, action)
            .await?
        {
            return Ok(());
        }
        if auth.get("signedOut").is_some_and(|out| !out.is_null()) {
            self.seams
                .guards
                .signed_out(json!({ "signedOut": auth["signedOut"], "agent": agent, "item": item, "cause": "probe" }));
            return Ok(());
        }
        if auth.get("ok").and_then(Value::as_bool) == Some(true) {
            self.seams.guards.signed_in_here(agent, item);
        } else {
            let reason = opt_text(&auth, "reason").map_or_else(
                || {
                    format!(
                        "The \"{}\" backend is not available.",
                        text(agent, "provider")
                    )
                },
                str::to_owned,
            );
            return self.refuse(item, agent, action, reason, &initiation_id, next_attempt);
        }

        self.post_dispatch_notices(item, agent).await?;

        let prepared = self.prepare_workspace(item, action).await?;
        if !self
            .still_dispatchable(&item_id, agent, options, action)
            .await?
        {
            return Ok(());
        }
        if prepared.get("ok").and_then(Value::as_bool) != Some(true) {
            return self.refuse(
                item,
                agent,
                action,
                text(&prepared, "reason").to_owned(),
                &initiation_id,
                next_attempt,
            );
        }
        let workspace = prepared["workspace"].clone();
        let cwd = text(&workspace, "cwd").to_owned();

        // A run carried on in its own thread (`continueThread`), unless the workspace has moved
        // since it was stopped: a session resumes only in the directory it was opened in.
        let continuation = options
            .continue_thread
            .clone()
            .filter(|carried| opt_text(&carried["from"], "cwd").is_none_or(|from| from == cwd));
        // A thread of the item's to carry on (EO-89), where the role reuses one; not asked for a
        // continuation, which names its thread itself.
        let reuses = continuation.is_none()
            && options.fresh_because.is_none()
            && self
                .pack(
                    "registry",
                    "reusesThreadPerItem",
                    json!({ "agentId": text(agent, "id"), "action": action }),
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
        let mut stale_reuse: Option<String> = options.fresh_because.clone();
        let item_files = self.item_files_hash(&item_id)?;
        let mut resuming = match &continuation {
            Some(carried) => Some((
                carried["from"].clone(),
                text(carried, "threadId").to_owned(),
            )),
            None => reuse.as_ref().and_then(|reuse| {
                (text(reuse, "kind") == "resume" && !reuse["run"]["threadId"].is_null()).then(
                    || {
                        (
                            reuse["run"].clone(),
                            text(&reuse["run"], "threadId").to_owned(),
                        )
                    },
                )
            }),
        };

        // A continuation is told only why it is being spoken to again: everything else is
        // already in its thread.
        let context = match &continuation {
            Some(carried) => text(carried, "message").to_owned(),
            None => {
                let context = self
                    .pack(
                        "context",
                        "buildTurnContext",
                        json!({
                            "itemId": item_id,
                            "agentId": text(agent, "id"),
                            "action": action,
                            "resumingRunId": resuming.as_ref().map(|(run, _)| run["id"].clone()),
                        }),
                    )
                    .await?;
                context.as_str().unwrap_or_default().to_owned()
            }
        };
        // Not looked for on a continuation, which carries on a thread opened with them already.
        let cli_tools = if continuation.is_some() {
            Vec::new()
        } else {
            let cli_tools = self.ask("resolveAgentCliTools", vec![json!(text(agent, "id"))])?;
            cli_tools.as_array().cloned().unwrap_or_default()
        };
        let detections = self.detect_cli_tools(&cli_tools, &cwd);
        let attachment = self.attach_workspace(item, agent, &workspace).await?;
        if !self
            .still_dispatchable(&item_id, agent, options, action)
            .await?
        {
            return Ok(());
        }

        let scope = self.ask("skillRunScope", vec![item.clone()])?;
        let attachments_hash = {
            let (answers, _) = self.deps();
            crate::core::providers::fingerprint::agent_attachments_hash(
                &answers,
                text(agent, "id"),
                &scope,
            )?
        };
        let tool_surface = {
            let (answers, _) = self.deps();
            crate::core::providers::fingerprint::agent_tool_surface_hash(
                &answers,
                text(agent, "id"),
                &scope,
            )?
        };
        if let Some(carried) = &continuation {
            // A continuation has only its message, not a context a fresh session could start
            // from: with its tools or the item's files changed meanwhile, it turns back having
            // written nothing, and the next tick starts the fresh session.
            let verdict = {
                let (answers, _) = self.deps();
                crate::core::providers::fingerprint::agent_tool_surface_verdict(
                    &answers,
                    opt_text(&carried["from"], "agentAttachmentsHash"),
                    text(agent, "id"),
                    &scope,
                )?
            };
            let born_with = opt_text(&carried["from"], "itemFilesHash")
                .map_or_else(super::thread_reuse::empty_item_files_hash, str::to_owned);
            if verdict != "same" || born_with != self.item_files_hash(&item_id)? {
                return Ok(());
            }
        } else if self.item_files_hash(&item_id)? != item_files {
            return Ok(());
        }
        if continuation.is_none()
            && let Some((run, _)) = &resuming
        {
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
                stale_reuse = Some(super::thread_reuse::stale_attachments_refusal(agent));
                resuming = None;
            }
        }
        if cli_tools.iter().any(|tool| {
            !detections
                .iter()
                .any(|(command, _)| command == text(tool, "command"))
        }) {
            return Ok(());
        }
        let tool_directory = self.prepare_tool_directory(item, agent, &scope)?;

        let mut create = Map::new();
        create.insert("itemId".into(), json!(item_id));
        create.insert("agentId".into(), agent["id"].clone());
        create.insert("action".into(), json!(action));
        if let Some(step_id) = step_id {
            create.insert("stepId".into(), json!(step_id));
        }
        if let Some(place) = self.dispatch_place(item, step_id, action)? {
            create.insert("dispatchedIn".into(), place);
        }
        create.insert("status".into(), json!("queued"));
        if let Some((_, thread_id)) = &resuming {
            create.insert("threadId".into(), json!(thread_id));
        }
        create.insert("cwd".into(), json!(cwd));
        create.insert("provider".into(), json!(self.runs_on_provider(agent, item)));
        let source = self
            .pack(
                "engine",
                "runtimeSource",
                json!({ "agentId": text(agent, "id"), "itemId": item_id }),
            )
            .await?;
        create.insert("runtimeSource".into(), source);
        // What the thread was born with: a continuation's, the interrupted run's.
        match &continuation {
            Some(carried) => {
                create.insert(
                    "instructionsHash".into(),
                    carried["from"]
                        .get("instructionsHash")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            }
            None => {
                create.insert(
                    "instructionsHash".into(),
                    json!(crate::core::roles::prompts::prompt_hash(text(
                        agent,
                        "instructions"
                    ))),
                );
            }
        }
        create.insert("agentAttachmentsHash".into(), json!(tool_surface));
        match &continuation {
            Some(carried) => {
                create.insert(
                    "itemFilesHash".into(),
                    carried["from"]
                        .get("itemFilesHash")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            }
            None => {
                create.insert("itemFilesHash".into(), json!(item_files));
            }
        }
        create.insert("initiationId".into(), json!(initiation_id));
        create.insert("attempt".into(), json!(next_attempt));
        let run = runs::create_run(&self.store, &Value::Object(create))?;
        let run_id = text(&run, "id").to_owned();

        let memory_scopes = self.turn_memory_scopes(item)?;
        let mut turn_context = context;
        if continuation.is_none() {
            let Some(memory) = self
                .memory_before_start(&run, item, agent, action, &memory_scopes)
                .await?
            else {
                return Ok(());
            };
            if let Some(section) = memory {
                turn_context = format!("{turn_context}\n\n{section}");
            }
        } else {
            // A continuation chooses no memory again, but is told how to write it.
            turn_context = self.with_memory_writing(&turn_context, agent, &memory_scopes)?;
        }
        if let Some(refused) = stale_reuse.clone().or_else(|| {
            reuse
                .as_ref()
                .filter(|reuse| text(reuse, "kind") == "refused")
                .map(|reuse| text(reuse, "reason").to_owned())
        }) {
            self.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "kind": "note", "body": refused }))?;
        }
        let mut found_cli_tools = Vec::new();
        for tool in &cli_tools {
            let command = text(tool, "command");
            match detections.iter().find(|(known, _)| known == command) {
                Some((_, detection))
                    if detection.get("found").and_then(Value::as_bool) == Some(true) =>
                {
                    found_cli_tools.push(json!({ "command": command, "description": tool["description"], "path": detection["path"] }));
                }
                _ => {
                    let notice = crate::core::providers::prompts::missing_cli_tool_notice(
                        tool,
                        text(agent, "name"),
                    );
                    self.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "kind": "note", "body": notice }))?;
                }
            }
        }
        for notice in attachment["notices"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            self.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "kind": "note", "body": notice }))?;
        }
        self.update_run(
            &run_id,
            json!({ "status": "running", "startedAt": self.now() }),
        )?;
        self.announce_run(&run_id, &item_id, "running");
        if let Some(admitted) = &options.on_run_admitted {
            admitted();
        }

        let controller = AbortController::new();
        let output_schema = self.output_schema(item, agent, action).await?;
        let initiating_attachments = comments::list_comments_for_item(&self.store, &item_id)?
            .into_iter()
            .find(|comment| text(comment, "id") == initiation_id)
            .and_then(|comment| comment.get("attachments").cloned())
            .and_then(|attachments| attachments.as_array().cloned())
            .unwrap_or_default();
        let mut data = Map::new();
        data.insert("cwd".into(), json!(cwd));
        if !output_schema.is_null() {
            data.insert("outputSchema".into(), output_schema);
        }
        for (key, value) in self.discussion_turn_options(item, agent).await? {
            data.insert(key, value);
        }
        data.insert("warmKey".into(), json!(attachments_hash));
        if !initiating_attachments.is_empty() {
            let safe = self
                .pack(
                    "engine",
                    "safeTurnAttachments",
                    json!({ "attachments": initiating_attachments }),
                )
                .await?;
            data.insert("attachments".into(), safe);
        }
        if let Some(directory) = &tool_directory {
            data.insert("toolDirectory".into(), json!(directory.0));
        }
        if let Some(server) = attachment["mcpServers"]
            .as_array()
            .and_then(|servers| servers.first())
        {
            data.insert("repositoryMcp".into(), server.clone());
        }
        for key in ["fence", "sandbox"] {
            if let Some(value) = attachment.get(key).filter(|value| !value.is_null()) {
                data.insert(key.into(), value.clone());
            }
        }
        if let Some(source) = self.attach_source_of(item, &run)? {
            data.insert("attachFrom".into(), source);
        }
        if !memory_scopes.as_array().is_none_or(Vec::is_empty) {
            data.insert(
                "memoryScopes".into(),
                crate::core::memory::dispatch::memory_read_scopes(&memory_scopes),
            );
        }
        let bridge = self.seams.write_bridge.address_for(&item_id).await;
        if !bridge.is_null() {
            let mut bridge = bridge;
            if is_conversation_step(opt_text(item, "stepId")) {
                bridge["moduleChanges"] = json!(true);
            }
            data.insert("writeBridge".into(), bridge);
        }
        let mut turn = TurnOptions {
            data,
            signal: Some(controller.signal()),
            ..TurnOptions::default()
        };
        let scope = self.process_scope(&run_id).await?;
        turn.data.insert("processScope".into(), scope);
        let provider = self.provider_for(agent, item).await?;
        let stream = match &resuming {
            Some((prior, thread_id)) => {
                let before = self
                    .pack(
                        "engine",
                        "skillsGivenBefore",
                        json!({ "runId": prior["id"] }),
                    )
                    .await?;
                turn.data.insert("skillsBefore".into(), before);
                self.open_turn(&attachment, || {
                    self.open_suggesting(item, agent, &run_id, &mut turn, |turn| {
                        provider.resume(thread_id, &turn_context, turn)
                    })
                })
            }
            None => {
                turn.data
                    .insert("instructions".into(), agent["instructions"].clone());
                turn.data.insert("context".into(), json!(turn_context));
                if !found_cli_tools.is_empty() {
                    turn.data
                        .insert("cliTools".into(), Value::Array(found_cli_tools));
                }
                self.open_turn(&attachment, || {
                    self.open_suggesting(item, agent, &run_id, &mut turn, |turn| {
                        provider.start(turn)
                    })
                })
            }
        };
        let turns = RunTurns {
            tool_directory: tool_directory.as_ref().map(|directory| directory.0.clone()),
            tool_server_names: tool_directory
                .map(|directory| directory.1)
                .unwrap_or_default(),
            attachment,
            transition_on_success: options.transition_on_success,
        };
        self.run_to_completion(
            run,
            item.clone(),
            agent.clone(),
            action.to_owned(),
            stream,
            resuming.map(|(_, thread_id)| thread_id),
            controller,
            turns,
        )
        .await;
        Ok(())
    }

    /// `isMockedOnTrial(item, stepId)` (EO-584).
    pub(crate) fn mocked_on_trial(&self, item: &Value, step_id: Option<&str>) -> Outcome<bool> {
        if item.get("trialAt").is_none_or(Value::is_null) {
            return Ok(false);
        }
        let (answers, store) = self.deps();
        let step = json!(step_id.unwrap_or_else(|| text(item, "stepId")));
        let mode = crate::core::trials::step_modes::trial_step_mode(
            Deps::new(store, &answers),
            item,
            Some(&step),
        )?;
        Ok(text(&mode, "mode") == "mocked")
    }

    /// `turnItemOf(item)`: the item a turn is on, none for a chat.
    pub(crate) fn turn_item_of(&self, item: &Value) -> Value {
        if is_conversation_step(opt_text(item, "stepId")) {
            Value::Null
        } else {
            item["id"].clone()
        }
    }

    /// `runsOn(agent, item).provider`: a preview runs on `fake` (EO-313).
    pub(crate) fn runs_on_provider(&self, agent: &Value, item: &Value) -> String {
        if item.get("previewAt").is_some_and(|at| !at.is_null()) {
            "fake".into()
        } else {
            text(agent, "provider").to_owned()
        }
    }

    /// `itemFilesHash(db, itemId)`.
    pub(crate) fn item_files_hash(&self, item_id: &str) -> Outcome<String> {
        let (answers, store) = self.deps();
        super::thread_reuse::item_files_hash(Deps::new(store, &answers), item_id)
    }

    /// `dispatchPlace(item, stepId, action)` (EO-912): the bucket the item's step entry action is
    /// dispatched in, `[]` for no shared disk; nothing for any other action.
    pub(crate) fn dispatch_place(
        &self,
        item: &Value,
        step_id: Option<&str>,
        action: &str,
    ) -> Outcome<Option<Value>> {
        let Some(step_id) = step_id else {
            return Ok(None);
        };
        let mut at_step = item.clone();
        at_step["stepId"] = json!(step_id);
        let step = self.step_for_item(&at_step)?;
        if step
            .as_ref()
            .is_none_or(|step| text(step, "entryAction") != action)
        {
            return Ok(None);
        }
        let slug = self.kind_slug(&at_step)?;
        let place = match self.core_kind(&slug) {
            Some(kind) => {
                let (answers, store) = self.deps();
                kind.capacity_key_of(Deps::new(store, &answers), &at_step)?
            }
            // A pack's kind: its `capacityKeyOf`, as the pack answered it for this pass
            // (`scheduling.capacityKeyOf?.(atStep)`); no answer is no shared disk.
            None => self
                .last_scheduling
                .borrow()
                .as_ref()
                .and_then(|answers| answers.capacity_key(&at_step))
                .unwrap_or(Value::Null),
        };
        Ok(Some(if place.is_null() {
            json!([])
        } else {
            json!([place])
        }))
    }

    /// `prepareWorkspace(item, action)`: the core's kinds here, a pack's over `call pack.*`.
    pub(crate) async fn prepare_workspace(&self, item: &Value, action: &str) -> Outcome<Value> {
        let slug = self.kind_slug(item)?;
        match self.core_kind(&slug) {
            Some(kind) => {
                let (answers, store) = self.deps();
                kind.prepare(Deps::new(store, &answers), item)
            }
            None => {
                self.pack(
                    "kinds",
                    "prepare",
                    json!({ "slug": slug, "itemId": text(item, "id"), "action": action }),
                )
                .await
            }
        }
    }

    /// `attachWorkspace(item, agent, workspace)`: what the workspace lends this agent for one
    /// turn, the agent's sandbox on it and whether that sandbox can start here (EO-935).
    pub(crate) async fn attach_workspace(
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
            json!({ "attachment": attached, "agentId": text(agent, "id"), "itemId": text(item, "id"), "cwd": workspace["cwd"] }),
        )
        .await
    }

    /// `attachSourceOf(item, run)`: where the run's files are taken from (EO-299); never from a
    /// chat or a workspace of no disk.
    pub(crate) fn attach_source_of(&self, item: &Value, run: &Value) -> Outcome<Option<Value>> {
        let cwd = text(run, "cwd");
        if cwd.is_empty() || is_conversation_step(opt_text(item, "stepId")) {
            return Ok(None);
        }
        if self.kind_slug(item)? == NONE_KIND {
            return Ok(None);
        }
        Ok(Some(json!({ "runId": run["id"], "directory": cwd })))
    }

    /// `detectCliTools(tools, cwd)`: each tool's command looked for on this machine.
    fn detect_cli_tools(&self, tools: &[Value], cwd: &str) -> Vec<(String, Value)> {
        tools
            .iter()
            .map(|tool| {
                let command = text(tool, "command").to_owned();
                let options = crate::core::providers::cli_tools::ProbeOptions::from_json(
                    &json!({ "cwd": cwd }),
                );
                let detection =
                    crate::core::providers::cli_tools::detect_cli_tool(&command, &options);
                (command, detection)
            })
            .collect()
    }

    /// `prepareToolDirectory(item, agent)`: the agent's tool directory written for the run's
    /// scope (EO-107), with the administrative server where its grant allows it (invariant 11).
    pub(crate) fn prepare_tool_directory(
        &self,
        item: &Value,
        agent: &Value,
        scope: &Value,
    ) -> Outcome<Option<(String, Vec<String>)>> {
        let Some(root) = &self.options.tool_directory_root else {
            return Ok(None);
        };
        let providers = self.providers()?;
        let admin = providers.context.admin.as_ref().and_then(|host| {
            crate::core::providers::admin_delivery::admin_delivery_for(agent, Some(host.as_ref()))
        });
        let (answers, _) = self.deps();
        let written = crate::core::providers::plugin_directory::write_agent_tool_directory(
            &answers,
            root,
            text(item, "id"),
            text(agent, "id"),
            scope,
            admin.as_ref(),
        )?;
        Ok(written.map(|written| (written.path.clone(), written.server_names.clone())))
    }

    /// `postDispatchNotices(item, agent)`: each notice the engine has about the agent, once.
    async fn post_dispatch_notices(&self, item: &Value, agent: &Value) -> Outcome<()> {
        let notices = self
            .pack(
                "engine",
                "dispatchNotices",
                json!({ "agentId": text(agent, "id") }),
            )
            .await?;
        let notices = notices.as_array().cloned().unwrap_or_default();
        if notices.is_empty() {
            return Ok(());
        }
        let mut said: Vec<String> =
            comments::list_comments_for_item(&self.store, text(item, "id"))?
                .iter()
                .filter(|comment| text(comment, "authorType") == "engine")
                .map(|comment| text(comment, "body").to_owned())
                .collect();
        for body in notices {
            let body = body.as_str().unwrap_or_default().to_owned();
            if said.contains(&body) {
                continue;
            }
            self.post_comment(json!({ "itemId": text(item, "id"), "author": { "type": "engine" }, "kind": "note", "body": body }))?;
            said.push(body);
        }
        Ok(())
    }

    /// `turnMemoryScopes(item)`: the scopes a run on the item reads and writes; none where they
    /// cannot be read (said, as the TypeScript warns).
    pub(crate) fn turn_memory_scopes(&self, item: &Value) -> Outcome<Value> {
        let conversation = is_conversation_step(opt_text(item, "stepId"));
        let works = !conversation && self.kind_slug(item)? != NONE_KIND;
        let (answers, store) = self.deps();
        match crate::core::memory::dispatch::memory_scopes_for(
            Deps::new(store, &answers),
            item,
            &json!({ "worksInWorkspace": works }),
        ) {
            Ok(scopes) => Ok(scopes),
            Err(error) => {
                eprintln!(
                    "[eo] the memory scopes of {} could not be read: {error}",
                    text(item, "key")
                );
                Ok(json!([]))
            }
        }
    }

    /// `memoryWritingFor(agent, scopes)`: the section on writing memory, for an agent that may.
    pub(crate) fn memory_writing_for(
        &self,
        agent: &Value,
        scopes: &Value,
    ) -> Outcome<Option<String>> {
        if !core_agent_capabilities_rs::port::memory_note_enabled(agent.clone()).map_err(Thrown)? {
            return Ok(None);
        }
        desktop_memory_rs::port::render_memory_writing_section(scopes.clone()).map_err(Thrown)
    }

    /// `withMemoryWriting(text, agent, scopes)`.
    pub(crate) fn with_memory_writing(
        &self,
        said: &str,
        agent: &Value,
        scopes: &Value,
    ) -> Outcome<String> {
        Ok(match self.memory_writing_for(agent, scopes)? {
            Some(writing) => format!("{said}\n\n{writing}"),
            None => said.to_owned(),
        })
    }

    /// `memoryBeforeStart(run, item, agent, action, scopes, agentGone)`: the memory chosen for
    /// the run, its section and the section on writing it; `None` where the run was closed while
    /// the memory was being chosen (the selection's side call is S10a's).
    pub(crate) async fn memory_before_start(
        &self,
        run: &Value,
        item: &Value,
        agent: &Value,
        action: &str,
        scopes: &Value,
    ) -> Outcome<Option<Option<String>>> {
        if scopes.as_array().is_none_or(Vec::is_empty) {
            return Ok(Some(None));
        }
        let writing = self.memory_writing_for(agent, scopes)?;
        let with_writing = |section: Option<String>| -> Option<String> {
            match (section, writing.clone()) {
                (None, writing) => writing,
                (Some(section), None) => Some(section),
                (Some(section), Some(writing)) => Some(format!("{section}\n\n{writing}")),
            }
        };
        let guards = self.read_guards()?;
        let input = json!({
            "item": item,
            "agent": agent,
            "action": action,
            "runId": run["id"],
            "backend": self.runs_on_provider(agent, item),
            "scopes": scopes,
            "conversation": is_conversation_step(opt_text(item, "stepId")),
            "thresholdChars": guards["memoryDeliveryChars"],
            "now": self.now(),
        });
        let delivered = {
            let (answers, store) = self.deps();
            crate::core::memory::dispatch::deliver_memory(Deps::new(store, &answers), &input)
        };
        let memory = match delivered {
            Ok(crate::core::memory::dispatch::Delivery::Delivered(memory)) => memory,
            Ok(crate::core::memory::dispatch::Delivery::Selecting(selecting)) => {
                let answer = self
                    .seams
                    .side_calls
                    .select_memory(selecting.request.clone())
                    .await
                    .map_err(Thrown);
                let finished = {
                    let (answers, store) = self.deps();
                    crate::core::memory::dispatch::deliver_selected(
                        Deps::new(store, &answers),
                        &input,
                        selecting,
                        answer,
                    )
                };
                let finished = match finished {
                    Ok(finished) => finished,
                    Err(error) => {
                        eprintln!(
                            "[eo] memory was not delivered to run {}: {error}",
                            text(run, "id")
                        );
                        return Ok(Some(with_writing(None)));
                    }
                };
                if self
                    .get_run(text(run, "id"))?
                    .is_none_or(|row| text(&row, "status") != "queued")
                {
                    return Ok(None);
                }
                finished
            }
            Err(error) => {
                eprintln!(
                    "[eo] memory was not delivered to run {}: {error}",
                    text(run, "id")
                );
                return Ok(Some(with_writing(None)));
            }
        };
        if memory["event"]["candidateCount"]
            .as_f64()
            .is_some_and(|count| count > 0.0)
        {
            match self.record.append_run_event(
                &self.store,
                text(run, "id"),
                "memory_delivered",
                &memory["event"],
            ) {
                // One more run given these scopes' memory: the scheduled consolidation counts
                // those (EO-480, S10c).
                Ok(_) => self.consolidator.poke(),
                Err(error) => eprintln!(
                    "[eo] what run {} was given from memory could not be recorded: {error}",
                    text(run, "id")
                ),
            }
        }
        Ok(Some(with_writing(
            memory["section"].as_str().map(str::to_owned),
        )))
    }

    /// `outputSchemaFor(registryFor(item), action, typeOf(item), definingRole(item, agent))`.
    pub(crate) async fn output_schema(
        &self,
        item: &Value,
        agent: &Value,
        action: &str,
    ) -> Outcome<Value> {
        self.pack(
            "registry",
            "outputSchemaFor",
            json!({ "itemId": text(item, "id"), "action": action, "role": self.defining_role(item, agent) }),
        )
        .await
    }

    /// `definingRole(item, agent)`: the role whose definitions the action is read from; none for
    /// a preview.
    pub(crate) fn defining_role(&self, item: &Value, agent: &Value) -> Value {
        if item.get("previewAt").is_some_and(|at| !at.is_null()) {
            Value::Null
        } else {
            agent["role"].clone()
        }
    }

    /// `discussionTurnOptions(item, agent)`: deltas streamed, a chat's own settings, the budget
    /// left, the skills' scope, the step's environment and the turn's item.
    pub(crate) async fn discussion_turn_options(
        &self,
        item: &Value,
        agent: &Value,
    ) -> Outcome<Map<String, Value>> {
        let answer = self
            .pack(
                "engine",
                "discussionTurnOptions",
                json!({ "itemId": text(item, "id"), "agentId": text(agent, "id") }),
            )
            .await?;
        Ok(answer.as_object().cloned().unwrap_or_default())
    }

    /// `processScopeOf(runId)`: the run's process scope, with its memory ceiling (EO-738).
    pub(crate) async fn process_scope(&self, run_id: &str) -> Outcome<Value> {
        self.pack("engine", "processScope", json!({ "runId": run_id }))
            .await
    }

    /// `providerFor(agent, item)`: S4's provider for the agent as it runs on this item (`runsOn`:
    /// the demo for a preview, EO-313), Node's context for its turns read first.
    pub(crate) async fn provider_for(&self, agent: &Value, item: &Value) -> Outcome<BuiltProvider> {
        let facts = self.pack("engine", "providerFacts", json!({})).await?;
        self.node_context.set(facts["node"].clone());
        *self.intelligence.borrow_mut() = facts["intelligence"].clone();
        let providers = self.providers()?;
        providers
            .cache
            .provider_for_agent(&self.runs_on(agent, item), &providers.context)
    }

    /// `openTurn(item, workspace, attachment, open)`: a sandbox that cannot start refuses the
    /// turn rather than run it unsandboxed (EO-935); otherwise the turn.
    pub(crate) fn open_turn(
        &self,
        attachment: &Value,
        open: impl FnOnce() -> Result<HostTurn, String>,
    ) -> Result<HostTurn, String> {
        if let Some(refusal) = opt_text(attachment, "sandboxRefusal") {
            return Err(refusal.to_owned());
        }
        open()
    }
}

/// Node's context for a turn (PROTOCOL.md, `node`), as the backend last said it: fetched before
/// every turn is built, since the turn reads it synchronously.
#[derive(Default)]
pub struct NodeContextCache(std::cell::RefCell<Option<Value>>);

impl NodeContextCache {
    pub fn set(&self, context: Value) {
        *self.0.borrow_mut() = Some(context);
    }

    /// What the backend last said, if it has said anything yet.
    pub fn peek(&self) -> Option<Value> {
        self.0.borrow().clone()
    }
}

impl crate::core::providers::seams::NodeContext for NodeContextCache {
    /// What the backend last said. It says it at `core.supervisor.start`, before the provider
    /// client exists (F2), so this is never unsaid in a launch with a backend; without one, the
    /// core's own process stands in, as Node's would, less what only Node knows (its `execPath`,
    /// the search PATH and the chosen binaries), and the line says so once.
    fn node(&self) -> Value {
        if let Some(context) = self.0.borrow().clone() {
            return context;
        }
        eprintln!(
            "[eo] the provider host was asked for Node's context before the backend said it; the core's own environment stands in"
        );
        let own = own_process_context();
        self.set(own.clone());
        own
    }
}

/// PROTOCOL.md's `node`, as far as the core's own process can say it.
fn own_process_context() -> Value {
    let env: serde_json::Map<String, Value> = std::env::vars()
        .map(|(name, value)| (name, Value::String(value)))
        .collect();
    let cwd = std::env::current_dir()
        .map(|cwd| cwd.to_string_lossy().into_owned())
        .unwrap_or_default();
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    json!({
        "env": env,
        "execPath": "",
        "cwd": cwd,
        "home": home,
        "spawnPath": null,
        "eoBinary": null,
        "supervisor": null,
    })
}

/// The cache, shared by the supervisor (which fills it) and the provider client (which reads it).
pub type SharedNodeContext = Rc<NodeContextCache>;
