//! The core's channel handlers (rust/W7D.md, S13a; rust/CORE.md, the W7 row's "handlers of the
//! 51 + 14 channels"): the contract channels whose TypeScript handlers name the engine, answered
//! on the core's actor once the core owns `core`.
//!
//! Dark. [`register`] puts them on the router only when the core owns `core`, and nothing owns it
//! yet: the spine (S5) installs the [`Channels`] subsystem with the supervisor it builds and adds
//! the router line beside `view`'s, `runtimes`' and `mcp`'s in `shell.rs` and `core/host.rs`.
//! Until then every one of these channels is the backend's, as today.
//!
//! Part 1 (this module) ports the run and engine controls and the holds of
//! `ipc/domainCommands.ts`, the consolidator's door of `ipc/memoryCommands.ts`, and the project
//! archive of `ipc/archiveProjectCommand.ts`, and the agent removals of `ipc/configCommands.ts`:
//!
//! - `runs:cancel` — `cancelRun`: the supervisor's `cancelRun(runId)` with no cancellation, a
//!   person asking for the stop and nothing else (EO-175).
//! - `engine:pause`, `engine:resume`, `engine:status` — the person's pause preference
//!   (`engine.paused`, `engineActivity.ts`) written or forgotten, then the supervisor paused or
//!   resumed, and its `isPaused`, `activeRunCount` and `finishingRunCount`, which the contract
//!   holds to a boolean and two non-negative integers.
//! - `items:hold` and `items:resume` — `holdItem` and `resumeHeldItem`: `getItem` (a throw for an
//!   item that is gone), the run in flight from the runs table and, for a hold, the item lock;
//!   the refusal unless the person confirms; the person's words first; `cancelRun(…, "superseded")`;
//!   `held_at`; for a resume the stop a person left cleared (`clearStop`) and the outlook asked of
//!   the supervisor (`dispatchBlockerFor`, `resumeOutlook`); EO's note; `notifyStateChange`; and
//!   `items:changed`.
//! - `memory:consolidateNow` — `consolidateNowCommand`: the supervisor's consolidator answers,
//!   held to `MemoryConsolidateNowResultSchema` (its unknown keys dropped, anything else an error).
//! - `projects:archive` and `projects:restore` — `archiveProjectCommand` and
//!   `restoreProjectCommand` (EO-347): the refusals, the preview's facts (`unfinishedCount` by each
//!   item's own version and each container's live children, the items an agent is on), then in
//!   one transaction the column and the window moved off the project, each run stopped as
//!   `superseded` with its stop cleared and `stoppedByArchiveNote` on its item,
//!   `notifyStateChange`, and the registration's `config:changed` and `items:changed`.
//! - `agents:archive` and `agents:delete` — `archiveAgentCommand` and `deleteAgentCommand`
//!   (`ipc/configCommands.ts`, EO-350, EO-876): `agentRemovalImpact` (the steps naming the agent on
//!   the current graph and on older versions still in use, `ported::agents_writes`'
//!   `stepsNamingAgents`; its runs in flight; the last system agent), the refusal while a step
//!   names it, the preview, then each run stopped as `superseded` and a row nothing drives
//!   written `cancelled`, the archive stamp or `deleteAgent`'s tombstone, and the registration's
//!   `runs:changed`, `items:changed` and `config:changed`.
//!
//! What they need of the running supervisor is [`live::LiveSupervisor`]; its [`live::Unwired`]
//! panics with the method's name until S5 wires it. Everything else is W7a's store, S3's repo and
//! S1's helpers. Parity is per channel: `apps/desktop/src/main/shell/ported.coreChannels.test.ts`
//! records `tests/fixtures/ported-core-channels.json` through the real handlers with a stand-in
//! supervisor whose every call is kept as a table, and `tests/ported/core_channels.rs` replays it.
//!
//! Part 2 adds `items:decide` ([`decide`]: the human step's result resolved by the route, the
//! system agent standing in on a trial item, a suggestion sent back to its author; approving a
//! suggestion is not answered), and `items:delete` and `projects:delete` ([`removals`]: answered
//! later, since what the developer pack and Jira must do — the checkouts, the reference
//! checkouts, the mirrored issues — is asked of the backend over `call pack.items.*`, the pack
//! the supervisor asks; the rows, including the one event-log delete invariant 3 allows, and
//! the files are the core's).
//!
//! Left with the backend, none of them reaching the loop but by `notifyStateChange` (the
//! RemoteEngine's `effect stateChanged`) or the supervisor's own live calls: `comments:post`
//! (files by path, `resumeItem`/`steerRun` as `core.supervisor.*` calls), `work:submitItem`,
//! `work:submitPlan`, `jobs:runNow`, `jobs:testEvent`, `pipeline:save`, `jira:import`,
//! `gallery:openFirstItemChat`, `costs:getDaily`, `repositoryIntelligence:setConfig`; S12c's
//! `sections:publish`; S13b's `assistCommands.ts` and `scenarioCommands.ts`. Still reaching the
//! engine from Node: `repositoryIntelligence`'s index channels (the item lock and `cancelRun`,
//! with the indexer the developer pack's) and the record's `record:work` (`offerWork`, S12).

pub mod checks;
pub mod commands;
pub mod decide;
pub mod live;
pub mod moves;
pub mod removals;

use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::actor::{Core, CoreHandle, Install, LocalAnswer, Subsystem, no_such_method};
use super::owns::RustOwns;
use super::store::{Outcome, Store, Thrown};
use super::supervisor::seams::{LocalFuture, Pack};
use crate::ported::{check_void, ok, refused};
use crate::router::{Answer, Request, Router};
use live::LiveSupervisor;

/// The subsystem's name: `core.channels.answer`.
pub const NAME: &str = "channels";

/// What must own the loop for these channels to be answered here (`owns::CORE`).
pub const OWNER: &str = "core";

/// The channels these parts answer.
pub const CHANNELS: [&str; 17] = [
    "runs:cancel",
    "engine:pause",
    "engine:resume",
    "engine:status",
    "items:hold",
    "items:resume",
    "memory:consolidateNow",
    "projects:archive",
    "projects:restore",
    "agents:archive",
    "agents:delete",
    "items:move",
    "items:moveToVersion",
    "memory:consolidations",
    "items:decide",
    "items:delete",
    "projects:delete",
];

/// The handlers, on the core's actor: the store and the running supervisor.
pub struct Channels {
    store: Rc<Store>,
    supervisor: Rc<dyn LiveSupervisor>,
    doors: Rc<dyn live::Doors>,
    /// The developer pack and Jira, for what a delete asks of them (`call pack.items.*`).
    pack: Rc<dyn Pack>,
}

/// `handleIpcRequest`'s answer to a handler that threw, or to an answer that broke its own
/// contract, in the packaged build's words.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

/// A JavaScript number the contract holds to `z.number().int().nonnegative()`.
fn count(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|number| number >= 0.0 && number.fract() == 0.0)
}

/// `EngineStatusSchema`.
fn engine_status(answer: Value) -> Outcome<Value> {
    let fine = answer.get("paused").is_some_and(Value::is_boolean)
        && answer.get("activeRunCount").is_some_and(count)
        && answer.get("finishingRunCount").is_some_and(count);
    if fine {
        Ok(answer)
    } else {
        Err(Thrown(
            "the answer fails its own schema (EngineStatusSchema)".into(),
        ))
    }
}

/// `MemoryConsolidateNowResultSchema`: a discriminated union on `outcome`, each variant's own
/// keys kept and the rest dropped.
fn consolidate_now_result(answer: Value) -> Outcome<Value> {
    let fails =
        || Thrown("the answer fails its own schema (MemoryConsolidateNowResultSchema)".into());
    let one_of = |key: &str, options: &[&str]| -> Option<Value> {
        answer
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| options.contains(value))
            .map(|value| Value::String(value.to_owned()))
    };
    let (outcome, extra): (&str, Option<(&str, &[&str])>) =
        match answer.get("outcome").and_then(Value::as_str) {
            Some("started") => ("started", None),
            Some("queued") => ("queued", Some(("behind", &["pipeline", "consolidation"]))),
            Some("already") => ("already", Some(("state", &["queued", "running"]))),
            Some("refused") => (
                "refused",
                Some((
                    "reason",
                    &[
                        "paused",
                        "no_agent_entries",
                        "unknown_scope",
                        "held_by_record",
                        "unavailable",
                    ],
                )),
            ),
            _ => return Err(fails()),
        };
    let mut kept = Map::new();
    kept.insert("outcome".into(), Value::String(outcome.into()));
    if let Some((key, options)) = extra {
        kept.insert(key.into(), one_of(key, options).ok_or_else(fails)?);
    }
    let message = answer
        .get("message")
        .filter(|message| message.is_string())
        .ok_or_else(fails)?;
    kept.insert("message".into(), message.clone());
    Ok(Value::Object(kept))
}

impl Channels {
    pub fn new(store: Store, supervisor: Rc<dyn LiveSupervisor>) -> Self {
        Self {
            store: Rc::new(store),
            supervisor,
            doors: Rc::new(live::Unwired),
            pack: Rc::new(super::supervisor::seams::Unwired),
        }
    }

    /// The same handlers, asking the pack through `pack`.
    #[must_use]
    pub fn with_pack(mut self, pack: Rc<dyn Pack>) -> Self {
        self.pack = pack;
        self
    }

    /// Any channel this part holds, answered when its answer comes: the ones that ask the pack
    /// ([`removals`]) later, every other at once.
    pub fn answer_later(
        &self,
        channel: &str,
        payload: Option<&Value>,
    ) -> Option<LocalFuture<Value>> {
        let removal = || removals::Removal {
            store: Rc::clone(&self.store),
            supervisor: Rc::clone(&self.supervisor),
            pack: Rc::clone(&self.pack),
        };
        let later: Result<LocalFuture<Outcome<Value>>, Vec<String>> = match channel {
            "items:delete" => {
                checks::delete_item(payload).map(|input| removals::delete_item(removal(), input))
            }
            "projects:delete" => checks::archive(payload).map(|(project_id, confirm)| {
                removals::delete_project(removal(), project_id, confirm)
            }),
            _ => {
                return self
                    .answer(channel, payload)
                    .map(|answer| Box::pin(std::future::ready(answer)) as LocalFuture<Value>);
            }
        };
        let channel = channel.to_owned();
        Some(match later {
            Err(issues) => Box::pin(std::future::ready(refused(&channel, issues))),
            Ok(answering) => Box::pin(async move {
                match answering.await {
                    Ok(data) => ok(data),
                    Err(Thrown(error)) => internal_error(&channel, &error),
                }
            }),
        })
    }

    /// The same handlers, reaching modules and the record through `doors`.
    #[must_use]
    pub fn with_doors(mut self, doors: Rc<dyn live::Doors>) -> Self {
        self.doors = doors;
        self
    }

    /// `channel`'s answer to `payload` (`None` is no payload at all), in the `IpcResult` envelope,
    /// as `handleIpcRequest` answers it; `None` for a channel this part does not hold.
    pub fn answer(&self, channel: &str, payload: Option<&Value>) -> Option<Value> {
        let store = self.store.as_ref();
        let supervisor = self.supervisor.as_ref();
        let doors = self.doors.as_ref();
        let answered: Result<Outcome<Value>, Vec<String>> = match channel {
            "runs:cancel" => {
                checks::run_id(payload).map(|run_id| commands::cancel_run(supervisor, &run_id))
            }
            "engine:pause" => checks::pause(payload).map(|cancel| {
                commands::pause_engine(store, supervisor, cancel).and_then(engine_status)
            }),
            "engine:resume" => check_void(payload)
                .map(|()| commands::resume_engine(store, supervisor).and_then(engine_status)),
            "engine:status" => {
                check_void(payload).map(|()| commands::status(supervisor).and_then(engine_status))
            }
            "items:hold" => {
                checks::hold(payload).map(|hold| commands::hold_item(store, supervisor, &hold))
            }
            "items:resume" => checks::resume(payload).map(|(item_id, cancel)| {
                commands::resume_held_item(store, supervisor, &item_id, cancel)
            }),
            "memory:consolidateNow" => checks::consolidate_now(payload).map(|scope| {
                commands::consolidate_now(supervisor, &scope).and_then(consolidate_now_result)
            }),
            "projects:archive" => checks::archive(payload).map(|(project_id, confirm)| {
                commands::archive_project(store, supervisor, &project_id, confirm)
            }),
            "projects:restore" => checks::restore(payload)
                .map(|project_id| commands::restore_project(store, supervisor, &project_id)),
            "agents:archive" => checks::agent_removal(payload)
                .map(|(id, confirm)| commands::archive_agent(store, supervisor, &id, confirm)),
            "agents:delete" => checks::agent_removal(payload)
                .map(|(id, confirm)| commands::delete_agent(store, supervisor, &id, confirm)),
            "items:move" => checks::move_item(payload)
                .map(|input| moves::move_item(store, supervisor, doors, &input)),
            "items:moveToVersion" => checks::move_to_version(payload)
                .map(|input| moves::move_item_to_version(store, supervisor, doors, &input)),
            "memory:consolidations" => checks::consolidate_now(payload)
                .map(|scope| commands::memory_consolidations(store, supervisor, doors, &scope)),
            "items:decide" => checks::decide(payload)
                .map(|input| decide::decide_item(store, supervisor, doors, &input)),
            _ => return None,
        };
        Some(match answered {
            Err(issues) => refused(channel, issues),
            Ok(Ok(data)) => ok(data),
            Ok(Err(Thrown(error))) => internal_error(channel, &error),
        })
    }
}

impl Subsystem for Channels {
    /// `core.channels.answer({ channel, payload? })`: the envelope, as a window's call gets it.
    fn call(&self, _: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        if method != "answer" {
            return None;
        }
        let channel = args.get("channel").and_then(Value::as_str).unwrap_or("");
        let Some(answering) = self.answer_later(channel, args.get("payload")) else {
            let missing = no_such_method(&format!("core.{NAME}.answer {channel}"));
            return Some(Box::pin(std::future::ready(Err(missing))));
        };
        Some(Box::pin(async move { Ok(answering.await) }))
    }
}

/// How S5 installs the handlers on the actor: `make` builds them once the core exists, with the
/// store and the supervisor it has made there.
pub fn install(make: impl FnOnce(&Rc<Core>) -> Channels + Send + 'static) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |core: &Rc<Core>| Rc::new(make(core)) as Rc<dyn Subsystem>),
    )
}

/// The channels on the router, answered on the actor, when the core owns `core`; the router
/// unchanged otherwise.
pub fn register(router: Router, owns: &RustOwns, core: &CoreHandle) -> Router {
    if !owns.has(OWNER) {
        return router;
    }
    let mut router = router;
    for channel in CHANNELS {
        let core = core.clone();
        router = router.with(channel, move |request: Request| -> Answer {
            let mut args = Map::new();
            args.insert("channel".into(), Value::String(request.channel.clone()));
            if let Some(payload) = request.payload {
                args.insert("payload".into(), payload);
            }
            let answer = core.call(&format!("core.{NAME}.answer"), Value::Object(args));
            let channel = request.channel;
            Box::pin(async move {
                match answer.await {
                    Ok(answer) => answer,
                    Err(error) => internal_error(&channel, &error),
                }
            })
        });
    }
    router
}

#[cfg(test)]
mod tests;
