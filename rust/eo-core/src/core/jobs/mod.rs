//! `jobs`: the job scheduler, the watch intake and their module launcher, in the core
//! (rust/CORE.md §2, W1; §1.7's state). While Rust owns `jobs` the backend starts neither loop
//! (`startMain`'s `rust.has("jobs")`) and `kickWatchIntake` calls `core.jobs.kickWatch`;
//! `EO_RUST_OFF=jobs` returns both to the backend.
//!
//! - **The scheduler** ([`schedule`], [`webhook`]): every minute and at launch, each `schedule`
//!   job's occurrences caught up — fired, or skipped out loud — then what a webhook burst left
//!   held released as each job's items-per-hour allows (`jobs/scheduler.ts`).
//! - **The watch intake** ([`watch`]): every minute and at launch, each due watch job's module
//!   run as an intake check and its findings filed (`jobs/watch.ts`). A kick
//!   (`core.jobs.kickWatch`, from the backend's `resumeWatch`) sweeps now, and one that arrives
//!   while a sweep runs is remembered and swept again before the loop lets go.
//! - **The module launcher** ([`module_host`], [`run_module`]): `node moduleHost.mjs` started
//!   by `eo-process` with descriptors 3–6 open, spoken to as `modules/runModule.ts` speaks to it
//!   (the request on stdin, the transcript on fd 3, the signed result on fd 4, signed answers on
//!   fds 5 and 6 from the store, [`reads`]), under the module time limit on the core's timers,
//!   its tree killed when the limit passes. A watch check is `createWatchCheck`: the module's
//!   readiness ([`readiness`]) and `ctx.run`/`ctx.project` ([`context`]) first.
//! - **Module entry rules** ([`entry`]): every job door — the catch-up, a webhook's release, a
//!   watch finding — runs a pipeline's `module` entry checks before its transaction and files
//!   with their verdicts, as `jobEntryVerdicts` and `fireJob` do.
//!
//! Every read a write depends on is inside that write's `BEGIN IMMEDIATE` transaction
//! ([`Writer::write`]), because the backend writes the same rows from `jobs:runNow`,
//! `jobs:testEvent`, `jobs:resume` and `jobs:pause` (rust/CORE.md §2's pairs: a firing's
//! occurrence against the sweep's newest-occurrence read; a held event against its release).
//! What the writes owe the rest of EO crosses the link after they commit: pushes as `pushed`
//! (`messages:changed`, a watch filing's `items:changed`), and announcements through the core's
//! bus as `effect`s (`commentPosted` for a payload's note, `stateChanged` for a watch filing).
//!
//! Where it is not yet the backend, said where it happens:
//!
//! - **A run's `resultKey` in a module's reads** ([`reads`]) is the result it reported, without
//!   the developer pack's reading of its own actions' answers. (`ctx.itemByKey()`'s
//!   `git.targetBranch` where it would stack on a dependency is the pack's, asked of the
//!   backend.)
//! - **On Windows** no module host can be started from Rust yet (`eo-process`'s pipes), so a
//!   check there fails, saying so, and `jobs` is not Rust's there by default (`owns.rs`).
//! - **The local day of `{{date}}`** is the zone ICU resolves for V8 (`item::local_zone`): `TZ`,
//!   `/etc/localtime`'s real path, or the zoneinfo file with its bytes. A name ICU does not have is
//!   a fixed zone at glibc's offset for it there, and UTC here; on Windows, where ICU asks the
//!   system, it is UTC here.
//! - **A repository's forge path** and **an entry check's `git.targetBranch`** are the developer
//!   pack's ([`forge`], [`entry`]), reached here by the git kind's slug rather than through a
//!   registry of kinds, which W5 brings.

pub mod answer_skip;
pub mod branch;
pub mod context;
pub mod entry;
pub mod fire;
pub mod forge;
pub mod interval;
pub mod item;
pub mod module_host;
pub mod placement;
pub mod readiness;
pub mod reads;
pub mod rows;
pub mod run_module;
pub mod run_module_tests;
pub mod run_now;
pub mod schedule;
pub mod test_event;
pub mod versions;
pub mod watch;
pub mod webhook;

#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::core::actor::{Core, Install, LocalAnswer, Subsystem};
use crate::core::bus::Announcement;
use crate::core::clock::Clock;
use crate::core::ids::Ids;
use crate::ported::store::Store;
use crate::ported::write::Writer;

use fire::Tx;
use interval::IntervalLoop;
use module_host::WatchCheck;
use rows::Fallible;

/// The subsystem's name: `core.jobs.*`, and what `rustOwns` names.
pub const NAME: &str = "jobs";

/// `MINUTE_MS`: both loops' interval.
pub const MINUTE: Duration = Duration::from_secs(60);

/// What a write owes once it commits.
#[derive(Debug, Clone, PartialEq)]
pub enum After {
    /// `emitPush(channel, payload)`, by way of the backend.
    Push { channel: String, payload: Value },
    /// A write announcement, on the core's bus.
    Announce(Announcement),
}

impl After {
    pub fn push(channel: &str, payload: Value) -> Self {
        Self::Push {
            channel: channel.to_owned(),
            payload,
        }
    }
}

/// What the subsystem is made with. `Send`, so the shell can hand it to the core's thread.
pub struct Config {
    pub store: Arc<Store>,
    pub writer: Arc<Writer>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn Ids>,
    /// What runs a watch job's module.
    pub check: Arc<dyn WatchCheck + Send + Sync>,
    /// `<userData>/attachments`, where a released webhook payload is kept; `None` keeps none.
    pub attachments: Option<PathBuf>,
    /// The scheduler's and the watch intake's interval: a minute, unless a test says otherwise.
    pub interval: Duration,
}

/// The subsystem, on the actor.
pub struct Jobs {
    pub(crate) deps: Config,
    core: Weak<Core>,
    scheduler: RefCell<Option<Rc<IntervalLoop>>>,
    watch: RefCell<Option<Rc<IntervalLoop>>>,
    /// A kick that arrived while a watch sweep ran: swept again before the loop lets go.
    watch_pending: Cell<bool>,
    /// Itself, for a channel's answer that outlives the call asking it (`jobs:runNow`).
    me: Weak<Jobs>,
}

thread_local! {
    /// The subsystems installed on this thread and not yet started: an install runs as the core
    /// is made, before its `LocalSet` runs, so the loops start on the first work it does
    /// ([`start_installed`]).
    static INSTALLED: RefCell<Vec<Rc<Jobs>>> = const { RefCell::new(Vec::new()) };
}

/// `jobs`, as [`crate::core::Config::subsystems`] takes it. The loops start when
/// [`start_installed`] runs on the core.
pub fn install(config: Config) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |core: &Rc<Core>| {
            let jobs = Jobs::new(config, core);
            INSTALLED.with(|installed| installed.borrow_mut().push(Rc::clone(&jobs)));
            jobs as Rc<dyn Subsystem>
        }),
    )
}

/// Starts the loops of every `jobs` installed on this thread: run it on the core (`CoreHandle::run`).
pub fn start_installed() {
    for jobs in INSTALLED.with(|installed| std::mem::take(&mut *installed.borrow_mut())) {
        jobs.start();
    }
}

impl Jobs {
    /// The subsystem, its loops not yet started. For a host that serves the core itself (the
    /// harness's `mixed:<owns>`), [`Jobs::start`] inside its `LocalSet`.
    pub fn new(deps: Config, core: &Rc<Core>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            deps,
            core: Rc::downgrade(core),
            scheduler: RefCell::new(None),
            watch: RefCell::new(None),
            watch_pending: Cell::new(false),
            me: me.clone(),
        })
    }

    /// `startJobScheduler` and `startWatchIntake`: both loops, ticking now and every interval.
    pub fn start(self: &Rc<Self>) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
        // The login shell's PATH, read once, as `startMain` starts reading it at launch: what a
        // module host is given, and where `needs.bin` is looked for (EO-655).
        tokio::task::spawn_local(async {
            eo_process::search_path::resolve_search_path(
                &eo_process::search_path::ReadShellPathOptions::default(),
            )
            .await;
        });
        let timers = Arc::clone(&core.timers);
        let held = Rc::downgrade(&core);
        let doing: interval::Doing = Rc::new(move || held.upgrade().map(|core| core.busy()));
        let scheduler = Rc::downgrade(self);
        let scheduler_loop = IntervalLoop::start(
            Rc::new(move || {
                let jobs = scheduler.upgrade();
                Box::pin(async move {
                    if let Some(jobs) = jobs {
                        jobs.scheduler_tick().await;
                    }
                })
            }),
            self.deps.interval,
            Arc::clone(&timers),
            Rc::clone(&doing),
        );
        *self.scheduler.borrow_mut() = Some(scheduler_loop);
        let watched = Rc::downgrade(self);
        let watch_loop = IntervalLoop::start(
            Rc::new(move || {
                let jobs = watched.upgrade();
                Box::pin(async move {
                    let Some(jobs) = jobs else {
                        return;
                    };
                    loop {
                        jobs.watch_pending.set(false);
                        jobs.run_watch_tick().await;
                        if !jobs.watch_pending.get() {
                            break;
                        }
                    }
                })
            }),
            self.deps.interval,
            timers,
            doing,
        );
        *self.watch.borrow_mut() = Some(watch_loop);
    }

    /// What a check is run with: the store, the clock and the core's timers.
    pub(crate) fn check_env(&self) -> module_host::CheckEnv {
        let timers = self.core.upgrade().map_or_else(
            || Arc::new(crate::core::timers::TokioTimers) as Arc<dyn crate::core::timers::Timers>,
            |core| Arc::clone(&core.timers),
        );
        module_host::CheckEnv {
            store: Arc::clone(&self.deps.store),
            writer: Arc::clone(&self.deps.writer),
            clock: Arc::clone(&self.deps.clock),
            timers,
        }
    }

    /// The watch intake stopped, as `stopBackgroundServices` stops the loops that waited for the
    /// keychain (rust/W8.md D1); a sweep in flight finishes.
    pub fn stop_watches(&self) {
        if let Some(looped) = self.watch.borrow_mut().take() {
            looped.stop();
        }
    }

    /// The job scheduler stopped (`stopJobScheduler`); a tick in flight finishes.
    pub fn stop_scheduler(&self) {
        if let Some(looped) = self.scheduler.borrow_mut().take() {
            looped.stop();
        }
    }

    /// Both loops stopped; a tick in flight finishes.
    pub fn stop(&self) {
        for looped in [
            self.scheduler.borrow_mut().take(),
            self.watch.borrow_mut().take(),
        ]
        .into_iter()
        .flatten()
        {
            looped.stop();
        }
    }

    /// `kickWatchIntake`: the watch sweep now, or again once the running one ends.
    pub fn kick_watch(&self) {
        let watch = self.watch.borrow().clone();
        if let Some(watch) = watch {
            self.watch_pending.set(true);
            watch.kick();
        }
    }

    /// The scheduler's tick: the schedules, then the webhooks' held events.
    pub async fn scheduler_tick(&self) {
        self.run_job_tick().await;
        if let Err(error) = self.release_held_webhook_events().await {
            eprintln!("[eo] job scheduler failed: {error}");
        }
    }

    /// `runJobTick`: every `schedule` job's occurrences, each job in a transaction of its own.
    /// Answers how many it fired and skipped.
    pub async fn run_job_tick(&self) -> schedule::CaughtUp {
        let mut total = schedule::CaughtUp::default();
        let now = self.deps.clock.now_ms();
        let jobs = match self.read(rows::list_all_jobs) {
            Ok(jobs) => jobs,
            Err(error) => {
                eprintln!("[eo] job scheduler failed: {error}");
                return total;
            }
        };
        let mut considered = Vec::new();
        for job in jobs {
            if self.replica(job.project_id.as_deref()).await == Some(false) {
                considered.push(job);
            }
        }
        for job in considered {
            // A pipeline's module entry rules first (EO-736): the sweep files synchronously, so
            // what they say of each item it could file is asked beforehand, against its clock.
            let entry_verdicts = if self.meets_module_rules(&job) {
                Some(self.catch_up_entry_verdicts(&job, now).await)
            } else {
                None
            };
            let caught = self.write_at(now, |tx| {
                let Some(job) = rows::get_job(tx.connection, &job.id)? else {
                    return Ok(schedule::CaughtUp::default());
                };
                if job.deleted() || rows::adopting(tx.connection, &job)? {
                    return Ok(schedule::CaughtUp::default());
                }
                schedule::catch_up_job(tx, &job, false, entry_verdicts.as_ref())
            });
            match caught {
                Ok(caught) => {
                    total.fired += caught.fired;
                    total.skipped += caught.skipped;
                }
                Err(error) => eprintln!(
                    "[eo] the job \"{}\" could not be caught up: {error}",
                    job.name
                ),
            }
        }
        total
    }

    /// `catchUpEntryVerdicts(db, [job], now)`: the verdicts on every occurrence the sweep could
    /// fire for this job at `now`, each judged as its firing will judge it.
    async fn catch_up_entry_verdicts(&self, job: &rows::Job, now: i64) -> entry::Verdicts {
        let mut verdicts = entry::Verdicts::new();
        if job.kind() != "schedule" || job.paused() {
            return verdicts;
        }
        #[allow(clippy::cast_precision_loss)]
        let due = self
            .read(|c| schedule::due_for(c, job, now as f64))
            .unwrap_or_default();
        for due_at in due {
            let options = fire::FireOptions {
                due_at,
                ..fire::FireOptions::default()
            };
            verdicts.extend(self.job_entry_verdicts(job, &options).await);
        }
        verdicts
    }

    /// `releaseHeldWebhookEvents`: oldest first, as each job may file. Answers the items filed.
    pub async fn release_held_webhook_events(&self) -> Result<Vec<String>, String> {
        let now = self.deps.clock.now_ms();
        let mut released = Vec::new();
        for job_id in self.read(rows::jobs_holding_events)? {
            let Some(job) = self.read(|c| rows::get_job(c, &job_id))? else {
                continue;
            };
            if job.kind() != "webhook" {
                continue;
            }
            let Some(replica) = self.replica(job.project_id.as_deref()).await else {
                continue;
            };
            let mut told_owner_of_repository = false;
            let with_rules = self.meets_module_rules(&job);
            for held in self.read(|c| rows::held_events(c, &job_id))? {
                let entry_verdicts = if with_rules {
                    let empty =
                        json!({ "title": null, "body": null, "eventKey": null, "spec": {} });
                    let mapping = job
                        .trigger
                        .get("mapping")
                        .filter(|mapping| !mapping.is_null())
                        .unwrap_or(&empty);
                    let options = fire::FireOptions {
                        due_at: held.received_at,
                        fired_at: Some(now as f64),
                        overrides: webhook::item_from_payload(mapping, &held.payload),
                        ..fire::FireOptions::default()
                    };
                    Some(self.job_entry_verdicts(&job, &options).await)
                } else {
                    None
                };
                let filed = self.write_at(now, |tx| {
                    let Some(job) = rows::get_job(tx.connection, &job_id)? else {
                        return Ok(webhook::Filed::Stopped);
                    };
                    webhook::release_one(
                        tx,
                        &job,
                        replica,
                        &held,
                        told_owner_of_repository,
                        entry_verdicts.clone(),
                    )
                })?;
                match filed {
                    webhook::Filed::Refused { for_repository } => {
                        told_owner_of_repository |= for_repository;
                    }
                    webhook::Filed::Stopped => break,
                    webhook::Filed::Created { item_id } => {
                        self.attach_payload(&item_id, &held.payload);
                        released.push(item_id);
                    }
                }
            }
        }
        Ok(released)
    }

    /// `attachPayload`: never the reason an item is lost; a failure is said and left.
    fn attach_payload(&self, item_id: &str, payload: &str) {
        let Some(root) = &self.deps.attachments else {
            return;
        };
        let id = self.deps.ids.new_id();
        let attached = webhook::store_payload(root, &id, payload).and_then(|stored| {
            let created_at = self.deps.clock.now_ms();
            self.write(|tx| webhook::attach_payload_rows(tx, item_id, &stored, created_at))
        });
        if let Err(error) = attached {
            let key = self
                .read(|c| rows::item_state(c, item_id))
                .ok()
                .flatten()
                .map(|item| item.key)
                .unwrap_or_default();
            eprintln!("[eo] the webhook payload for {key} could not be attached: {error}");
        }
    }

    // ── Reading, writing, and what a write owes ──

    /// A read on the store's connection.
    pub(crate) fn read<T>(
        &self,
        read: impl FnOnce(&rusqlite::Connection) -> Fallible<T>,
    ) -> Result<T, String> {
        self.deps.store.read(read)
    }

    /// A write: one `BEGIN IMMEDIATE` transaction at the clock's `now`, and what it owes told
    /// once it has committed.
    pub(crate) fn write<T>(
        &self,
        work: impl FnOnce(&mut Tx<'_>) -> Fallible<T>,
    ) -> Result<T, String> {
        self.write_at(self.deps.clock.now_ms(), work)
    }

    pub(crate) fn write_at<T>(
        &self,
        now: i64,
        work: impl FnOnce(&mut Tx<'_>) -> Fallible<T>,
    ) -> Result<T, String> {
        let mut after = Vec::new();
        let ids: &dyn Ids = &*self.deps.ids;
        let result = self.deps.writer.write(|transaction| {
            let mut tx = Tx {
                connection: transaction,
                ids,
                now,
                after: &mut after,
            };
            work(&mut tx)
        });
        if result.is_ok() {
            self.apply(after);
        }
        result
    }

    /// Tells what committed writes owe: pushes to the backend, announcements on the bus.
    pub(crate) fn apply(&self, after: Vec<After>) {
        for owed in after {
            match owed {
                After::Push { channel, payload } => self.deps.writer.push(&channel, payload),
                After::Announce(announcement) => {
                    if let Some(core) = self.core.upgrade() {
                        core.bus.announce(&announcement);
                    }
                }
            }
        }
    }

    /// `isProjectReplica(db, projectId)`, asked of the backend, which holds the answer in memory.
    /// `None` when it could not be asked: the job is passed over this tick, as a job whose
    /// project is the record's is.
    pub(crate) async fn replica(&self, project: Option<&str>) -> Option<bool> {
        match self
            .deps
            .writer
            .ask("isProjectReplica", json!({ "projectId": project }))
            .await
        {
            Ok(Value::Bool(replica)) => Some(replica),
            Ok(_) => Some(false),
            Err(error) => {
                eprintln!(
                    "[eo-core] jobs could not ask whether a project is the record's: {error}"
                );
                None
            }
        }
    }
}

impl Subsystem for Jobs {
    fn call(&self, _core: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        match method {
            // A channel the core answers with the scheduler's own firing (rust/W8.md C3).
            "answer" => {
                let channel = args.get("channel").and_then(Value::as_str).unwrap_or("");
                if !run_now::CHANNELS.contains(&channel) && channel != placement::CHANNEL {
                    return Some(Box::pin(std::future::ready(Err(
                        crate::core::actor::no_such_method(&format!(
                            "core.{NAME}.answer {channel}"
                        )),
                    ))));
                }
                let jobs = self.me.upgrade()?;
                let payload = args.get("payload").cloned();
                if channel == placement::CHANNEL {
                    return Some(Box::pin(async move {
                        Ok(placement::answer(jobs, payload).await)
                    }));
                }
                if channel == "jobs:testEvent" {
                    return Some(Box::pin(async move {
                        Ok(test_event::answer(jobs, payload).await)
                    }));
                }
                Some(Box::pin(
                    async move { Ok(run_now::answer(jobs, payload).await) },
                ))
            }
            // "Run it now" on a skip's message, where no backend is spawned (rust/W8.md LF-2).
            "answerSkip" => {
                let jobs = self.me.upgrade()?;
                let message = args.get("message").cloned().unwrap_or(Value::Null);
                Some(Box::pin(async move { jobs.answer_skip(&message).await }))
            }
            // A ported save's question (rust/W8.md LE-1, `Writer::reach`).
            "placementRefusal" => {
                let jobs = self.me.upgrade()?;
                let job = placement::placed_job_of(&args);
                Some(Box::pin(async move {
                    let machine = placement::OnTheCore(jobs.core.clone());
                    let refusal = jobs.placement_refusal(job, &machine).await?;
                    Ok(refusal.map_or(Value::Null, Value::String))
                }))
            }
            "kickWatch" => {
                self.kick_watch();
                Some(Box::pin(std::future::ready(Ok(Value::Null))))
            }
            // The quit's (rust/W8.md D1).
            "stopWatches" => {
                self.stop_watches();
                Some(Box::pin(std::future::ready(Ok(Value::Null))))
            }
            "stopScheduler" => {
                self.stop_scheduler();
                Some(Box::pin(std::future::ready(Ok(Value::Null))))
            }
            _ => None,
        }
    }
}
