//! `supervisor/runSupervisor.ts`'s spine (rust/W7D.md, S5): `createRunSupervisor`'s closure as one
//! [`Supervisor`] on the core's actor.
//!
//! What it holds is CORE.md §1.2's state that has to move as one piece: the record it reports to
//! (`record`, [`LocalRecord`]); the one owner of concurrency ([`Slots`]: `heldLeases`,
//! `drivenRuns`, the side calls' and quiet chats' slots); the item lock; the runs in flight
//! (`activeControllers`, `activeStreams`, `activeEventBuffers`, `activeRestartIntents`,
//! `forcedCancellationRunIds`, `guardTripReasons`, `lastKnownThreadIds`, `inFlight`); the tick's
//! flags (`tickInFlight`, `rerunRequested`, the `reconciling` barrier); and `stopped`, `paused`,
//! `closing` and `shuttingDown`.
//!
//! The parts are spread over the files named for them: [`super::tick`] (the tick, the record's
//! offer, the holds it notes, reconcile's barrier), [`super::dispatch`] (from the offer to the
//! opened turn), [`super::stream`] (`processStream`) and [`super::completion`] (`runToCompletion`,
//! `driveToCompletion`, the result, the move, the cancel). What later slices own is a seam
//! ([`super::seams`]), panicking with the function's name where it is reached.
//!
//! The invariants it holds: only the store's `transitionItem` moves an item, and only through
//! [`LocalRecord::apply_transition`] (1); only a run's own [`RunEventBuffer`] writes its events,
//! append-only (3); a claim is a lease taken with the offer, so the record is the only scheduler,
//! and concurrency is [`Slots`]'s count against the guards' caps (10).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::Notify;

use super::change_announcers::ChangeAnnouncers;
use super::item_lock::ItemLock;
use super::live_drafts::LiveDrafts;
use super::seams::Seams;
use super::side_call_slots::AbortController;
use super::slots::Slots;
use crate::core::actor::{Busy, Core};
use crate::core::providers::client::HostTurn;
use crate::core::providers::engine::{ProviderCache, ProviderContext};
use crate::core::record::local_record::LocalRecord;
use crate::core::store::{Outcome, Store, Thrown, runs};
use crate::core::timers::Timers;
use crate::core::unported::{Deps, Unported};

/// `CHANGE_PUSH_WINDOW_MS`: how long a burst of item or run pushes is coalesced (EO-557).
pub const CHANGE_PUSH_WINDOW_MS: u64 = 150;
/// `DEFAULT_TICK_INTERVAL_MS`.
pub const DEFAULT_TICK_INTERVAL_MS: u64 = 5_000;
/// `DEFAULT_WATCHDOG_INTERVAL_MS`.
pub const DEFAULT_WATCHDOG_INTERVAL_MS: u64 = 30_000;
/// `DEFAULT_DEBOUNCE_MS`.
pub const DEFAULT_DEBOUNCE_MS: u64 = 200;
/// `DEFAULT_PUSH_THROTTLE_MS`.
pub const DEFAULT_PUSH_THROTTLE_MS: i64 = 200;
/// `MAX_INTERRUPTIONS_PER_INITIATION`.
pub const MAX_INTERRUPTIONS_PER_INITIATION: usize = 5;
/// `MAX_RESULT_VALIDATION_RETRIES`: one attempt plus this many corrections (A-02).
pub const MAX_RESULT_VALIDATION_RETRIES: u32 = 2;
/// `MAX_DRAIN_EVENTS` (KAN-24).
pub const MAX_DRAIN_EVENTS: u32 = 50;
/// `WIND_DOWN_EVENT`.
pub const WIND_DOWN_EVENT: &str = "wind_down";
/// `SYSTEM_ROLE`: the system agent's role, the one invariant 10 does not cap (EO-616).
pub const SYSTEM_ROLE: &str = "system";
/// `LOCAL_DEVICE_ID`.
pub const LOCAL_DEVICE_ID: &str = "local";
/// `FORCED_RESTARTS_KEY`.
pub const FORCED_RESTARTS_KEY: &str = "engine.forced-restarts";
/// The pipeline graph's chat steps, which carry a conversation's settings
/// (`CONVERSATION_SETTINGS_KEY`'s keys).
pub const ASSIST_STEP: &str = "assist";
pub const SCENARIO_STEP: &str = "scenario";
/// `ASSIST_ACTION`.
pub const ASSIST_ACTION: &str = "assist";
/// `REVIEW_ACTION`.
pub const REVIEW_ACTION: &str = "review";

/// What the supervisor is built with besides its seams.
#[derive(Clone)]
pub struct Options {
    pub tick_interval_ms: u64,
    pub watchdog_interval_ms: u64,
    pub debounce_ms: u64,
    pub push_throttle_ms: i64,
    /// `dispatches`: whether this process is a device at all.
    pub dispatches: bool,
    /// `runsWhere`: `device` or `server` (EO-330).
    pub runs_where: String,
    pub device_id: String,
    /// `initialPaused`: the person's saved pause (`engine.paused`).
    pub initial_paused: bool,
    /// Where an item with no workspace has its directory (`noDiskRoot`).
    pub no_disk_root: String,
    /// Where the tool directories go (`toolDirectoryRoot`), when there is one.
    pub tool_directory_root: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            tick_interval_ms: DEFAULT_TICK_INTERVAL_MS,
            watchdog_interval_ms: DEFAULT_WATCHDOG_INTERVAL_MS,
            debounce_ms: DEFAULT_DEBOUNCE_MS,
            push_throttle_ms: DEFAULT_PUSH_THROTTLE_MS,
            dispatches: true,
            runs_where: "device".into(),
            device_id: LOCAL_DEVICE_ID.into(),
            initial_paused: false,
            no_disk_root: super::none_kind::default_no_disk_root(),
            tool_directory_root: None,
        }
    }
}

/// `runtimeAuth(...)`, as the preflight asks it of the runtime manager (`core::runtimes`).
pub trait CheckAuth {
    /// `checkAgentAuth(agent, ...)`: `{ ok }`, `{ ok: false, reason }`, or one with `signedOut`.
    fn check(&self, agent: &Value, item_id: Option<&str>) -> super::seams::LocalFuture<Value>;
}

/// The providers a dispatch runs on: S4's cache and what it builds them with.
pub struct Providers {
    pub cache: ProviderCache,
    pub context: ProviderContext,
    pub check_auth: Rc<dyn CheckAuth>,
}

/// One run in flight on this process: `activeControllers`, `activeStreams`,
/// `activeEventBuffers` and `activeRestartIntents`, by run.
pub(crate) struct Active {
    pub controller: AbortController,
    pub stream: Option<HostTurn>,
    pub restart_intent: Value,
    /// `activeEventBuffers`: the run's own buffer while it is driven, the one writer of its
    /// `run_events` (invariant 3); a steered message is appended through it (S7).
    pub buffer: Option<Rc<RefCell<crate::core::store::run_events::RunEventBuffer>>>,
}

/// `runSkills`' entry: each skill given by slug with its id, and the ids loaded.
pub(crate) type RunSkills = (Vec<(String, String)>, Vec<String>);

/// The supervisor's flags and maps: borrowed between awaits, never across one.
#[derive(Default)]
pub(crate) struct State {
    pub stopped: bool,
    pub paused: bool,
    pub closing: bool,
    pub shutting_down: bool,
    pub tick_in_flight: bool,
    pub rerun_requested: bool,
    /// `reconciling`: the barrier no dispatch passes before reconcile has finished.
    pub reconciling: bool,
    pub active: Vec<(String, Active)>,
    pub forced_cancellations: Vec<String>,
    pub guard_trip_reasons: HashMap<String, String>,
    pub last_known_thread_ids: HashMap<String, String>,
    /// `runActivity`: what the inactivity guard (S9) reads.
    pub run_activity: HashMap<String, Value>,
    /// `runSkills`: what a run was given and has loaded.
    pub run_skills: HashMap<String, RunSkills>,
    /// The agent write bridge's state (S6): `liveTurns`, `reviewTurns`, the module staging.
    pub writes: super::agent_writes::Writes,
    /// `rerunsInFlight`: the rerun requests being dispatched, by their comment (S7, EO-135).
    pub reruns_in_flight: Vec<String>,
    /// Timers armed by `start`: a generation `stop` bumps, so a loop of an older one ends.
    pub generation: u64,
    pub debounce: Option<u64>,
    /// The shell last said the network was gone (`isOnline()` false, EO-457): reported to the core
    /// where no backend hears the shell's `state` (`core.supervisor.online`, rust/W8.md L1b).
    pub offline: bool,
}

/// `createRunSupervisor(options)`.
pub struct Supervisor {
    pub(crate) me: Weak<Supervisor>,
    pub(crate) core: Weak<Core>,
    pub(crate) store: Rc<Store>,
    pub(crate) timers: Arc<dyn Timers>,
    pub(crate) options: Options,
    pub(crate) seams: Seams,
    /// The providers, once `start` has been told where the backend's files are.
    pub(crate) providers: RefCell<Option<Rc<Providers>>>,
    /// Node's context for a turn, refreshed before each one is built.
    pub(crate) node_context: super::dispatch::SharedNodeContext,
    /// The developer pack's switch the provider cache is keyed on, read with Node's context.
    pub(crate) intelligence: Rc<RefCell<Value>>,
    /// The pack's scheduling answers of the last tick, for `dispatchBlockerFor`'s synchronous ask.
    pub(crate) last_scheduling: RefCell<Option<Rc<super::tick::SchedulingAnswers>>>,
    pub(crate) record: LocalRecord,
    pub(crate) slots: Slots,
    pub(crate) item_lock: ItemLock,
    pub(crate) announcers: ChangeAnnouncers,
    pub(crate) live_drafts: LiveDrafts,
    /// The memory consolidator (S10c, `createMemoryConsolidator`).
    pub(crate) consolidator: Rc<super::consolidator::Consolidator>,
    pub(crate) state: RefCell<State>,
    /// `inFlight`: the work `waitForIdle` waits out.
    in_flight: Cell<usize>,
    idle: Notify,
    /// Wakes a tick waiting on the `reconciling` barrier, or on one already in flight.
    pub(crate) settled: Notify,
    /// `notifier.scheduleRefresh()`: the one window the inbox is read in, whichever asked — the
    /// engine's announcements, or a message (`messages:changed`, which the backend hands on).
    pub(crate) inbox_changed: Rc<dyn Fn()>,
}

/// Takes one off `inFlight` when the work ends, however it ends.
struct InFlight(Rc<Supervisor>);

impl Drop for InFlight {
    fn drop(&mut self) {
        let left = self.0.in_flight.get().saturating_sub(1);
        self.0.in_flight.set(left);
        if left == 0 {
            self.0.idle.notify_waiters();
        }
    }
}

/// What the supervisor answers the not-yet-ported questions its helpers ask with: the database
/// functions [`crate::core::repo::StoreUnported`] ports, then its own state and the ports this
/// slice brought (the attachments resolver), then the seams — which panic with the name.
pub(crate) struct Answers<'a> {
    pub supervisor: &'a Supervisor,
}

impl Unported for Answers<'_> {
    fn call(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        let store = self.supervisor.store.as_ref();
        let arg = |index: usize| args.get(index).cloned().unwrap_or(Value::Null);
        let text = |index: usize| arg(index).as_str().unwrap_or_default().to_owned();
        match function {
            "resolveAgentAttachments" => store.read(|connection| {
                crate::core::repo::agent_attachments::resolve_agent_attachments(
                    connection,
                    &text(0),
                )
            }),
            "resolveAgentAttachmentsForRun" => store.read(|connection| {
                crate::core::repo::agent_attachments::resolve_agent_attachments_for_run(
                    connection,
                    &text(0),
                    &arg(1),
                )
            }),
            "resolveAgentCliTools" => store.read(|connection| {
                crate::core::repo::agent_attachments::resolve_agent_cli_tools(connection, &text(0))
            }),
            "skillRunScope" => {
                let deps = Deps::new(store, self);
                super::workspace_resolution::skill_run_scope(deps, &arg(0))
            }
            // `workspaceFor(db, item)`: S1's port, as a folder workspace's `prepare` asks it (S11:
            // an assistant chat on a project whose first workspace is a folder).
            "workspaceFor" => {
                let deps = Deps::new(store, self);
                Ok(super::workspace_resolution::workspace_for(deps, &arg(0))?
                    .unwrap_or(Value::Null))
            }
            "hasActiveRun" => Ok(json!(self.supervisor.has_active_run(&text(0))?)),
            // `trialLoopDeps(db).engine.notifyStateChange()` (rust/W8.md LC-1): a run's own
            // completion continuing the trial's loop (`continueTrialLoop`, from the pack's
            // `onRunSucceeded`) nudges the scheduler, as the loop's listeners do.
            "engine.notifyStateChange" => {
                self.supervisor.state_changed(false);
                Ok(eo_js::undefined_value())
            }
            // `supervisor/watches.ts`'s, over the items the tick asks about (S2's ports).
            "watchingUntil" | "watchesHeld" => {
                let items = arg(0).as_array().cloned().unwrap_or_default();
                let step_for = |item: &Value| self.supervisor.step_for_item(item);
                if function == "watchingUntil" {
                    let deps = Deps::new(store, self);
                    super::watches::watching_until(
                        deps,
                        &items,
                        &step_for,
                        arg(2).as_f64().unwrap_or(0.0),
                    )
                } else {
                    super::watches::watches_held(&items, &step_for, &arg(2))
                }
            }
            // `deliverableSkills(skills)`: what a worktree is handed (S4's writer reads it so).
            "deliverableSkills" => Ok(
                crate::core::providers::plugin_directory::deliverable_attachments(
                    &json!({ "servers": [], "skills": arg(0), "cliTools": [] }),
                )["skills"]
                    .clone(),
            ),
            "isItemLive" => Ok(json!(self.supervisor.is_item_live(&text(0)))),
            // `itemEntryRefusal(db, item, toPipelineId, toStepId, judgeModules)` where it answers
            // before any rule is read: a move within the item's pipeline, and a rehearsal (a
            // trial's or a preview's item), are not judged (S10b: a trial item's route). Anything
            // else is still the entry rules' (S8's seam).
            "itemEntryRefusal"
                if arg(1).is_null()
                    || arg(1) == arg(0)["pipelineId"]
                    || !arg(0)["trialAt"].is_null()
                    || !arg(0)["previewAt"].is_null() =>
            {
                Ok(Value::Null)
            }
            // `itemEntryRefusal(db, item, toPipelineId, toStepId, false)`: a run handing its item
            // to another pipeline, its data rules judged (`handOffRefusal`); the module rules are
            // `handOffModuleRefusal`'s (F1b).
            "itemEntryRefusal" if arg(3) == Value::Bool(false) => {
                crate::core::channels::moves::item_entry_refusal(
                    store,
                    &crate::core::channels::entry::DataRulesOnly,
                    "route",
                    &arg(0),
                    &text(1),
                    &text(2),
                )
                .map(|refused| refused.map_or(Value::Null, Value::String))
            }
            // `filesUnder(root, { since })` (`workspaceFiles.ts`): the folder and scratch kinds'
            // artifacts, read from the file system (S10b).
            "filesUnder" => Ok(super::folder_kind::files_under(
                &text(0),
                arg(1).get("since").and_then(Value::as_f64),
            )),
            // `toolSurfaceVerdict(recorded, resolved)`: S4's fingerprint, for a thread carried on.
            "toolSurfaceVerdict" => Ok(json!(
                crate::core::providers::fingerprint::tool_surface_verdict(arg(0).as_str(), &arg(1))
            )),
            "listAgents" => store.read(|connection| {
                crate::core::repo::agents::list_agents(connection).map(Value::Array)
            }),
            // `sectionLockFor(db, channel, payload?)` for whatever a learning review, a
            // consolidation's proposals or the archiving of unused skills writes under (S10d), and
            // any other channel: the door's own answer (rust/W8.md M1a), over this store's
            // replica marker, which is the device record's.
            "sectionLockFor" => crate::core::door::section_lock_for(
                store,
                &text(0),
                args.get(1)
                    .filter(|payload| !crate::core::unported::is_undefined(payload)),
            ),
            // `getConsolidation(db, id)`: S10c's port, as a consolidation's skill proposals ask it
            // (S10d).
            "getConsolidation" => crate::core::repo::consolidations::answer(store, function, &args)
                .unwrap_or_else(|| Ok(eo_js::undefined_value())),
            // Everything else is the database's, as S3 ports it; a name it does not port panics
            // with the name (`repo::Unwired`), as a later slice's seam does.
            other => crate::core::repo::StoreUnported::new(store, &crate::core::repo::Unwired)
                .call(other, args),
        }
    }
}

pub(crate) fn text<'v>(value: &'v Value, key: &str) -> &'v str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub(crate) fn opt_text<'v>(value: &'v Value, key: &str) -> Option<&'v str> {
    value.get(key).and_then(Value::as_str)
}

/// A JavaScript number, as the TypeScript's `Date.now()` and counts read.
pub(crate) fn num(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

impl Supervisor {
    /// `createRunSupervisor(options)`, made on the actor.
    pub fn new(
        core: &Rc<Core>,
        store: Rc<Store>,
        options: Options,
        seams: Seams,
        node_context: super::dispatch::SharedNodeContext,
    ) -> Rc<Self> {
        let push_store = Rc::clone(&store);
        let push: super::change_announcers::Push = Rc::new(move |channel: &str, payload: Value| {
            push_store.push(channel, payload);
        });
        // `onDomainChange: () => notifier.scheduleRefresh()` (EO-557): a burst of changes reads the
        // inbox once a window, on the core's notifier where it owns one (U-04).
        let notifier = Rc::downgrade(core);
        let refresh = super::coalesce::CoalescePerKey::new(
            CHANGE_PUSH_WINDOW_MS,
            Arc::clone(&core.timers),
            move |_| {
                let Some(core) = notifier.upgrade() else {
                    return;
                };
                if !core.owns.has(crate::core::notifier::NAME) {
                    return;
                }
                let refreshed = core.call("core.notifier.refresh", json!({}));
                tokio::task::spawn_local(async move {
                    if let Err(error) = refreshed.await {
                        eprintln!("[eo] the inbox could not be read for the badge: {error}");
                    }
                });
            },
        );
        let on_domain_change: Rc<dyn Fn()> = Rc::new(move || refresh.call("inbox"));
        let announcers = ChangeAnnouncers::new(
            Rc::clone(&push),
            Some(Rc::clone(&on_domain_change)),
            CHANGE_PUSH_WINDOW_MS,
            Arc::clone(&core.timers),
        );
        let live_drafts = LiveDrafts::new(None, Arc::clone(&core.timers));
        live_drafts.on_delta(Some(Rc::new(move |delta: Value| push("runs:delta", delta))));
        let paused = options.initial_paused;
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            core: Rc::downgrade(core),
            timers: Arc::clone(&core.timers),
            store,
            options,
            seams,
            providers: RefCell::new(None),
            node_context,
            intelligence: Rc::new(RefCell::new(Value::Null)),
            last_scheduling: RefCell::new(None),
            record: LocalRecord::default(),
            slots: Slots::new(),
            item_lock: ItemLock::new(),
            announcers,
            live_drafts,
            consolidator: super::consolidator::Consolidator::new(me.clone()),
            state: RefCell::new(State {
                stopped: true,
                paused,
                ..State::default()
            }),
            in_flight: Cell::new(0),
            idle: Notify::new(),
            settled: Notify::new(),
            inbox_changed: on_domain_change,
        })
    }

    /// The providers `start` was given.
    pub(crate) fn providers(&self) -> Outcome<Rc<Providers>> {
        self.providers.borrow().clone().ok_or_else(|| {
            Thrown("the supervisor has not been started, so it has no providers".into())
        })
    }

    /// Hands the supervisor its providers (`start`'s options).
    pub fn set_providers(&self, providers: Providers) {
        *self.providers.borrow_mut() = Some(Rc::new(providers));
    }

    pub(crate) fn this(&self) -> Rc<Self> {
        self.me
            .upgrade()
            .unwrap_or_else(|| unreachable!("the supervisor is only reached while it is held"))
    }

    /// Work the harness waits out before it observes (`Core::busy`).
    pub(crate) fn busy(&self) -> Option<Busy> {
        self.core.upgrade().map(|core| core.busy())
    }

    pub(crate) fn deps(&self) -> (Answers<'_>, &Store) {
        (Answers { supervisor: self }, self.store.as_ref())
    }

    /// `Date.now()`.
    pub(crate) fn now(&self) -> i64 {
        self.store.now()
    }

    /// Runs `work` beside the actor's other work, counted in `inFlight` until it ends.
    pub(crate) fn spawn(&self, work: impl Future<Output = ()> + 'static) {
        let me = self.this();
        me.in_flight.set(me.in_flight.get() + 1);
        let guard = InFlight(me);
        tokio::task::spawn_local(async move {
            let _guard = guard;
            work.await;
        });
    }

    /// `readGuards()`.
    pub(crate) fn read_guards(&self) -> Outcome<Value> {
        crate::core::store::guards::read_guards(&self.store)
    }

    /// `limits()`: the caps, as the engine reads them from the guards on every tick.
    pub(crate) fn limits(&self) -> Outcome<Value> {
        let guards = self.read_guards()?;
        Ok(json!({
            "globalConcurrency": guards["globalConcurrency"],
            "perAgentConcurrency": guards["perAgentConcurrency"],
            "perRepositoryConcurrency": guards["perRepositoryConcurrency"],
        }))
    }

    // ── Reads the TypeScript names ──

    pub(crate) fn ask(&self, function: &str, args: Vec<Value>) -> Outcome<Value> {
        Answers { supervisor: self }.call(function, args)
    }

    pub(crate) fn get_item(&self, id: &str) -> Outcome<Option<Value>> {
        self.store
            .read(|connection| crate::core::store::items::get_item(connection, id))
    }

    pub(crate) fn get_agent(&self, id: &str) -> Outcome<Option<Value>> {
        self.store
            .read(|connection| crate::core::repo::agents::get_agent(connection, id))
    }

    pub(crate) fn step_for_item(&self, item: &Value) -> Outcome<Option<Value>> {
        self.store
            .read(|connection| crate::core::repo::versions::step_for_item(connection, item))
    }

    pub(crate) fn get_run(&self, id: &str) -> Outcome<Option<Value>> {
        runs::get_run(&self.store, id)
    }

    pub(crate) fn update_run(&self, id: &str, patch: Value) -> Outcome<Value> {
        runs::update_run(&self.store, id, &patch)
    }

    pub(crate) fn list_runs_for_item(&self, item_id: &str) -> Outcome<Vec<Value>> {
        runs::list_runs_for_item(&self.store, item_id)
    }

    /// `postComment(db, input)`, through the record.
    pub(crate) fn post_comment(&self, input: Value) -> Outcome<Value> {
        self.record.post_comment(&self.store, &input)
    }

    /// `isSystemAgent(agent)`.
    pub(crate) fn is_system_agent(agent: &Value) -> bool {
        text(agent, "role") == SYSTEM_ROLE
    }

    /// `heldBack(agent, itemId)`: a close holds everything; a pause everything but a
    /// dispatchable system agent on an item nobody held (EO-615).
    pub(crate) fn held_back(&self, agent: Option<&Value>, item_id: Option<&str>) -> Outcome<bool> {
        let (closing, paused) = {
            let state = self.state.borrow();
            (state.closing, state.paused)
        };
        if closing {
            return Ok(true);
        }
        if !paused {
            return Ok(false);
        }
        let Some(agent) = agent else {
            return Ok(true);
        };
        // `isDispatchable(agent)`: enabled and not archived.
        let dispatchable = agent.get("enabled").and_then(Value::as_bool) == Some(true)
            && agent.get("archivedAt").is_none_or(Value::is_null);
        if !Self::is_system_agent(agent) || !dispatchable {
            return Ok(true);
        }
        match item_id {
            None => Ok(false),
            Some(item_id) => Ok(self
                .get_item(item_id)?
                .is_some_and(|item| item.get("heldAt").is_some_and(|at| !at.is_null()))),
        }
    }

    /// `shelved(itemId)`: the item's project is archived (EO-347).
    pub(crate) fn shelved(&self, item_id: &str) -> Outcome<bool> {
        let archived = self.ask("itemsOnArchivedProjects", Vec::new())?;
        Ok(super::asked::JsSet::of(&archived).has(&json!(item_id)))
    }

    /// `announceRun(runId, itemId, status)`: `onRunChanged`, then `onItemChanged`.
    pub(crate) fn announce_run(&self, run_id: &str, item_id: &str, status: &str) {
        self.announcers.announce_run(run_id, item_id, status);
        self.announcers.announce_item(item_id);
    }

    /// `hasActiveRun(itemKey)`.
    pub(crate) fn has_active_run(&self, item_key: &str) -> Outcome<bool> {
        let active = runs::list_active_runs(&self.store)?;
        for run in active.as_array().cloned().unwrap_or_default() {
            if self
                .get_item(text(&run, "itemId"))?
                .is_some_and(|item| text(&item, "key") == item_key)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether a run is live on the item (S4's `isItemLive` question).
    pub(crate) fn is_item_live(&self, item_id: &str) -> bool {
        self.item_lock.is_held(item_id)
    }

    /// `workflowInitiationId(item, action)`: the move that started this stay, or the failed
    /// run's initiation that a retry carries on.
    pub(crate) fn workflow_initiation_id(&self, item: &Value, action: &str) -> Outcome<String> {
        let item_id = text(item, "id");
        let transitions = self.ask("listTransitionsForItem", vec![json!(item_id)])?;
        let entry = transitions
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .rfind(|transition| transition.get("toStepId") == item.get("stepId"));
        let mut latest: Vec<Value> = self
            .list_runs_for_item(item_id)?
            .into_iter()
            .filter(|run| !is_guard_placeholder(run))
            .collect();
        latest.sort_by(|left, right| {
            let started = |run: &Value| num(run, "startedAt").unwrap_or(0.0);
            started(left)
                .partial_cmp(&started(right))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    crate::core::providers::paths::locale_compare(
                        text(left, "id"),
                        text(right, "id"),
                    )
                })
        });
        if let Some(run) = latest.last()
            && text(run, "action") == action
            && text(run, "status") == "failed"
            && !text(run, "initiationId").is_empty()
        {
            let ended = num(run, "endedAt")
                .or_else(|| num(run, "startedAt"))
                .unwrap_or(0.0);
            let before = entry
                .as_ref()
                .is_none_or(|entry| num(entry, "ts").unwrap_or(0.0) < ended);
            if before {
                return Ok(text(run, "initiationId").to_owned());
            }
        }
        Ok(match entry {
            Some(entry) => text(&entry, "id").to_owned(),
            None => format!("initial:{}:{}", item_id, text(item, "stepId")),
        })
    }

    /// `countAttempts(itemId, initiationId)`.
    pub(crate) fn count_attempts(&self, item_id: &str, initiation_id: &str) -> Outcome<usize> {
        Ok(self
            .list_runs_for_item(item_id)?
            .iter()
            .filter(|run| {
                text(run, "initiationId") == initiation_id
                    && !is_guard_placeholder(run)
                    && run.get("interruption").is_none_or(Value::is_null)
                    && !is_out_of_memory_stop(run)
                    && !is_sign_in_stop(run)
            })
            .count())
    }

    /// `countInterruptions(itemId, initiationId)`.
    pub(crate) fn count_interruptions(&self, item_id: &str, initiation_id: &str) -> Outcome<usize> {
        Ok(self
            .list_runs_for_item(item_id)?
            .iter()
            .filter(|run| {
                text(run, "initiationId") == initiation_id
                    && run.get("interruption").is_some_and(|interruption| {
                        !interruption.is_null() && interruption.as_str() != Some("limit")
                    })
            })
            .count())
    }

    /// `alreadyRefused(itemId, initiationId)`.
    pub(crate) fn already_refused(&self, item_id: &str, initiation_id: &str) -> Outcome<bool> {
        Ok(self
            .list_runs_for_item(item_id)?
            .iter()
            .any(|run| text(run, "initiationId") == initiation_id && is_guard_placeholder(run)))
    }

    /// `agentOf(run)`.
    pub(crate) fn agent_of(&self, run: Option<&Value>) -> Outcome<Option<Value>> {
        match run.and_then(|run| opt_text(run, "agentId")) {
            Some(agent_id) => self.get_agent(agent_id),
            None => Ok(None),
        }
    }

    /// `carriesOn(runId)`: the system agent's runs go on through a pause (not a close).
    pub(crate) fn carries_on(&self, run_id: &str) -> Outcome<bool> {
        if self.state.borrow().closing {
            return Ok(false);
        }
        let run = self.get_run(run_id)?;
        Ok(self
            .agent_of(run.as_ref())?
            .is_some_and(|agent| Self::is_system_agent(&agent)))
    }

    /// The runs in flight, by id.
    pub(crate) fn active_run_ids(&self) -> Vec<String> {
        self.state
            .borrow()
            .active
            .iter()
            .map(|(run_id, _)| run_id.clone())
            .collect()
    }

    pub(crate) fn is_active(&self, run_id: &str) -> bool {
        self.state
            .borrow()
            .active
            .iter()
            .any(|(id, _)| id == run_id)
    }

    // ── start, stop, notifyStateChange, waitForIdle, runOnce ──

    /// `start()`: reconcile (the barrier), the tick's interval and the watchdog's, and a tick at
    /// once.
    pub fn start(&self) {
        let generation = {
            let mut state = self.state.borrow_mut();
            if !state.stopped {
                return;
            }
            state.stopped = false;
            state.generation += 1;
            state.generation
        };
        self.reconcile();
        self.seams.guards.started();
        // A limit block lifts with the process that held it (EO-798): what was said of one is
        // resolved at start.
        for runtime in ["claude", "codex"] {
            if let Err(error) = crate::core::store::messages::resolve_messages_about(
                &self.store,
                "runtime_limit",
                runtime,
                None,
            ) {
                self.warn("a runtime's limit message could not be resolved", &error);
            }
        }
        let me = self.this();
        let interval = self.options.tick_interval_ms;
        let timers = Arc::clone(&self.timers);
        tokio::task::spawn_local(async move {
            loop {
                timers.sleep(interval).await;
                if me.state.borrow().generation != generation || me.state.borrow().stopped {
                    return;
                }
                me.run_tick_once();
            }
        });
        let me = self.this();
        let watchdog = self.options.watchdog_interval_ms;
        let timers = Arc::clone(&self.timers);
        tokio::task::spawn_local(async move {
            loop {
                timers.sleep(watchdog).await;
                if me.state.borrow().generation != generation || me.state.borrow().stopped {
                    return;
                }
                me.seams.guards.watch_live_runs();
            }
        });
        self.consolidator.start();
        self.run_tick_once();
    }

    /// `stop()`: the timers go; what is running goes on.
    pub fn stop(&self) {
        {
            let mut state = self.state.borrow_mut();
            state.stopped = true;
            state.generation += 1;
            state.debounce = None;
        }
        self.consolidator.stop();
    }

    /// `notifyStateChange({ promptly })`: a tick after the debounce, or at once.
    pub fn notify_state_change(&self, promptly: bool) {
        let (stopped, pending) = {
            let state = self.state.borrow();
            (state.stopped, state.debounce)
        };
        if stopped {
            return;
        }
        if !promptly && pending.is_some() {
            return;
        }
        let token = {
            let mut state = self.state.borrow_mut();
            let token = pending.map_or(1, |token| token + 1);
            state.debounce = Some(token);
            token
        };
        let wait = if promptly {
            0
        } else {
            self.options.debounce_ms
        };
        let me = self.this();
        let timers = Arc::clone(&self.timers);
        tokio::task::spawn_local(async move {
            timers.sleep(wait).await;
            {
                let mut state = me.state.borrow_mut();
                if state.debounce != Some(token) {
                    return;
                }
                state.debounce = None;
            }
            me.run_tick_once();
        });
    }

    /// `waitForIdle()`: until nothing in `inFlight` is left.
    pub async fn wait_for_idle(&self) {
        loop {
            let notified = self.idle.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.in_flight.get() == 0 {
                return;
            }
            notified.await;
        }
    }

    /// `runOnce()`: one tick, and everything it started, to its end.
    pub async fn run_once(&self) {
        self.tick_now().await;
        self.wait_for_idle().await;
    }

    // ── pause, resume, the counts ──

    /// `pause({ cancelRunning })`.
    pub fn pause(&self, cancel_running: bool) {
        self.state.borrow_mut().paused = true;
        self.seams.assistant.drop_warm(false);
        // EO's own housekeeping stops too (EO-514): a consolidation gives its slot back.
        self.consolidator.abort_running();
        if cancel_running {
            for run_id in self.active_run_ids() {
                if !self.carries_on(&run_id).unwrap_or(false) {
                    self.cancel_active_run(&run_id, Cancellation::RestartOnResume, None);
                }
            }
        }
    }

    /// `beginClose({ cancelRunning })`.
    pub fn begin_close(&self, cancel_running: bool) {
        self.state.borrow_mut().closing = true;
        self.pause(cancel_running);
    }

    /// `resume()`.
    pub fn resume(&self) {
        let stopped = {
            let mut state = self.state.borrow_mut();
            if state.closing {
                return;
            }
            state.paused = false;
            state.stopped
        };
        if stopped {
            return;
        }
        self.reconcile();
        self.run_tick_once();
    }

    pub fn is_paused(&self) -> bool {
        self.state.borrow().paused
    }

    /// `activeRunCount()`.
    pub fn active_run_count(&self) -> usize {
        self.state.borrow().active.len()
    }

    /// `finishingRunCount()`: the runs a pause waits out.
    pub fn finishing_run_count(&self) -> usize {
        self.active_run_ids()
            .iter()
            .filter(|run_id| !self.carries_on(run_id).unwrap_or(false))
            .count()
    }

    /// `shutdown()`: no new work, every run cancelled as superseded by the quit, then up to two
    /// seconds for what is in flight.
    pub async fn shutdown(&self) {
        self.state.borrow_mut().shutting_down = true;
        self.seams.assistant.drop_warm(true);
        self.stop();
        self.seams.side_calls.abort_all();
        for run_id in self.active_run_ids() {
            self.cancel_active_run(&run_id, Cancellation::Superseded, Some("quit"));
        }
        let idle = self.wait_for_idle();
        let waited = self.timers.sleep(2_000);
        tokio::select! {
            () = idle => {}
            () = waited => {}
        }
    }
}

/// Why a run is being stopped (EO-175): what the scheduler does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cancellation {
    /// A person asking for the stop and nothing else: the initiation ends.
    AskedToStop,
    /// Part of something larger that says its own sentence.
    Superseded,
    /// Stopped to be restarted where it left off (a pause that cancels, a quit).
    RestartOnResume,
}

impl Cancellation {
    pub fn of(name: Option<&str>) -> Self {
        match name {
            Some("superseded") => Self::Superseded,
            Some("restart-on-resume") => Self::RestartOnResume,
            _ => Self::AskedToStop,
        }
    }
}

/// `isGuardPlaceholder(run)`: a refusal's placeholder row, which never ran.
pub(crate) fn is_guard_placeholder(run: &Value) -> bool {
    text(run, "status") == "awaiting_input" && run.get("threadId").is_none_or(Value::is_null)
}

/// `isOutOfMemoryStop(run.error)` (`outOfMemory.ts`).
pub(crate) fn is_out_of_memory_stop(run: &Value) -> bool {
    text(run, "error").starts_with(OUT_OF_MEMORY_PREFIX)
}

/// `isSignInStop(run.error)`.
pub(crate) fn is_sign_in_stop(run: &Value) -> bool {
    text(run, "error").starts_with(SIGN_IN_STOP_PREFIX)
}

/// The words an out-of-memory stop starts with (`outOfMemory.ts`).
pub(crate) const OUT_OF_MEMORY_PREFIX: &str = "Ran out of memory:";
/// The words a sign-in stop starts with (`runtimes/signIn.ts`).
pub(crate) const SIGN_IN_STOP_PREFIX: &str = "Stopped for a sign-in:";

impl Supervisor {
    /// A throw from a supervisor step, said where the TypeScript would have logged it.
    pub(crate) fn warn(&self, what: &str, error: &Thrown) {
        eprintln!("[eo] {what}: {error}");
    }
}
