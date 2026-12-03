//! S5's [`Guards`] seam made real (rust/W7D.md, S9): the guards, blocks and inactivity of
//! `runSupervisor.ts` — `refuseDispatch` (`:4789`), the budgets (`checkBudgetGuard`,
//! `personDayOverspent`, a job occurrence's, the organisation's backends: [`super::budgets`]),
//! the runtime blocks from `blockRuntime` to `noteRuntimeHolds` (`:11448-11838`) with
//! `endSignedOut` and the plan limit ([`super::runtime_holds`]), and the inactivity guard
//! (`noteActivity`, `watchLiveRuns`, `noteWake`, `:11920-12029`: [`super::inactivity`]).
//!
//! What it holds is the closure's state these share: the runtime blocks and the limit blocks (in
//! the `Map`s' order, each block one object its recheck compares by identity), the plan usage
//! store whose readings lift a limit block (EO-920), and the watchdog's last pass and last wake,
//! on the core's wall clock.
//!
//! Every guard ends in a comment on the item it stopped, or, where there is no item, in a message
//! to the person who must act (invariant 8): a refusal parks the item with an escalation; a
//! blocked runtime sends one message and tells each item it holds once.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Value, json};

use super::plan_usage_store::PlanUsageStore;
use super::run_supervisor::{Supervisor, opt_text, text};
use super::runtime_holds::{LimitBlock, RuntimeBlock};
use super::seams::Guards;
use crate::core::actor::Core;
use crate::core::bus::{Announcement, Kind};
use crate::core::clock::Clock;
use crate::core::store::{Outcome, runs};

/// The watchdog's own state (`lastWatchdogPassAt`, `lastWakeAt`).
#[derive(Default)]
pub(crate) struct Watchdog {
    pub last_pass_at: Option<i64>,
    pub last_wake_at: Option<i64>,
}

/// The supervisor's guards.
pub struct SupervisorGuards {
    pub(crate) me: Weak<SupervisorGuards>,
    supervisor: RefCell<Weak<Supervisor>>,
    pub(crate) runtime_blocks: RefCell<Vec<Rc<RefCell<RuntimeBlock>>>>,
    pub(crate) limit_blocks: RefCell<Vec<Rc<RefCell<LimitBlock>>>>,
    /// `planUsage`: this process's plan usage readings (EO-896).
    pub(crate) plan_usage: PlanUsageStore,
    pub(crate) watchdog: RefCell<Watchdog>,
}

impl SupervisorGuards {
    pub fn new(clock: Arc<dyn Clock>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            supervisor: RefCell::new(Weak::new()),
            runtime_blocks: RefCell::new(Vec::new()),
            limit_blocks: RefCell::new(Vec::new()),
            plan_usage: PlanUsageStore::new(clock),
            watchdog: RefCell::new(Watchdog::default()),
        })
    }

    /// The supervisor these guard, once it is made; and what they hear: a sign-in EO completed
    /// (`onRuntimeSignedIn`, EO-795), and a reading of a held backend (`planUsage.onChange`,
    /// EO-920), which also rings `planUsage:changed` for an open rail.
    pub fn bind(self: &Rc<Self>, core: &Rc<Core>, supervisor: &Rc<Supervisor>) {
        *self.supervisor.borrow_mut() = Rc::downgrade(supervisor);
        let weak = Rc::downgrade(self);
        let _ = core
            .bus
            .subscribe(Kind::RuntimeSignedIn, move |announcement| {
                if let (Some(guards), Announcement::RuntimeSignedIn { runtime }) =
                    (weak.upgrade(), announcement)
                {
                    guards.runtime_signed_in(runtime);
                }
                Ok(())
            });
        let store = Rc::clone(&supervisor.store);
        self.plan_usage
            .push_changes(Rc::new(move |channel: &str, payload: Value| {
                store.push(channel, payload);
            }));
        let weak = Rc::downgrade(self);
        self.plan_usage
            .on_change(Rc::new(move |provider: &str, taken_at: u64| {
                if let Some(guards) = weak.upgrade() {
                    guards.usage_read(provider, taken_at);
                }
            }));
    }

    pub(crate) fn supervisor(&self) -> Option<Rc<Supervisor>> {
        self.supervisor.borrow().upgrade()
    }

    /// Runs a guard's step, saying where the TypeScript would have thrown.
    pub(crate) fn guarded(&self, what: &str, step: impl FnOnce(&Rc<Supervisor>) -> Outcome<()>) {
        if let Some(supervisor) = self.supervisor()
            && let Err(error) = step(&supervisor)
        {
            supervisor.warn(what, &error);
        }
    }
}

impl Supervisor {
    /// `refuseDispatch(item, agent, action, reason, initiationId, attempt, options)`: no run
    /// starts. A zero-work run row parks the item (`awaiting_input`), so the scheduler stops
    /// offering it, and the engine says why with an escalation that names a person (invariant 8).
    pub(crate) fn refuse_dispatch_now(&self, refusal: &Value) -> Outcome<()> {
        let item = &refusal["item"];
        let item_id = text(item, "id");
        let guard_run = runs::create_run(
            &self.store,
            &json!({
                "itemId": item_id,
                "agentId": refusal["agent"].get("id").cloned().unwrap_or(Value::Null),
                "action": refusal["action"],
                "status": "awaiting_input",
                "initiationId": refusal["initiationId"],
                "attempt": refusal["attempt"],
            }),
        )?;
        let run_id = text(&guard_run, "id").to_owned();
        let now = self.now();
        self.update_run(
            &run_id,
            json!({ "startedAt": now, "endedAt": now, "error": refusal["reason"] }),
        )?;
        let mut escalation = json!({
            "itemId": item_id,
            "runId": run_id,
            "author": { "type": "engine" },
            "kind": "escalation",
            "mentions": [{ "type": "human" }],
            "parseBodyMentions": false,
            "body": refusal["reason"],
        });
        if let Some(options) = refusal["options"].as_array().filter(|all| !all.is_empty()) {
            escalation["options"] = Value::Array(options.clone());
        }
        self.post_comment(escalation)?;
        self.announce_run(&run_id, item_id, "awaiting_input");
        Ok(())
    }

    /// What the job's budget, the organisation's backends, the item's budget and the day's, and
    /// the owner's day say of a dispatch about to start, in the TypeScript's order (EO-307, EO-328,
    /// EO-211): `{ reason, trip?, person? }`, or `None`. The system agent is held to none of the
    /// spend (EO-616); a preview spends nothing and runs on no backend (EO-313).
    pub(crate) fn over_budget_now(&self, item: &Value, agent: &Value) -> Outcome<Option<Value>> {
        let item_id = text(item, "id");
        let system = Self::is_system_agent(agent);
        let preview = item.get("previewAt").is_some_and(|at| !at.is_null());
        if !system && let Some(trip) = super::budgets::occurrence_over_budget(&self.store, item_id)?
        {
            return Ok(Some(
                json!({ "reason": super::budgets::budget_refusal(&trip), "trip": trip }),
            ));
        }
        let policy = super::budgets::read_policy(&self.store)?;
        if !preview && let Some(reason) = super::budgets::disallowed_backend(&policy, agent)? {
            return Ok(Some(json!({ "reason": reason })));
        }
        if !preview
            && !system
            && let Some(reason) = super::budgets::check_budget_guard(&self.store, item_id)?
        {
            return Ok(Some(json!({ "reason": reason })));
        }
        if let Some(budget) =
            super::budgets::person_day_overspent(&self.store, &policy, item_id, self.now())?
        {
            let reason = super::budgets::person_budget_refusal(&budget);
            return Ok(Some(json!({ "reason": reason, "person": budget })));
        }
        Ok(None)
    }

    /// What a budget refusal does before it parks the item: a job's budget pauses the job
    /// (`pauseForBudget`); a person's day is said once on the item (`parkForPersonBudget`).
    pub(crate) fn budget_refused_now(&self, item: &Value, over: &Value) -> Outcome<()> {
        if let Some(trip) = over.get("trip") {
            super::budgets::pause_for_budget(&self.store, trip, item)?;
        }
        if let Some(budget) = over.get("person") {
            super::budgets::park_for_person_budget(&self.store, text(item, "id"), budget)?;
        }
        Ok(())
    }

    /// `overPersonBudgetForItem` with `parkForPersonBudget`, as the record asks it before it
    /// offers an item: whether the owner's day is spent, said on the item once.
    pub(crate) fn person_budget_holds(&self, item_id: &str, at: i64) -> Outcome<bool> {
        let policy = super::budgets::read_policy(&self.store)?;
        match super::budgets::over_person_budget_for_item(&self.store, &policy, item_id, at)? {
            None => Ok(false),
            Some(budget) => {
                super::budgets::park_for_person_budget(&self.store, item_id, &budget)?;
                Ok(true)
            }
        }
    }
}

impl Guards for SupervisorGuards {
    fn refuse_dispatch(&self, refusal: Value) {
        self.guarded("a dispatch could not be refused", |supervisor| {
            supervisor.refuse_dispatch_now(&refusal)
        });
    }

    fn budget_stop(&self, item_id: &str) -> Option<String> {
        let supervisor = self.supervisor()?;
        super::budgets::check_budget_guard(&supervisor.store, item_id).unwrap_or_else(|error| {
            supervisor.warn("the budget could not be read", &error);
            None
        })
    }

    fn over_budget(&self, item: &Value, agent: &Value) -> Option<Value> {
        let supervisor = self.supervisor()?;
        supervisor
            .over_budget_now(item, agent)
            .unwrap_or_else(|error| {
                supervisor.warn("the budgets could not be read", &error);
                None
            })
    }

    fn budget_refused(&self, item: &Value, over: &Value) {
        self.guarded("a budget's refusal could not be said", |supervisor| {
            supervisor.budget_refused_now(item, over)
        });
    }

    fn over_person_budget(&self, item_id: &str, at: i64) -> Outcome<bool> {
        match self.supervisor() {
            Some(supervisor) => supervisor.person_budget_holds(item_id, at),
            None => Ok(false),
        }
    }

    fn signed_out(&self, signed_out: Value) {
        if signed_out.get("runId").is_some() {
            self.guarded(
                "a run stopped for a sign-in could not be ended",
                |supervisor| self.end_signed_out(supervisor, &signed_out),
            );
            return;
        }
        self.guarded("a runtime could not be blocked", |supervisor| {
            let auth = &signed_out["signedOut"];
            let (agent, item) = (&signed_out["agent"], &signed_out["item"]);
            let running_on = supervisor.runs_on(agent, item);
            self.block_runtime(supervisor, auth, &running_on, item, false)?;
            if let Some(runtime) = opt_text(auth, "runtime") {
                self.note_runtime_hold(supervisor, item, runtime)?;
            }
            Ok(())
        });
    }

    fn signed_in_here(&self, agent: &Value, item: &Value) {
        self.guarded(
            "a runtime's sign-in message could not be resolved",
            |supervisor| self.resolve_stale_sign_in(supervisor, agent, item),
        );
    }

    fn limit_reached(&self, limit: Value) {
        self.guarded(
            "a run a plan limit stopped could not be ended",
            |supervisor| self.end_limit_reached(supervisor, &limit),
        );
    }

    fn quota(&self, event: &Value) {
        self.plan_usage.record(event);
    }

    fn runtime_blocked(&self, runtime: &str) -> bool {
        self.is_runtime_blocked(runtime)
    }

    fn waits_for_runtime(&self, agent: &Value, item: &Value) -> bool {
        let Some(supervisor) = self.supervisor() else {
            return false;
        };
        self.waits_for_runtime_now(&supervisor, agent, item)
            .unwrap_or_else(|error| {
                supervisor.warn("a runtime's hold could not be noted", &error);
                false
            })
    }

    fn limit_continuation(
        &self,
        item: &Value,
        agent: &Value,
        action: &str,
        step_id: Option<&str>,
        initiation_id: Option<&str>,
    ) -> Option<Value> {
        let supervisor = self.supervisor()?;
        self.limit_continuation_now(&supervisor, item, agent, action, step_id, initiation_id)
            .unwrap_or_else(|error| {
                supervisor.warn("a run a plan limit stopped could not be weighed up", &error);
                None
            })
    }

    fn settle_blocks(&self) {
        if let Some(supervisor) = self.supervisor() {
            self.settle_runtime_blocks(&supervisor);
            if let Err(error) = self.settle_limit_blocks(&supervisor) {
                supervisor.warn("a runtime's plan limit could not be settled", &error);
            }
        }
    }

    fn blocked_runtimes(&self) -> Vec<String> {
        self.blocked_runtime_ids()
    }

    fn note_runtime_holds(&self, held: &[Value]) {
        self.guarded("a runtime's hold could not be noted", |supervisor| {
            for one in held {
                self.note_runtime_hold(supervisor, &one["item"], text(one, "runtime"))?;
            }
            Ok(())
        });
    }

    fn started(&self) {
        if let Some(supervisor) = self.supervisor() {
            self.watchdog.borrow_mut().last_pass_at = Some(supervisor.now());
        }
    }

    fn last_wake_at(&self) -> Option<i64> {
        self.watchdog.borrow().last_wake_at
    }

    fn watch_live_runs(&self) {
        if let Some(supervisor) = self.supervisor() {
            self.watch_live_runs_now(&supervisor);
        }
    }
}
