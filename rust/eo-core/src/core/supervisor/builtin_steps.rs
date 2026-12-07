//! Steps EO runs itself (rust/W7D.md, S8): `runBuiltin`/`runBuiltinHeld` (ARCHITECTURE.md, "A
//! step"), a step that keeps checking (`runWatchCheck`, `parkWatch`, `stepToWatch`, EO-456),
//! `handWatchToRecord`, and a step a trial plan mocks (`runMockedStep`, EO-584) — S5's
//! [`Builtins`] seam made real.
//!
//! What a step runs is one of three things, told apart as the TypeScript tells them: a core
//! function (`wait_until`, `core_builtins.rs`), a pack's function (`open_pull_request` and the
//! rest, still Node's: `call pack.builtins.run`, with the transcript handed back), or a module
//! (KAN-105), run on the core's own module host ([`super::module_steps`]). Whichever it was, the
//! run row, the transcript, the verification and the route are the same code, and the item moves
//! only through `transitionItem` (invariant 1). Every way a step stops short parks the item with
//! a comment (invariant 8).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::builtins::BuiltinContext;
use super::core_builtins::{WAITING_RESULT, core_builtin_actions, run_core_builtin};
use super::run_supervisor::{Active, Supervisor, opt_text, text};
use super::seams::{Builtins, LocalFuture};
use super::side_call_slots::{AbortController, AbortSignal};
use super::watches::{ChecksInFlight, WATCH_ROUTED_REASON, WATCH_VERIFICATION_FAILED_REASON};
use crate::core::jobs::module_host::ModuleHost;
use crate::core::store::run_events::RunEventBuffer;
use crate::core::store::{Outcome, Thrown, runs};
use crate::core::unported::Deps;

/// `MOCKED_STEP_REASON`.
pub const MOCKED_STEP_REASON: &str = "mocked on a trial";
/// `FAILED_RESULT`.
pub const FAILED_RESULT: &str = "failed";
/// `VERIFICATION_FAILED_RESULT`.
pub const VERIFICATION_FAILED_RESULT: &str = "verification_failed";
/// `WATCH_FAILURE_LIMIT`.
pub const WATCH_FAILURE_LIMIT: u32 = 6;

/// `previewBuiltinRunner(action, results)` (EO-313): the line it reports and what it answers —
/// the first result the registry declares, so the preview carries on down the pipeline.
pub fn preview_builtin(action: &str, results: Option<&[String]>) -> (String, Value) {
    let line = super::module_steps::would_have_sent_line(action, &json!({}));
    let outcome = match results.and_then(|results| results.first()) {
        Some(first) => json!({ "ok": true, "result": first, "detail": "" }),
        None => json!({
            "ok": false,
            "reason": format!("\"{action}\" declares no result, so a preview of it has nothing to report."),
        }),
    };
    (line, outcome)
}

/// What runs on a `builtin` or `module` step.
#[derive(Clone)]
pub(crate) enum Runner {
    /// One of the core's own functions.
    Core,
    /// A pack's function, run by the backend.
    Pack,
    /// A module, the catalogued row.
    Module(Value),
    /// A preview of a builtin: its declared results.
    Preview(Option<Vec<String>>),
}

/// What a runner is handed (`BuiltinContext`).
pub(crate) struct RunnerContext {
    pub item: Value,
    pub action: String,
    pub run_id: String,
    pub inputs: Option<Value>,
    pub report: Rc<dyn Fn(&str)>,
    pub signal: AbortSignal,
    /// A check's row, made the first time something names it (EO-456).
    pub ensure_run: Option<Rc<dyn Fn() -> Outcome<()>>>,
    /// The row a check would make, for a pack's function to make it in the backend.
    pub ensure_row: Option<Value>,
    /// The pack made the check's row itself: said, so the row is known to exist.
    pub adopt_run: Option<Rc<dyn Fn()>>,
    /// Where it worked, recorded as it is asked for (EO-297).
    pub on_prepared: Rc<dyn Fn(&str)>,
}

/// A check's result, handed back to be routed: its run, what it answered and what it said.
struct Checked {
    run: Value,
    outcome: Value,
    lines: Vec<String>,
}

/// S5's [`Builtins`] seam made real, with the core's module host.
pub struct SupervisorBuiltins {
    me: Weak<SupervisorBuiltins>,
    supervisor: RefCell<Weak<Supervisor>>,
    pub(crate) module_host: Option<ModuleHost>,
    /// The store and the backend the module host's reads answer from (`moduleItemReader`).
    pub(crate) reads: Option<(
        Arc<crate::ported::store::Store>,
        Arc<crate::ported::write::Writer>,
    )>,
    /// `markCheckInFlight` (EO-699).
    pub(crate) checks: ChecksInFlight,
}

impl SupervisorBuiltins {
    pub fn new(
        module_host: Option<ModuleHost>,
        reads: Option<(
            Arc<crate::ported::store::Store>,
            Arc<crate::ported::write::Writer>,
        )>,
    ) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            supervisor: RefCell::new(Weak::new()),
            module_host,
            reads,
            checks: ChecksInFlight::default(),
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

impl Builtins for SupervisorBuiltins {
    fn module_host(&self) -> Option<ModuleHost> {
        self.module_host.clone()
    }
    fn module_reads(
        &self,
    ) -> Option<(
        Arc<crate::ported::store::Store>,
        Arc<crate::ported::write::Writer>,
    )> {
        self.reads.clone()
    }
    fn run_builtin(&self, dispatch: Value) -> LocalFuture<()> {
        let supervisor = self.supervisor();
        let me = self.me();
        Box::pin(async move {
            let (Some(supervisor), Some(me)) = (supervisor, me) else {
                return;
            };
            if let Err(error) = me.run_builtin(&supervisor, &dispatch).await {
                supervisor.warn(
                    &format!(
                        "running \"{}\" on {} failed",
                        text(&dispatch, "action"),
                        text(&dispatch["item"], "key")
                    ),
                    &error,
                );
            }
        })
    }

    fn run_mocked_step(&self, dispatch: Value) -> LocalFuture<()> {
        let supervisor = self.supervisor();
        Box::pin(async move {
            let Some(supervisor) = supervisor else {
                return;
            };
            let agent = dispatch.get("agent").filter(|agent| !agent.is_null());
            let parked = dispatch.get("parked").filter(|parked| !parked.is_null());
            let done = supervisor
                .run_mocked_step(
                    &dispatch["item"],
                    agent,
                    text(&dispatch, "action"),
                    opt_text(&dispatch, "stepId"),
                    parked,
                )
                .await;
            if let Err(error) = done {
                supervisor.warn("a mocked step could not be reported", &error);
            }
        })
    }

    fn watch_hold(&self) -> Value {
        self.supervisor()
            .map_or(Value::Null, |supervisor| supervisor.current_watch_hold())
    }
}

impl SupervisorBuiltins {
    fn me(&self) -> Option<Rc<Self>> {
        self.me.upgrade()
    }

    /// `runBuiltin(item, action, stepId, opts)`: under the item lock (EO-132), then the watch
    /// handed to the record (EO-456).
    async fn run_builtin(&self, supervisor: &Rc<Supervisor>, dispatch: &Value) -> Outcome<()> {
        let item = &dispatch["item"];
        let item_id = text(item, "id").to_owned();
        let hold = if dispatch["holdingItemLock"] == true {
            None
        } else {
            let Some(hold) = supervisor.item_lock.acquire(&item_id) else {
                return Ok(());
            };
            Some(hold)
        };
        let done = self.run_builtin_held(supervisor, dispatch).await;
        if let Some(hold) = hold {
            hold.release();
        }
        done?;
        self.hand_watch_to_record(supervisor, item, opt_text(dispatch, "stepId"))
            .await;
        Ok(())
    }

    /// `handWatchToRecord(item, stepId)`: what a check queued goes to the record now, not on the
    /// next tick. Nothing on a solo desktop.
    async fn hand_watch_to_record(
        &self,
        supervisor: &Rc<Supervisor>,
        item: &Value,
        step_id: Option<&str>,
    ) {
        if item.get("previewAt").is_some_and(|at| !at.is_null()) {
            return;
        }
        match supervisor.step_to_watch(item, step_id) {
            Ok(Some(_)) => {}
            _ => return,
        }
        let Some(flushed) = supervisor.seams.record.flush() else {
            return;
        };
        if let Err(error) = flushed.await {
            eprintln!(
                "[eo] the watch on {} could not be handed to the record yet: {}",
                text(item, "key"),
                error.0
            );
        }
    }

    /// `isBuiltinAction(registry, action)` and `builtinResults(registry, action)`, asked of the
    /// registry the packs fold.
    async fn builtin_facts(
        &self,
        supervisor: &Supervisor,
        action: &str,
    ) -> Outcome<(bool, Option<Vec<String>>)> {
        let answer = supervisor
            .pack("registry", "builtin", json!({ "action": action }))
            .await?;
        let results = answer["results"].as_array().map(|results| {
            results
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });
        Ok((answer["builtin"] == true, results))
    }

    /// The runner for `action`, or none (`builtins[action]` / `moduleRunner?.(action)`).
    async fn runner_for(
        &self,
        supervisor: &Supervisor,
        action: &str,
        builtin: bool,
        results: Option<Vec<String>>,
        previewing: bool,
    ) -> Outcome<Option<Runner>> {
        if builtin {
            if previewing {
                return Ok(Some(Runner::Preview(results)));
            }
            return Ok(Some(if core_builtin_actions().contains(&action) {
                Runner::Core
            } else {
                Runner::Pack
            }));
        }
        Ok(supervisor.module_runner(action)?.map(Runner::Module))
    }

    /// The refusal for a step whose function is not there.
    fn no_runner(action: &str, builtin: bool) -> Value {
        json!({
            "ok": false,
            "reason": if builtin {
                format!("\"{action}\" is not one of EO's built-in functions.")
            } else {
                "This step runs a module that is missing, deleted, or no longer approved. Check it under Settings → Modules.".to_owned()
            },
        })
    }

    /// One run of a runner: whatever it throws is an outcome.
    pub(crate) async fn invoke(
        &self,
        supervisor: &Rc<Supervisor>,
        runner: &Runner,
        context: &RunnerContext,
    ) -> Value {
        match runner {
            Runner::Core => {
                let (answers, store) = supervisor.deps();
                let report = Rc::clone(&context.report);
                let report_fn = move |line: &str| report(line);
                let ensure = context.ensure_run.clone();
                let ensure_fn = move || match &ensure {
                    Some(ensure) => ensure(),
                    None => Ok(()),
                };
                let built = BuiltinContext {
                    deps: Deps::new(store, &answers),
                    item: &context.item,
                    run_id: &context.run_id,
                    inputs: context.inputs.as_ref(),
                    report: Some(&report_fn),
                    signal: Some(context.signal.clone()),
                    ensure_run: context
                        .ensure_run
                        .as_ref()
                        .map(|_| &ensure_fn as &dyn Fn() -> Outcome<()>),
                };
                match run_core_builtin(&context.action, &built, supervisor.now() as f64) {
                    Some(Ok(outcome)) => outcome,
                    Some(Err(Thrown(reason))) => json!({ "ok": false, "reason": reason }),
                    None => Self::no_runner(&context.action, true),
                }
            }
            Runner::Pack => {
                let busy = supervisor.busy();
                let asked = supervisor.seams.pack.call(
                    "builtins",
                    "run",
                    json!({
                        "action": context.action,
                        "itemId": context.item["id"],
                        "runId": context.run_id,
                        "inputs": context.inputs.clone().unwrap_or(Value::Null),
                        "ensure": context.ensure_row.clone().unwrap_or(Value::Null),
                    }),
                    Some(context.signal.clone()),
                );
                let answer = asked.await;
                tokio::task::yield_now().await;
                drop(busy);
                match answer {
                    Ok(answer) => {
                        if answer["ensured"] == true
                            && let Some(adopt) = &context.adopt_run
                        {
                            adopt();
                        }
                        if let Some(cwd) = opt_text(&answer, "cwd") {
                            (context.on_prepared)(cwd);
                        }
                        for line in answer["lines"].as_array().cloned().unwrap_or_default() {
                            if let Some(line) = line.as_str() {
                                (context.report)(line);
                            }
                        }
                        answer["outcome"].clone()
                    }
                    Err(reason) => json!({ "ok": false, "reason": reason }),
                }
            }
            Runner::Module(catalogued) => {
                self.run_module_step(supervisor, catalogued, context).await
            }
            Runner::Preview(results) => {
                let (line, outcome) = preview_builtin(&context.action, results.as_deref());
                (context.report)(&line);
                outcome
            }
        }
    }

    /// `runBuiltinHeld(item, action, stepId, opts)`: the item already claimed.
    async fn run_builtin_held(&self, supervisor: &Rc<Supervisor>, dispatch: &Value) -> Outcome<()> {
        let item = dispatch["item"].clone();
        let item_id = text(&item, "id").to_owned();
        let action = text(dispatch, "action").to_owned();
        let step_id = opt_text(dispatch, "stepId").map(str::to_owned);
        if supervisor.held_back(None, Some(&item_id))? || supervisor.shelved(&item_id)? {
            return Ok(());
        }
        // `stillEligible` (EO-175): still the step this was decided from.
        if dispatch["fromScheduler"] == true
            && let Some(step) = step_id.as_deref()
            && supervisor
                .step_authorisation_blocker(&item_id, None, step, &action)?
                .is_some()
        {
            return Ok(());
        }
        // A step a trial plan mocks runs no module and no builtin (EO-584).
        if supervisor.mocked_on_trial(&item, step_id.as_deref())? {
            supervisor
                .run_mocked_step(&item, None, &action, step_id.as_deref(), None)
                .await?;
            return Ok(());
        }

        // Nothing installed (KAN-144): a `module` step is exempt.
        let unavailable = supervisor
            .pack(
                "registry",
                "dispatchRefusal",
                json!({ "role": null, "action": action }),
            )
            .await?;
        if let Some(unavailable) = unavailable.as_str() {
            let on_step = step_id
                .clone()
                .or_else(|| opt_text(&item, "stepId").map(str::to_owned));
            let dispatched_step = match &on_step {
                None => None,
                Some(on) if Some(on.as_str()) == opt_text(&item, "stepId") => {
                    supervisor.step_for_item(&item)?
                }
                Some(on) => supervisor.step_by_id(on)?,
            };
            if dispatched_step
                .as_ref()
                .is_none_or(|step| text(step, "type") != "module")
            {
                let initiation = supervisor.workflow_initiation_id(&item, &action)?;
                if supervisor.already_refused(&item_id, &initiation)? {
                    return Ok(());
                }
                let attempt = supervisor.count_attempts(&item_id, &initiation)? + 1;
                supervisor.seams.guards.refuse_dispatch(json!({
                    "item": item,
                    "agent": null,
                    "action": action,
                    "reason": unavailable,
                    "initiationId": initiation,
                    "attempt": attempt,
                }));
                return Ok(());
            }
        }

        let (builtin, results) = self.builtin_facts(supervisor, &action).await?;
        let previewing = item.get("previewAt").is_some_and(|at| !at.is_null());
        let runner = self
            .runner_for(supervisor, &action, builtin, results, previewing)
            .await?;

        // A step that keeps checking (EO-456): the check first, with no run row.
        let watching = if previewing {
            None
        } else {
            supervisor.step_to_watch(&item, step_id.as_deref())?
        };
        let mut checked: Option<Checked> = None;
        if let Some(watching) = &watching {
            match self
                .run_watch_check(
                    supervisor,
                    &item,
                    &action,
                    watching,
                    runner.as_ref(),
                    builtin,
                    dispatch["resumingWatch"] == true,
                )
                .await?
            {
                Some(result) => checked = Some(result),
                None => return Ok(()),
            }
        }

        let run = match &checked {
            Some(checked) => checked.run.clone(),
            None => {
                let mut create = Map::new();
                create.insert("itemId".into(), json!(item_id));
                create.insert("agentId".into(), Value::Null);
                create.insert("action".into(), json!(action));
                if let Some(step) = &step_id {
                    create.insert("stepId".into(), json!(step));
                }
                if let Some(place) =
                    supervisor.dispatch_place(&item, step_id.as_deref(), &action)?
                {
                    create.insert("dispatchedIn".into(), place);
                }
                create.insert("status".into(), json!("running"));
                create.insert(
                    "provider".into(),
                    json!(if builtin { "builtin" } else { "module" }),
                );
                let run = runs::create_run(&supervisor.store, &Value::Object(create))?;
                supervisor
                    .update_run(text(&run, "id"), json!({ "startedAt": supervisor.now() }))?;
                run
            }
        };
        let run_id = text(&run, "id").to_owned();
        supervisor.announce_run(&run_id, &item_id, "running");

        // Registered so this run can be cancelled like any other, with the transcript's one
        // buffer (one writer of `run_events` per run, invariant 3).
        let controller = AbortController::new();
        let transcript = Transcript::open(supervisor, &run_id);
        supervisor.state.borrow_mut().active.push((
            run_id.clone(),
            Active {
                controller: controller.clone(),
                stream: None,
                restart_intent: Value::Null,
                buffer: Some(Rc::clone(&transcript.buffer)),
            },
        ));

        for line in checked
            .as_ref()
            .map(|checked| checked.lines.clone())
            .unwrap_or_default()
        {
            transcript.report(&line);
        }

        // What the step set for its inputs (EO-459), by the item's own version where it stands.
        let ran_step = match step_id.as_deref() {
            None => supervisor.step_for_item(&item)?,
            Some(step) if Some(step) == opt_text(&item, "stepId") => {
                supervisor.step_for_item(&item)?
            }
            Some(step) => supervisor.step_by_id(step)?,
        };

        let ran = match (&checked, &runner) {
            (Some(checked), _) => checked.outcome.clone(),
            (None, Some(runner)) => {
                let recorded = Rc::downgrade(supervisor);
                let recorded_run = run_id.clone();
                let report_to = Rc::clone(&transcript);
                let context = RunnerContext {
                    item: item.clone(),
                    action: action.clone(),
                    run_id: run_id.clone(),
                    inputs: ran_step.as_ref().map(|step| step["inputs"].clone()),
                    report: Rc::new(move |line: &str| report_to.report(line)),
                    signal: controller.signal(),
                    ensure_run: None,
                    ensure_row: None,
                    adopt_run: None,
                    on_prepared: Rc::new(move |cwd: &str| {
                        if let Some(supervisor) = recorded.upgrade()
                            && let Err(error) =
                                supervisor.update_run(&recorded_run, json!({ "cwd": cwd }))
                        {
                            supervisor.warn("a run's directory could not be recorded", &error);
                        }
                    }),
                };
                self.invoke(supervisor, runner, &context).await
            }
            (None, None) => Self::no_runner(&action, builtin),
        };
        // A host its scope stopped for running out of memory (EO-738).
        let out_of_memory = if checked.is_none() && runner.is_some() {
            supervisor.module_ran_out_of_memory(&ran, &run_id).await
        } else {
            None
        };
        let ran_out_words = match &out_of_memory {
            Some(report) => Some(supervisor.out_of_memory_reason(report, None, &action)?),
            None => None,
        };
        let outcome = match &ran_out_words {
            Some(words) => json!({ "ok": false, "reason": words }),
            None => ran,
        };

        // Cancelled while it ran: whoever cancelled has been told.
        if supervisor.take_forced_cancellation(&run_id) {
            transcript.close();
            supervisor
                .state
                .borrow_mut()
                .active
                .retain(|(id, _)| *id != run_id);
            supervisor.update_run(
                &run_id,
                json!({ "status": "cancelled", "endedAt": supervisor.now() }),
            )?;
            supervisor.announce_run(&run_id, &item_id, "cancelled");
            return Ok(());
        }

        if outcome["ok"] == true {
            let detail = text(&outcome, "detail");
            if !detail.is_empty() {
                transcript.append("output", json!({ "type": "output", "text": detail }));
            }
        } else {
            transcript.append(
                "error",
                json!({ "type": "error", "message": outcome["reason"] }),
            );
        }
        transcript.close();
        supervisor
            .state
            .borrow_mut()
            .active
            .retain(|(id, _)| *id != run_id);

        let current = supervisor
            .get_item(&item_id)?
            .unwrap_or_else(|| item.clone());
        let moved = current.get("stepId") != item.get("stepId");
        let step = supervisor.step_for_item(&current)?;

        if let (Some(report), Some(words)) = (&out_of_memory, &ran_out_words) {
            if moved {
                supervisor.update_run(
                    &run_id,
                    json!({ "status": "failed", "error": words, "endedAt": supervisor.now() }),
                )?;
                supervisor.post_comment(json!({
                    "itemId": item_id,
                    "runId": run_id,
                    "author": { "type": "engine" },
                    "kind": "escalation",
                    "body": words,
                    "mentions": [{ "type": "human" }],
                }))?;
                supervisor.announce_run(&run_id, &item_id, "failed");
                return Ok(());
            }
            return supervisor.end_out_of_memory(&run_id, &item, None, &action, None, report);
        }

        let options = outcome
            .get("options")
            .filter(|options| {
                options
                    .as_array()
                    .is_some_and(|options| !options.is_empty())
            })
            .cloned();
        if outcome["ok"] != true {
            let reason = text(&outcome, "reason").to_owned();
            let destination = match (&step, builtin && !moved) {
                (Some(step), true) => supervisor.route_on_result(&item, step, FAILED_RESULT)?,
                _ => Value::Null,
            };
            if !destination.is_null() {
                if destination.get("stepId") == step.as_ref().and_then(|step| step.get("id")) {
                    supervisor.update_run(&run_id, json!({ "status": "awaiting_input", "error": reason, "endedAt": supervisor.now() }))?;
                    let step_name = step.as_ref().map_or("This step", |step| text(step, "name"));
                    let mut comment = json!({
                        "itemId": item_id,
                        "runId": run_id,
                        "author": { "type": "engine" },
                        "kind": "escalation",
                        "body": format!(
                            "\"{action}\" could not finish: {reason}\n\n\"{step_name}\" routes its own failures back to itself, which would run it again against exactly what it just refused, so this is waiting for you instead."
                        ),
                        "mentions": [{ "type": "human" }],
                    });
                    if let Some(options) = &options {
                        comment["options"] = options.clone();
                    }
                    supervisor.post_comment(comment)?;
                    supervisor.announce_run(&run_id, &item_id, "awaiting_input");
                    return Ok(());
                }
                let answers = supervisor.answers();
                let refused = match super::route_result::hand_off_refusal(
                    Deps::new(&supervisor.store, &answers),
                    &item,
                    &destination,
                )? {
                    Some(refused) => Some(refused),
                    None => {
                        supervisor
                            .hand_off_module_refusal(&item, &destination)
                            .await?
                    }
                };
                if let Some(refused) = refused {
                    supervisor.update_run(&run_id, json!({ "status": "awaiting_input", "error": refused, "endedAt": supervisor.now() }))?;
                    supervisor.announce_run(&run_id, &item_id, "awaiting_input");
                    return Ok(());
                }
                supervisor.update_run(
                    &run_id,
                    json!({
                        "status": "failed",
                        "error": reason,
                        "result": { "raw": outcome, "parsed": { "result": FAILED_RESULT } },
                        "endedAt": supervisor.now(),
                    }),
                )?;
                let mut comment = json!({
                    "itemId": item_id,
                    "runId": run_id,
                    "author": { "type": "engine" },
                    "kind": if options.is_some() { "escalation" } else { "note" },
                    "body": format!("\"{action}\" could not finish: {reason}"),
                });
                if let Some(options) = &options {
                    comment["options"] = options.clone();
                    comment["mentions"] = json!([{ "type": "human" }]);
                }
                supervisor.post_comment(comment)?;
                supervisor.record.apply_transition(
                    &supervisor.store,
                    &json!({
                        "itemId": item_id,
                        "toStepId": destination["stepId"],
                        "toPipelineId": destination["pipelineId"],
                        "actor": "engine",
                        "runId": run_id,
                        "reason": "built-in step failed",
                        "resultKey": destination.get("resultKey").cloned().unwrap_or(Value::Null),
                    }),
                )?;
                supervisor
                    .settle_item(&item, text(&destination, "stepId"))
                    .await?;
                supervisor.announce_run(&run_id, &item_id, "failed");
                return Ok(());
            }
            if builtin && moved {
                supervisor.update_run(
                    &run_id,
                    json!({
                        "status": "failed",
                        "error": reason,
                        "result": { "raw": outcome, "parsed": { "result": FAILED_RESULT } },
                        "endedAt": supervisor.now(),
                    }),
                )?;
                let mut comment = json!({
                    "itemId": item_id,
                    "runId": run_id,
                    "author": { "type": "engine" },
                    "kind": "escalation",
                    "body": format!("\"{action}\" could not finish, and this ticket had moved on by the time it stopped, so nothing was routed: {reason}"),
                    "mentions": [{ "type": "human" }],
                });
                if let Some(options) = &options {
                    comment["options"] = options.clone();
                }
                supervisor.post_comment(comment)?;
                supervisor.announce_run(&run_id, &item_id, "failed");
                return Ok(());
            }
            supervisor.update_run(
                &run_id,
                json!({ "status": "awaiting_input", "error": reason, "endedAt": supervisor.now() }),
            )?;
            let row = supervisor.get_run(&run_id)?.unwrap_or_else(|| run.clone());
            let subject = supervisor.run_subject(&row)?;
            let mut comment = json!({
                "itemId": item_id,
                "runId": run_id,
                "author": { "type": "engine" },
                "kind": "escalation",
                "body": format!("{subject} could not finish: {reason}"),
                "mentions": [{ "type": "human" }],
            });
            if let Some(options) = &options {
                comment["options"] = options.clone();
            }
            supervisor.post_comment(comment)?;
            supervisor.announce_run(&run_id, &item_id, "awaiting_input");
            return Ok(());
        }

        let result = text(&outcome, "result").to_owned();
        // A check answering `waiting` on a step that runs once (EO-505).
        if result == WAITING_RESULT && checked.is_none() && !moved {
            let step_name = step
                .as_ref()
                .map_or("this step", |step| text(step, "name"))
                .to_owned();
            let subject = if builtin {
                format!("\"{action}\"")
            } else {
                format!("The module on \"{step_name}\"")
            };
            let reason = format!(
                "{subject} answered \"{WAITING_RESULT}\", but \"{step_name}\" runs once, so nothing would ask it again."
            );
            supervisor.update_run(
                &run_id,
                json!({
                    "status": "awaiting_input",
                    "result": { "raw": outcome, "parsed": { "result": WAITING_RESULT } },
                    "error": reason,
                    "endedAt": supervisor.now(),
                }),
            )?;
            supervisor.post_comment(json!({
                "itemId": item_id,
                "runId": run_id,
                "author": { "type": "engine" },
                "kind": "escalation",
                "parseBodyMentions": false,
                "body": format!(
                    "{subject} answered \"{WAITING_RESULT}\": it checks on something until it has a result, and \"{step_name}\" runs it once, so nothing will ask it again. \
                     \"{step_name}\" needs keep checking turned on.\n\n\
                     Turning it on in the pipeline's settings reaches items that enter this pipeline afterwards, not this one: it finishes on the version it entered on, where \"{step_name}\" runs once. \
                     For this one, reply here to check once more — it carries on if what it waits on has happened, and stops here again if not — or move it on by hand."
                ),
                "mentions": [{ "type": "human" }],
            }))?;
            supervisor.announce_run(&run_id, &item_id, "awaiting_input");
            return Ok(());
        }

        // G-02 on this path as well (EO-297, invariant 5).
        let ran_where = supervisor.get_run(&run_id)?.unwrap_or_else(|| run.clone());
        let checked_run =
            json!({ "id": run_id, "cwd": ran_where.get("cwd").cloned().unwrap_or(Value::Null) });
        let checks = supervisor
            .check_workspace(
                &checked_run,
                &current,
                &action,
                &json!({ "result": result }),
                "succeeded",
                &Value::Null,
            )
            .await?;
        let checks = checks.as_array().cloned().unwrap_or_default();
        let verification = super::completion::evidence_of(&checks);
        if let Some(blocked) = checks.iter().find(|check| {
            check.get("blocks").and_then(Value::as_bool) == Some(true)
                && check.get("passed").and_then(Value::as_bool) != Some(true)
        }) {
            let subject = supervisor.run_subject(&ran_where)?;
            let described: Vec<String> = checks
                .iter()
                .map(|check| {
                    format!(
                        "- {}: {}",
                        if check["passed"] == true {
                            "Passed"
                        } else {
                            "Failed"
                        },
                        text(check, "describes")
                    )
                })
                .collect();
            let account = format!(
                "{subject} finished, but {}'s workspace could not confirm what it did.\n\n{}{}",
                text(&current, "key"),
                described.join("\n"),
                opt_text(blocked, "comment")
                    .map_or_else(String::new, |comment| format!("\n\n{comment}"))
            );
            // `verificationRoute`: a blocking check is a verifier's, so the kind verifies here.
            let failed_to = match (&step, moved) {
                (Some(step), false) => {
                    let destination =
                        supervisor.route_on_result(&current, step, VERIFICATION_FAILED_RESULT)?;
                    if destination.is_null() || destination.get("stepId") == step.get("id") {
                        Value::Null
                    } else {
                        destination
                    }
                }
                _ => Value::Null,
            };
            let mut failed = json!({
                "status": "failed",
                "result": { "raw": outcome, "parsed": { "result": VERIFICATION_FAILED_RESULT } },
                "checks": super::completion::kept_checks(&checks),
                "error": blocked["describes"],
                "endedAt": supervisor.now(),
            });
            if let Some(verification) = &verification {
                failed["verification"] = verification.clone();
            }
            if !failed_to.is_null() {
                let answers = supervisor.answers();
                let refused = match super::route_result::hand_off_refusal(
                    Deps::new(&supervisor.store, &answers),
                    &current,
                    &failed_to,
                )? {
                    Some(refused) => Some(refused),
                    None => {
                        supervisor
                            .hand_off_module_refusal(&current, &failed_to)
                            .await?
                    }
                };
                if let Some(refused) = refused {
                    let mut parked = failed.clone();
                    parked["status"] = json!("awaiting_input");
                    parked["error"] = json!(refused);
                    supervisor.update_run(&run_id, parked)?;
                    supervisor.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "kind": "note", "body": account }))?;
                    supervisor.announce_run(&run_id, &item_id, "awaiting_input");
                    return Ok(());
                }
                supervisor.update_run(&run_id, failed)?;
                supervisor.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "kind": "note", "body": account }))?;
                supervisor.record.apply_transition(&supervisor.store, &json!({
                    "itemId": item_id,
                    "toStepId": failed_to["stepId"],
                    "toPipelineId": failed_to["pipelineId"],
                    "actor": "engine",
                    "runId": run_id,
                    "reason": if checked.is_some() { WATCH_VERIFICATION_FAILED_REASON } else { "verification failed" },
                    "resultKey": failed_to.get("resultKey").cloned().unwrap_or(Value::Null),
                }))?;
                supervisor
                    .settle_item(&current, text(&failed_to, "stepId"))
                    .await?;
                supervisor.announce_run(&run_id, &item_id, "failed");
                return Ok(());
            }
            if moved {
                supervisor.update_run(&run_id, failed)?;
                supervisor.post_comment(json!({
                    "itemId": item_id,
                    "runId": run_id,
                    "author": { "type": "engine" },
                    "kind": "escalation",
                    "body": format!("{account}\n\nThis ticket had moved on by the time that was checked, so nothing was routed and it has been left where it is."),
                    "mentions": [{ "type": "human" }],
                }))?;
                supervisor.announce_run(&run_id, &item_id, "failed");
                return Ok(());
            }
            failed["status"] = json!("awaiting_input");
            supervisor.update_run(&run_id, failed)?;
            supervisor.post_comment(json!({
                "itemId": item_id,
                "runId": run_id,
                "author": { "type": "engine" },
                "kind": "escalation",
                "body": format!("{account}\n\nNothing in this pipeline routes a failed check, so this is waiting for you."),
                "mentions": [{ "type": "human" }],
            }))?;
            supervisor.announce_run(&run_id, &item_id, "awaiting_input");
            return Ok(());
        }

        let mut succeeded = json!({
            "status": "succeeded",
            "result": { "raw": outcome, "parsed": { "result": result } },
            "checks": super::completion::kept_checks(&checks),
            "endedAt": supervisor.now(),
        });
        if let Some(verification) = &verification {
            succeeded["verification"] = verification.clone();
        }
        supervisor.update_run(&run_id, succeeded)?;
        supervisor.post_check_notes(&current, &checks, false)?;
        // What it produced (EO-298): a module speaks as a module, a builtin as EO.
        let ran_where = supervisor.get_run(&run_id)?.unwrap_or_else(|| run.clone());
        supervisor
            .post_artifacts(
                &json!({ "id": run_id, "cwd": ran_where.get("cwd").cloned().unwrap_or(Value::Null) }),
                &current,
                &json!({ "id": null, "author": if builtin { json!({ "type": "engine" }) } else { json!({ "type": "module" }) } }),
                &action,
                &json!({ "result": result }),
            )
            .await?;

        if moved {
            supervisor.update_run(&run_id, json!({
                "status": "succeeded",
                "result": { "raw": outcome, "parsed": { "result": result } },
                "error": "Finished after this ticket was moved to another step, so it was left where it is.",
                "endedAt": supervisor.now(),
            }))?;
            let subject = supervisor.run_subject(&ran_where)?;
            supervisor.post_comment(json!({
                "itemId": item_id,
                "runId": run_id,
                "author": { "type": "engine" },
                "kind": "note",
                "body": format!("{subject} finished with \"{result}\" after you moved this ticket, so it has been left where it is rather than routed from the step it started on."),
            }))?;
            supervisor.announce_run(&run_id, &item_id, "succeeded");
            return Ok(());
        }

        let next = match &step {
            Some(step) => {
                supervisor
                    .next_state_for(
                        step,
                        &json!({ "result": result }),
                        &action,
                        &current,
                        &Value::Null,
                    )
                    .await?
            }
            None => Value::Null,
        };
        if let Some(park) = next.get("park") {
            supervisor.update_run(
                &run_id,
                json!({ "status": "awaiting_input", "error": park, "endedAt": supervisor.now() }),
            )?;
            supervisor.announce_run(&run_id, &item_id, "awaiting_input");
            return Ok(());
        }
        if next.is_null() || next.get("stepId").is_none() {
            let subject = supervisor.run_subject(&ran_where)?;
            let step_name = step.as_ref().map_or("this step", |step| text(step, "name"));
            supervisor.update_run(&run_id, json!({
                "status": "awaiting_input",
                "error": format!("{subject} reported \"{result}\", which has no route out of \"{step_name}\"."),
                "endedAt": supervisor.now(),
            }))?;
            supervisor.announce_run(&run_id, &item_id, "awaiting_input");
            return Ok(());
        }
        if let Some(refused) = supervisor.hand_off_module_refusal(&current, &next).await? {
            supervisor.update_run(&run_id, json!({ "status": "awaiting_input", "error": refused, "endedAt": supervisor.now() }))?;
            supervisor.announce_run(&run_id, &item_id, "awaiting_input");
            return Ok(());
        }
        supervisor.record.apply_transition(&supervisor.store, &json!({
            "itemId": item_id,
            "toStepId": next["stepId"],
            "toPipelineId": next["pipelineId"],
            "actor": "engine",
            "runId": run_id,
            "reason": if checked.is_some() { WATCH_ROUTED_REASON } else { "built-in step finished" },
            "resultKey": next.get("resultKey").cloned().unwrap_or(Value::Null),
        }))?;
        supervisor.settle_item(&item, text(&next, "stepId")).await?;
        supervisor.announce_run(&run_id, &item_id, "succeeded");
        Ok(())
    }

    /// `runWatchCheck(item, action, step, runner, builtin, resuming)` (EO-456): the result for the
    /// ordinary path to route, or `None` when there is nothing left to do here.
    #[allow(clippy::too_many_arguments)]
    async fn run_watch_check(
        &self,
        supervisor: &Rc<Supervisor>,
        item: &Value,
        action: &str,
        step: &Value,
        runner: Option<&Runner>,
        builtin: bool,
        resuming: bool,
    ) -> Outcome<Option<Checked>> {
        if !supervisor.current_watch_hold().is_null() {
            return Ok(None);
        }
        let watch = step["watch"].clone();
        let step_id = text(step, "id").to_owned();
        let step_name = text(step, "name").to_owned();
        let item_id = text(item, "id").to_owned();
        let started = supervisor.now();
        let arrival = {
            let answers = supervisor.answers();
            super::watches::watch_arrival(Deps::new(&supervisor.store, &answers), item)?
        };
        let found = {
            let answers = supervisor.answers();
            super::watches::current_watch(Deps::new(&supervisor.store, &answers), item, &step_id)?
        };
        let row = match found {
            None => supervisor.start_item_watch(&item_id, &step_id, &arrival, started)?,
            Some(row) if resuming => supervisor
                .update_item_watch(
                    text(&row, "id"),
                    json!({ "startedAt": started, "nextCheckAt": started, "consecutiveFailures": 0, "lastError": null }),
                )?
                .unwrap_or(row),
            Some(row) => row,
        };
        let row_id = text(&row, "id").to_owned();
        let row_started = row["startedAt"].as_f64().unwrap_or(0.0);
        let checks_so_far = row["checks"].as_u64().unwrap_or(0);
        let posted: Vec<String> = row["postedNewsIds"]
            .as_array()
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        if watch_rs::port::watch_has_given_up(watch.clone(), row_started, started as f64)
            .map_err(Thrown)?
        {
            let watched = core_watch_rs::port::watch_duration_words(started as f64 - row_started)
                .map_err(Thrown)?;
            let give_up =
                core_watch_rs::port::watch_give_up_words(watch.clone()).map_err(Thrown)?;
            let last = match row["lastCheckedAt"].as_f64() {
                Some(at) => format!(", the last at {}", super::route_limits::locale_string(at)),
                None => String::new(),
            };
            let owner = {
                let answers = supervisor.answers();
                super::watches::owner_mention(Deps::new(&supervisor.store, &answers), item)?
            };
            supervisor.park_watch(
                item,
                action,
                step,
                &format!("gave up after watching for {watched}"),
                &format!(
                    "\"{step_name}\" has stopped checking: it watched for {watched}, and it {give_up}. {checks_so_far} check{} ran{last}, and none had a result.\n\nReply here to keep watching from now, or move this ticket on yourself.",
                    if checks_so_far == 1 { "" } else { "s" }
                ),
                json!([owner]),
                None,
            )?;
            return Ok(None);
        }
        if row["nextCheckAt"].as_f64().unwrap_or(0.0) > started as f64 {
            return Ok(None);
        }
        let cap = supervisor.read_guards()?["watchRoundTripsPerItem"]
            .as_u64()
            .unwrap_or(0);
        let trips = {
            let answers = supervisor.answers();
            super::watches::watch_round_trips(Deps::new(&supervisor.store, &answers), &item_id)?
        } as u64;
        if trips >= cap {
            supervisor.park_watch(
                item,
                action,
                step,
                &format!("watch round trips: {trips} of {cap}"),
                &format!(
                    "Stopped before \"{step_name}\" checked again: steps that keep checking have sent this ticket to another step {trips} time{} since anybody commented on it, and the limit is {cap}. \
                     It keeps coming back for the same reason, so it is waiting for you.\n\nSay something here and it carries on watching, or move it.",
                    if trips == 1 { "" } else { "s" }
                ),
                json!([{ "type": "human" }]),
                None,
            )?;
            return Ok(None);
        }
        let interval = watch_rs::port::watch_interval_ms(watch.clone()).map_err(Thrown)?;
        supervisor
            .update_item_watch(&row_id, json!({ "nextCheckAt": started as f64 + interval }))?;

        let run_id = uuid::Uuid::now_v7().to_string();
        let place = supervisor.dispatch_place(item, Some(&step_id), action)?;
        let cwd: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let made: Rc<Cell<bool>> = Rc::new(Cell::new(false));
        let lines: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let mut row_input = Map::new();
        row_input.insert("id".into(), json!(run_id));
        row_input.insert("itemId".into(), json!(item_id));
        row_input.insert("agentId".into(), Value::Null);
        row_input.insert("action".into(), json!(action));
        row_input.insert("stepId".into(), json!(step_id));
        if let Some(place) = &place {
            row_input.insert("dispatchedIn".into(), place.clone());
        }
        row_input.insert("status".into(), json!("running"));
        row_input.insert(
            "provider".into(),
            json!(if builtin { "builtin" } else { "module" }),
        );
        let ensure: Rc<dyn Fn() -> Outcome<()>> = {
            let (supervisor, made, cwd, row_input) = (
                Rc::downgrade(supervisor),
                Rc::clone(&made),
                Rc::clone(&cwd),
                row_input.clone(),
            );
            let (run_id, item_id) = (run_id.clone(), item_id.clone());
            Rc::new(move || {
                if made.get() {
                    return Ok(());
                }
                let Some(supervisor) = supervisor.upgrade() else {
                    return Ok(());
                };
                let mut input = row_input.clone();
                if let Some(cwd) = cwd.borrow().as_ref() {
                    input.insert("cwd".into(), json!(cwd));
                }
                runs::create_run(&supervisor.store, &Value::Object(input))?;
                supervisor.update_run(&run_id, json!({ "startedAt": started }))?;
                made.set(true);
                supervisor.announce_run(&run_id, &item_id, "running");
                Ok(())
            })
        };
        let adopt: Rc<dyn Fn()> = {
            let (supervisor, made) = (Rc::downgrade(supervisor), Rc::clone(&made));
            let (run_id, item_id) = (run_id.clone(), item_id.clone());
            Rc::new(move || {
                if made.replace(true) {
                    return;
                }
                if let Some(supervisor) = supervisor.upgrade() {
                    supervisor.announce_run(&run_id, &item_id, "running");
                }
            })
        };
        let mut ensure_row = Value::Object(row_input.clone());
        ensure_row["startedAt"] = json!(started);

        let controller = AbortController::new();
        supervisor.state.borrow_mut().active.push((
            run_id.clone(),
            Active {
                controller: controller.clone(),
                stream: None,
                restart_intent: Value::Null,
                buffer: None,
            },
        ));
        self.checks.mark(&item_id, true);
        supervisor.announcers.announce_item(&item_id);
        let mut outcome = match runner {
            Some(runner) => {
                let lines_to = Rc::clone(&lines);
                let (recorded, recorded_made, recorded_cwd, recorded_run) = (
                    Rc::downgrade(supervisor),
                    Rc::clone(&made),
                    Rc::clone(&cwd),
                    run_id.clone(),
                );
                let context = RunnerContext {
                    item: item.clone(),
                    action: action.to_owned(),
                    run_id: run_id.clone(),
                    inputs: Some(step["inputs"].clone()),
                    report: Rc::new(move |line: &str| lines_to.borrow_mut().push(line.to_owned())),
                    signal: controller.signal(),
                    ensure_run: Some(Rc::clone(&ensure)),
                    ensure_row: Some(ensure_row),
                    adopt_run: Some(Rc::clone(&adopt)),
                    on_prepared: Rc::new(move |prepared: &str| {
                        *recorded_cwd.borrow_mut() = Some(prepared.to_owned());
                        if recorded_made.get()
                            && let Some(supervisor) = recorded.upgrade()
                            && let Err(error) =
                                supervisor.update_run(&recorded_run, json!({ "cwd": prepared }))
                        {
                            supervisor.warn("a check's directory could not be recorded", &error);
                        }
                    }),
                };
                self.invoke(supervisor, runner, &context).await
            }
            None => Self::no_runner(action, builtin),
        };
        supervisor
            .state
            .borrow_mut()
            .active
            .retain(|(id, _)| *id != run_id);
        self.checks.mark(&item_id, false);
        supervisor.announcers.announce_item(&item_id);

        let out_of_memory = match runner {
            Some(_) => supervisor.module_ran_out_of_memory(&outcome, &run_id).await,
            None => None,
        };
        if let Some(report) = &out_of_memory {
            outcome = json!({ "ok": false, "reason": supervisor.out_of_memory_reason(report, None, action)? });
        }
        let ended = supervisor.now();
        if supervisor.take_forced_cancellation(&run_id) {
            return Ok(None);
        }
        let reason = text(&outcome, "reason").to_owned();
        let current = supervisor.get_item(&item_id)?;
        if current
            .as_ref()
            .is_none_or(|current| current.get("stepId") != item.get("stepId"))
        {
            if out_of_memory.is_some() && outcome["ok"] != true {
                ensure()?;
                supervisor.update_run(
                    &run_id,
                    json!({ "status": "failed", "error": reason, "endedAt": ended }),
                )?;
                supervisor.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "kind": "escalation", "mentions": [{ "type": "human" }], "parseBodyMentions": false, "body": reason }))?;
                supervisor.announce_run(&run_id, &item_id, "failed");
                return Ok(None);
            }
            if made.get() {
                supervisor.update_run(&run_id, json!({ "status": "succeeded", "error": "Finished after this ticket was moved to another step, so it was left where it is.", "endedAt": ended }))?;
                supervisor.announce_run(&run_id, &item_id, "succeeded");
            }
            return Ok(None);
        }

        let record_lines = |detail: &str| -> Outcome<()> {
            let mut buffer = RunEventBuffer::new(&json!({}));
            for line in lines.borrow().iter() {
                buffer.append(
                    &supervisor.store,
                    &run_id,
                    &json!("output"),
                    &json!({ "type": "output", "text": line }),
                )?;
            }
            if !detail.is_empty() {
                buffer.append(
                    &supervisor.store,
                    &run_id,
                    &json!("output"),
                    &json!({ "type": "output", "text": detail }),
                )?;
            }
            if outcome["ok"] != true {
                buffer.append(
                    &supervisor.store,
                    &run_id,
                    &json!("error"),
                    &json!({ "type": "error", "message": reason }),
                )?;
            }
            buffer.dispose(&supervisor.store)?;
            supervisor
                .store
                .push("runs:progress", json!({ "runId": run_id }));
            Ok(())
        };
        let detail_of = |outcome: &Value| -> String {
            if outcome["ok"] == true {
                text(outcome, "detail").to_owned()
            } else {
                String::new()
            }
        };

        if out_of_memory.is_some() && outcome["ok"] != true {
            ensure()?;
            record_lines(&detail_of(&outcome))?;
            supervisor.update_item_watch(
                &row_id,
                json!({ "lastCheckedAt": ended, "checks": checks_so_far + 1, "lastError": reason }),
            )?;
            supervisor.update_run(
                &run_id,
                json!({ "status": "failed", "error": reason, "endedAt": ended }),
            )?;
            supervisor.announce_run(&run_id, &item_id, "failed");
            supervisor.park_watch(
                item,
                action,
                step,
                &reason,
                &format!("\"{step_name}\" has stopped checking.\n\n{reason}"),
                json!([{ "type": "human" }]),
                None,
            )?;
            return Ok(None);
        }

        if outcome["ok"] != true {
            let failures = row["consecutiveFailures"].as_u64().unwrap_or(0) + 1;
            ensure()?;
            record_lines(&detail_of(&outcome))?;
            let delay = watch_rs::port::watch_retry_delay_ms(failures as f64).map_err(Thrown)?;
            supervisor.update_item_watch(
                &row_id,
                json!({
                    "lastCheckedAt": ended,
                    "checks": checks_so_far + 1,
                    "consecutiveFailures": failures,
                    "lastError": reason,
                    "nextCheckAt": ended as f64 + delay.as_f64().unwrap_or(0.0),
                }),
            )?;
            if watch_rs::port::watch_failures_exhausted(failures as f64).map_err(Thrown)? {
                let failed_run = supervisor.get_run(&run_id)?;
                supervisor.park_watch(
                    item,
                    action,
                    step,
                    &reason,
                    &format!(
                        "\"{step_name}\" has stopped checking: its check failed {failures} times in a row, and after {WATCH_FAILURE_LIMIT} EO stops retrying and asks. The last error was:\n\n{reason}\n\nReply here once it should try again."
                    ),
                    json!([{ "type": "human" }]),
                    failed_run.as_ref(),
                )?;
                return Ok(None);
            }
            supervisor.update_run(
                &run_id,
                json!({ "status": "failed", "error": reason, "endedAt": ended }),
            )?;
            supervisor.announce_run(&run_id, &item_id, "failed");
            return Ok(None);
        }

        let result = text(&outcome, "result").to_owned();
        let news = outcome.get("news").cloned().unwrap_or_else(|| json!([]));
        let fresh = watch_rs::port::unseen_news(news, posted.clone()).map_err(Thrown)?;
        let fresh_ids: Vec<Value> = fresh
            .as_array()
            .map(|entries| entries.iter().map(|entry| entry["id"].clone()).collect())
            .unwrap_or_default();
        let mut all_posted: Vec<Value> = posted.iter().map(|id| json!(id)).collect();
        all_posted.extend(fresh_ids.iter().cloned());
        let author = if builtin {
            json!({ "type": "engine" })
        } else {
            json!({ "type": "module" })
        };
        if result == WAITING_RESULT {
            supervisor.update_item_watch(
                &row_id,
                json!({
                    "lastCheckedAt": ended,
                    "checks": checks_so_far + 1,
                    "consecutiveFailures": 0,
                    "lastError": null,
                    "nextCheckAt": ended as f64 + interval,
                    "postedNewsIds": all_posted,
                }),
            )?;
            if fresh_ids.is_empty() && !made.get() && !resuming {
                let leased_at = supervisor
                    .slots
                    .lease_granted_at(&item_id)
                    .unwrap_or(ended as f64);
                let mut quiet = json!({
                    "itemId": item_id,
                    "stepId": step_id,
                    "action": action,
                    "provider": if builtin { "builtin" } else { "module" },
                    "stay": arrival,
                    "detail": detail_of(&outcome),
                    "at": ended,
                    "leasedAt": leased_at,
                });
                if let Some(place) = &place {
                    quiet["dispatchedIn"] = place.clone();
                }
                let quiet = {
                    let answers = supervisor.answers();
                    super::watches::record_quiet_check(
                        Deps::new(&supervisor.store, &answers),
                        &quiet,
                    )?
                };
                let quiet_run = text(&quiet["run"], "id").to_owned();
                if quiet["created"] == true {
                    supervisor
                        .announcers
                        .announce_run(&quiet_run, &item_id, "succeeded");
                }
                supervisor
                    .store
                    .push("runs:progress", json!({ "runId": quiet_run }));
                supervisor.announcers.announce_item(&item_id);
                return Ok(None);
            }
            ensure()?;
            let detail = detail_of(&outcome);
            record_lines(&if fresh_ids.is_empty() {
                super::watches::waiting_line(&detail)
            } else {
                detail
            })?;
            supervisor.update_run(&run_id, json!({ "status": "succeeded", "result": { "raw": outcome, "parsed": { "result": WAITING_RESULT } }, "endedAt": ended }))?;
            if !fresh_ids.is_empty() {
                let body = watch_rs::port::render_watch_news(step_name.clone(), fresh, None)
                    .map_err(Thrown)?;
                supervisor.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": author, "kind": "note", "parseBodyMentions": false, "body": body }))?;
            }
            supervisor.announce_run(&run_id, &item_id, "succeeded");
            return Ok(None);
        }

        let mut steady = json!({
            "lastCheckedAt": ended,
            "checks": checks_so_far + 1,
            "consecutiveFailures": 0,
            "lastError": null,
            "nextCheckAt": ended as f64 + interval,
        });
        if !fresh_ids.is_empty() {
            steady["postedNewsIds"] = json!(all_posted);
        }
        supervisor.update_item_watch(&row_id, steady)?;
        ensure()?;
        if !fresh_ids.is_empty() {
            let body = watch_rs::port::render_watch_news(step_name.clone(), fresh, Some(result))
                .map_err(Thrown)?;
            supervisor.post_comment(json!({ "itemId": item_id, "runId": run_id, "author": author, "kind": "note", "parseBodyMentions": false, "body": body }))?;
        }
        let run = supervisor
            .get_run(&run_id)?
            .unwrap_or_else(|| json!({ "id": run_id }));
        let lines = lines.borrow().clone();
        Ok(Some(Checked {
            run,
            outcome,
            lines,
        }))
    }
}

/// A builtin or module run's transcript: one buffer for the whole run, pushed at most once a
/// throttle, flushed before each push (`report`, `closeTranscript`).
pub(crate) struct Transcript {
    supervisor: Weak<Supervisor>,
    run_id: String,
    pub buffer: Rc<RefCell<RunEventBuffer>>,
    closed: Cell<bool>,
    scheduled: Cell<u64>,
}

impl Transcript {
    fn open(supervisor: &Rc<Supervisor>, run_id: &str) -> Rc<Self> {
        Rc::new(Self {
            supervisor: Rc::downgrade(supervisor),
            run_id: run_id.to_owned(),
            buffer: Rc::new(RefCell::new(RunEventBuffer::new(&json!({})))),
            closed: Cell::new(false),
            scheduled: Cell::new(0),
        })
    }

    fn append(&self, kind: &str, payload: Value) {
        let Some(supervisor) = self.supervisor.upgrade() else {
            return;
        };
        if let Err(error) =
            self.buffer
                .borrow_mut()
                .append(&supervisor.store, &self.run_id, &json!(kind), &payload)
        {
            supervisor.warn("a run's transcript could not be written", &error);
        }
    }

    fn push(&self) {
        let Some(supervisor) = self.supervisor.upgrade() else {
            return;
        };
        if let Err(error) = self.buffer.borrow_mut().flush(&supervisor.store) {
            supervisor.warn("a run's transcript could not be written", &error);
        }
        supervisor
            .store
            .push("runs:progress", json!({ "runId": self.run_id }));
    }

    /// `report(text)`: one `output` event, pushed within the throttle.
    fn report(self: &Rc<Self>, text: &str) {
        self.append("output", json!({ "type": "output", "text": text }));
        if self.closed.get() {
            self.push();
            return;
        }
        if self.scheduled.get() != 0 {
            return;
        }
        let Some(supervisor) = self.supervisor.upgrade() else {
            return;
        };
        let generation = self.scheduled.get().wrapping_add(1).max(1);
        self.scheduled.set(generation);
        let me = Rc::clone(self);
        let timers = Arc::clone(&supervisor.timers);
        let throttle = supervisor.options.push_throttle_ms.max(0) as u64;
        tokio::task::spawn_local(async move {
            timers.sleep(throttle).await;
            if me.scheduled.get() != generation || me.closed.get() {
                return;
            }
            me.scheduled.set(0);
            me.push();
        });
    }

    /// `closeTranscript()`: the last flush, and the push that says so.
    fn close(&self) {
        self.closed.set(true);
        self.scheduled.set(0);
        self.push();
    }
}

impl Supervisor {
    /// The [`Builtins`] seam's answers, by name.
    pub(crate) fn answers(&self) -> super::run_supervisor::Answers<'_> {
        super::run_supervisor::Answers { supervisor: self }
    }

    /// `currentWatchHold()` (EO-457): `null` while no watch holds the board.
    pub(crate) fn current_watch_hold(&self) -> Value {
        // Online unless the shell said otherwise: the core has no network monitor of its own
        // (S8), and hears the shell's where no backend does (`core.supervisor.online`, L1b).
        let online = !self.state.borrow().offline;
        let wake = self.seams.guards.last_wake_at().map(|at| at as f64);
        super::watches::watch_hold(online, wake, self.now() as f64)
    }

    /// `stepToWatch(item, stepId)`: the step this run is a check of, where that step keeps
    /// checking and the item is standing on it.
    pub(crate) fn step_to_watch(
        &self,
        item: &Value,
        step_id: Option<&str>,
    ) -> Outcome<Option<Value>> {
        if step_id.is_some_and(|step| Some(step) != opt_text(item, "stepId")) {
            return Ok(None);
        }
        let Some(step) = self.step_for_item(item)? else {
            return Ok(None);
        };
        if step.get("watch").is_none_or(Value::is_null) {
            return Ok(None);
        }
        if !matches!(text(&step, "type"), "builtin" | "module") {
            return Ok(None);
        }
        Ok(Some(step))
    }

    /// `parkWatch(item, action, step, reason, body, mentions, existing)` (EO-456).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn park_watch(
        &self,
        item: &Value,
        action: &str,
        step: &Value,
        reason: &str,
        body: &str,
        mentions: Value,
        existing: Option<&Value>,
    ) -> Outcome<()> {
        let at = self.now();
        let item_id = text(item, "id");
        let run = match existing {
            Some(run) => run.clone(),
            None => {
                let builtin = self.is_builtin_action_cached(action);
                runs::create_run(
                    &self.store,
                    &json!({
                        "itemId": item_id,
                        "agentId": null,
                        "action": action,
                        "stepId": step["id"],
                        "status": "awaiting_input",
                        "provider": if builtin { "builtin" } else { "module" },
                    }),
                )?
            }
        };
        let run_id = text(&run, "id").to_owned();
        let mut patch = json!({ "status": "awaiting_input", "endedAt": at, "error": reason });
        if existing.is_none() {
            patch["startedAt"] = json!(at);
        }
        self.update_run(&run_id, patch)?;
        self.post_comment(json!({
            "itemId": item_id,
            "runId": run_id,
            "author": { "type": "engine" },
            "kind": "escalation",
            "mentions": mentions,
            "parseBodyMentions": false,
            "body": body,
        }))?;
        self.announce_run(&run_id, item_id, "awaiting_input");
        Ok(())
    }

    /// Whether an action names a function rather than a module: a module's action is its id,
    /// a UUID, and a function's a fixed name (KAN-105).
    fn is_builtin_action_cached(&self, action: &str) -> bool {
        uuid::Uuid::parse_str(action).is_err()
    }

    /// `startItemWatch(db, { itemId, stepId, initiationId, startedAt })`: the row reset where the
    /// item comes back to a step it was watched on, and told to the record.
    pub(crate) fn start_item_watch(
        &self,
        item_id: &str,
        step_id: &str,
        initiation: &Value,
        started_at: i64,
    ) -> Outcome<Value> {
        let id = uuid::Uuid::now_v7().to_string();
        let now = self.now();
        let watch = self.store.write(|connection| {
            connection.execute(
                "INSERT INTO item_watches (id, item_id, step_id, initiation_id, started_at, last_checked_at, next_check_at, checks, consecutive_failures, last_error, posted_news_ids, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?5, 0, 0, NULL, '[]', ?6) \
                 ON CONFLICT (item_id, step_id) DO UPDATE SET initiation_id = excluded.initiation_id, started_at = excluded.started_at, \
                 last_checked_at = NULL, next_check_at = excluded.next_check_at, checks = 0, consecutive_failures = 0, last_error = NULL, \
                 posted_news_ids = '[]', updated_at = excluded.updated_at",
                rusqlite::params![id, item_id, step_id, initiation.as_str(), started_at, now],
            )?;
            Ok(())
        });
        watch?;
        let watch = self.item_watch(item_id, step_id)?.unwrap_or(Value::Null);
        self.seams.record.watch_written(&watch);
        Ok(watch)
    }

    /// `updateItemWatch(db, id, patch)`: changed, stamped and told to the record.
    pub(crate) fn update_item_watch(&self, id: &str, patch: Value) -> Outcome<Option<Value>> {
        let columns = [
            ("lastCheckedAt", "last_checked_at"),
            ("nextCheckAt", "next_check_at"),
            ("checks", "checks"),
            ("consecutiveFailures", "consecutive_failures"),
            ("lastError", "last_error"),
            ("postedNewsIds", "posted_news_ids"),
            ("startedAt", "started_at"),
        ];
        let mut sets = Vec::new();
        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        for (field, column) in columns {
            let Some(value) = patch.get(field) else {
                continue;
            };
            sets.push(format!("{column} = ?{}", values.len() + 1));
            values.push(match value {
                Value::Null => rusqlite::types::Value::Null,
                Value::Number(number) => match number.as_i64() {
                    Some(whole) => rusqlite::types::Value::Integer(whole),
                    None => rusqlite::types::Value::Real(number.as_f64().unwrap_or(0.0)),
                },
                Value::String(text) => rusqlite::types::Value::Text(text.clone()),
                other => rusqlite::types::Value::Text(other.to_string()),
            });
        }
        sets.push(format!("updated_at = ?{}", values.len() + 1));
        values.push(rusqlite::types::Value::Integer(self.now()));
        values.push(rusqlite::types::Value::Text(id.to_owned()));
        let sql = format!(
            "UPDATE item_watches SET {} WHERE item_watches.id = ?{}",
            sets.join(", "),
            values.len()
        );
        let found: Option<(String, String)> = self.store.write(|connection| {
            connection.execute(&sql, rusqlite::params_from_iter(values.iter()))?;
            use rusqlite::OptionalExtension;
            connection
                .query_row(
                    "SELECT item_id, step_id FROM item_watches WHERE item_watches.id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
        })?;
        let Some((item_id, step_id)) = found else {
            return Ok(None);
        };
        let watch = self.item_watch(&item_id, &step_id)?;
        if let Some(watch) = &watch {
            self.seams.record.watch_written(watch);
        }
        Ok(watch)
    }

    /// `getItemWatch(db, itemId, stepId)`.
    fn item_watch(&self, item_id: &str, step_id: &str) -> Outcome<Option<Value>> {
        let found = self.ask("getItemWatch", vec![json!(item_id), json!(step_id)])?;
        Ok((!found.is_null()).then_some(found))
    }

    /// `runMockedStep(item, agent, action, stepId, stillEligible, answering)` (EO-584): what the
    /// trial plan names for this item reported in place of the step's work, and routed.
    pub(crate) async fn run_mocked_step(
        &self,
        item: &Value,
        agent: Option<&Value>,
        action: &str,
        step_id: Option<&str>,
        answering: Option<&Value>,
    ) -> Outcome<bool> {
        let step_of = json!(step_id.or_else(|| opt_text(item, "stepId")));
        let mode = {
            let answers = self.answers();
            crate::core::trials::step_modes::trial_step_mode(
                Deps::new(&self.store, &answers),
                item,
                Some(&step_of),
            )?
        };
        if text(&mode, "mode") != "mocked" {
            return Ok(false);
        }
        let item_id = text(item, "id").to_owned();
        let current = self.get_item(&item_id)?.unwrap_or_else(|| item.clone());
        let step = if current.get("stepId") == mode.get("stepId") {
            self.step_for_item(&current)?
        } else {
            None
        };
        let Some(step) = step else {
            return Ok(true);
        };
        let step_name = text(&step, "name").to_owned();
        let initiation = self.workflow_initiation_id(&current, action)?;
        let agent_id = agent.map_or(Value::Null, |agent| agent["id"].clone());
        let hold = |reason: &str| -> Outcome<()> {
            let attempt = self.count_attempts(&item_id, &initiation)? + 1;
            let held = runs::create_run(
                &self.store,
                &json!({ "itemId": item_id, "agentId": agent_id, "action": action, "status": "awaiting_input", "initiationId": initiation, "attempt": attempt }),
            )?;
            let held_id = text(&held, "id").to_owned();
            self.update_run(
                &held_id,
                json!({ "startedAt": self.now(), "endedAt": self.now(), "error": reason }),
            )?;
            self.announce_run(&held_id, &item_id, "awaiting_input");
            Ok(())
        };
        let mock = &mode["mock"];
        if mock.is_null() {
            if answering.is_none() && self.already_refused(&item_id, &initiation)? {
                return Ok(true);
            }
            let attempt = self.count_attempts(&item_id, &initiation)? + 1;
            self.seams.guards.refuse_dispatch(json!({
                "item": current,
                "agent": agent.cloned().unwrap_or(Value::Null),
                "action": action,
                "reason": format!(
                    "\"{step_name}\" is mocked on this trial, and the trial plan names no result for this test item, so the step was not run and the item has not moved. Add a result for it to the plan, or plan the step as real."
                ),
                "initiationId": initiation,
                "attempt": attempt,
            }));
            return Ok(true);
        }
        let result_key = text(mock, "resultKey").to_owned();
        let body = core_trialplan_rs::port::mocked_output_body(
            step_name.clone(),
            result_key.clone(),
            text(mock, "output").to_owned(),
        )
        .map_err(Thrown)?;
        self.post_comment(json!({ "itemId": item_id, "author": { "type": "engine" }, "kind": "output", "body": body }))?;
        let steps = self.ask("listPipelineSteps", Vec::new())?;
        let steps = steps.as_array().cloned().unwrap_or_default();
        let next = {
            let answers = self.answers();
            super::route_result::route_result(
                Deps::new(&self.store, &answers),
                &step,
                &steps,
                &json!(result_key),
                &current,
            )?
        };
        if next.is_null() {
            let reason = format!(
                "\"{step_name}\" is mocked on this trial and reported \"{result_key}\", which leads nowhere from this step, so the item has not moved."
            );
            self.post_comment(json!({ "itemId": item_id, "author": { "type": "engine" }, "kind": "escalation", "body": reason, "mentions": [{ "type": "human" }] }))?;
            hold(&reason)?;
            return Ok(true);
        }
        if let Some(park) = next.get("park") {
            hold(park.as_str().unwrap_or_default())?;
            return Ok(true);
        }
        if let Some(answering) = answering {
            let ended = answering
                .get("endedAt")
                .filter(|at| !at.is_null())
                .cloned()
                .unwrap_or_else(|| json!(self.now()));
            self.update_run(
                text(answering, "id"),
                json!({ "status": "cancelled", "endedAt": ended }),
            )?;
            self.announce_run(text(answering, "id"), &item_id, "cancelled");
        }
        self.record.apply_transition(
            &self.store,
            &json!({
                "itemId": item_id,
                "toStepId": next["stepId"],
                "toPipelineId": next["pipelineId"],
                "actor": "engine",
                "reason": MOCKED_STEP_REASON,
                "resultKey": result_key,
            }),
        )?;
        self.settle_item(&current, text(&next, "stepId")).await?;
        Ok(true)
    }
}
