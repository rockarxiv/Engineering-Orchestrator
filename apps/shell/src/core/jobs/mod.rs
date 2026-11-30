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
//! - **The module launcher** ([`module_host`]): the seam a check runs through.
//!
//! Every read a write depends on is inside that write's `BEGIN IMMEDIATE` transaction
//! ([`Writer::write`]), because the backend writes the same rows from `jobs:runNow`,
//! `jobs:testEvent`, `jobs:resume` and `jobs:pause` (rust/CORE.md §2's pairs: a firing's
//! occurrence against the sweep's newest-occurrence read; a held event against its release).
//! What the writes owe the rest of EO crosses the link after they commit: pushes as `pushed`
//! (`messages:changed`, a watch filing's `items:changed`), and announcements through the core's
//! bus as `effect`s (`commentPosted` for a payload's note, `stateChanged` for a watch filing).
//!
//! What this does not do yet, and so where it differs from the backend (each is the reason the
//! default stays off, `owns.rs`):
//!
//! - **A module host.** Starting `node moduleHost.mjs` with descriptors 3–6 open is
//!   `eo-process`'s to do and it cannot yet ([`module_host`]); until it can, a watch check fails
//!   as the backend's does with no host configured, and is retried on the watch's backoff.
//! - **Module entry rules.** A pipeline whose entry has a `module` rule for what a job files is
//!   refused at the door ("nothing here waits for a module"), where the backend runs the check
//!   first (`catchUpEntryVerdicts`, `jobEntryVerdicts`).
//! - **A finding's existing branch, and a repository named by forge path.** The developer pack's
//!   branch check and a repository's git remote are not read here: a finding naming a branch is
//!   refused, and one naming a repository is matched by name only.
//! - **The local day of `{{date}}`** is read from `TZ` or `/etc/localtime`, which is how V8 finds
//!   it on Linux and macOS; elsewhere it is UTC.

pub mod fire;
pub mod interval;
pub mod item;
pub mod module_host;
pub mod rows;
pub mod schedule;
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
        Rc::new(Self {
            deps,
            core: Rc::downgrade(core),
            scheduler: RefCell::new(None),
            watch: RefCell::new(None),
            watch_pending: Cell::new(false),
        })
    }

    /// `startJobScheduler` and `startWatchIntake`: both loops, ticking now and every interval.
    pub fn start(self: &Rc<Self>) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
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
            let caught = self.write_at(now, |tx| {
                let Some(job) = rows::get_job(tx.connection, &job.id)? else {
                    return Ok(schedule::CaughtUp::default());
                };
                if job.deleted() || rows::adopting(tx.connection, &job)? {
                    return Ok(schedule::CaughtUp::default());
                }
                schedule::catch_up_job(tx, &job, false)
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
            for held in self.read(|c| rows::held_events(c, &job_id))? {
                let filed = self.write_at(now, |tx| {
                    let Some(job) = rows::get_job(tx.connection, &job_id)? else {
                        return Ok(webhook::Filed::Stopped);
                    };
                    webhook::release_one(tx, &job, replica, &held, told_owner_of_repository)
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
    fn call(&self, _core: &Rc<Core>, method: &str, _args: Value) -> Option<LocalAnswer> {
        match method {
            "kickWatch" => {
                self.kick_watch();
                Some(Box::pin(std::future::ready(Ok(Value::Null))))
            }
            _ => None,
        }
    }
}
