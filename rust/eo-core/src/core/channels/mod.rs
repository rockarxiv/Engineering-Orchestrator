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
//! records `apps/shell/tests/fixtures/ported-core-channels.json` through the real handlers with a stand-in
//! supervisor whose every call is kept as a table, and `apps/shell/tests/ported/core_channels.rs` replays it.
//!
//! Part 2 adds `items:decide` ([`decide`]: the human step's result resolved by the route, the
//! system agent standing in on a trial item, a suggestion sent back to its author; approving a
//! suggestion is not answered), and `items:delete` and `projects:delete` ([`removals`]: answered
//! later, since what the developer pack and Jira must do — the checkouts, the reference
//! checkouts, the mirrored issues — is asked of the backend over `call pack.items.*`, the pack
//! the supervisor asks; the rows, including the one event-log delete invariant 3 allows, and
//! the files are the core's).
//!
//! S13b adds the assistant's and a module's scenario chat's channels that stop a turn or remove a
//! chat ([`conversations`]: `assist:stop`, `assist:clear`, `assist:send`, `assist:remove`,
//! `assist:removeMany`, `scenario:clear`, `scenario:send`), answered later: the run, the waiting
//! requests, EO's notes, the deletion (and the trials it discards) are the core's, while the
//! rooms and the views are asked of the backend over `call pack.assist.*` and
//! `call pack.scenario.*`. And `core.channels.discardTrial`, which the backend's own handlers
//! (Approve design, the publish card, a person's Discard on a stop) ask, since the runs a
//! discard stops are the core's. Their nudges, as every channel's, go through the core's bus
//! (`Bus::state_changed`), which has each observed as the handlers' were (rust/W7D.md, F1).
//!
//! W8 C3 adds `comments:post` ([`comments`]: a person's comment, its files by id and by path,
//! the system agent standing in on a trial item, its delivery into the running turn, the answer
//! to a stop on testing a draft, and the parked run resumed, all on the core's supervisor), and,
//! where the Rust packs answer (`pack-developer`), `settings:get` ([`settings`]: the core's
//! settings with each pack's fields asked through `Pack::settings`) and `settings:set` (the same
//! with each pack's fields written through `Pack::settings_write`). C3's rest adds `jobs:runNow`,
//! answered by the job scheduler where the core owns `jobs` too (`super::jobs::run_now`), and
//! W8 LC-2 `jobs:testEvent` beside it (`super::jobs::test_event`) and, where the core owns
//! `runtimes` too, `jobs:placement` (`super::jobs::placement`).
//!
//! Left with the backend, none of them reaching the loop but by `notifyStateChange` (the
//! RemoteEngine's `effect stateChanged`) or the supervisor's own live calls (`work:submitItem`
//! and `work:submitPlan` are the core's since rust/W8.md LA-1, [`making`]):
//! `pipeline:save` (`jira:import` is the developer pack's since W8 LD-2),
//! `gallery:openFirstItemChat`, `costs:getDaily`, `repositoryIntelligence:setConfig`; S12c's
//! `sections:publish`; the rest of `assistCommands.ts` and `scenarioCommands.ts` (a trial's
//! discard asked of the core). Still reaching the engine from Node: `repositoryIntelligence`'s
//! index channels (the item lock and `cancelRun`, with the indexer the developer pack's) and the
//! record's `record:work` (`offerWork`, S12).

pub mod assist_answers;
pub mod assist_approve;
pub mod assist_cards;
pub mod assist_presses;
pub mod assist_publish;
pub mod assist_view;
pub mod backends;
pub mod checks;
pub mod commands;
pub mod comments;
pub mod conversations;
pub mod current_view;
pub mod decide;
pub mod entry;
pub mod gallery;
pub mod identity;
pub mod indexes;
pub mod item_brief;
pub mod item_update;
pub mod live;
pub mod making;
pub mod modules;
pub mod moves;
pub mod pipelines;
pub mod projects;
pub mod record;
pub mod record_work;
pub mod records;
pub mod removals;
pub mod settings;
pub mod transfer;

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

/// `items:assign`, answered here only where no backend is spawned ([`register_assign_without_backend`]).
pub const ASSIGN: &str = "items:assign";

/// W8: `items:assign` whole where no backend is spawned. `items_writes` answers it everywhere but
/// for a replica's colleague this machine has no row for, which `knowAssignee` must first look up
/// on the organisation's list; here that is asked on the core's actor, over its sign-in, before
/// the same `assignItem`.
pub fn register_assign_without_backend(
    router: crate::router::Router,
    owns: &crate::core::owns::RustOwns,
    core: &crate::core::actor::CoreHandle,
) -> crate::router::Router {
    if !owns.has(OWNER) {
        return router;
    }
    let core = core.clone();
    router.with(
        ASSIGN,
        move |request: crate::router::Request| -> crate::router::Answer {
            let mut args = serde_json::Map::new();
            args.insert("channel".into(), Value::String(request.channel.clone()));
            if let Some(payload) = request.payload {
                args.insert("payload".into(), payload);
            }
            let answer = core.call(&format!("core.{NAME}.answer"), Value::Object(args));
            Box::pin(async move {
                match answer.await {
                    Ok(answer) => answer,
                    Err(error) => {
                        eprintln!("[eo-core] {ASSIGN} could not be answered: {error}");
                        serde_json::json!({ "ok": false, "error": { "message": "Internal error" } })
                    }
                }
            })
        },
    )
}

/// The channels these parts answer.
pub const CHANNELS: [&str; 29] = [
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
    "assist:stop",
    "assist:clear",
    "assist:send",
    "assist:remove",
    "assist:removeMany",
    "scenario:clear",
    "scenario:send",
    "repositoryIntelligence:initializeRepositoryIndex",
    "repositoryIntelligence:syncRepositoryIndex",
    "repositoryIntelligence:rebuildRepositoryIndex",
    "record:work",
    "comments:post",
];

/// The handlers, on the core's actor: the store and the running supervisor.
pub struct Channels {
    store: Rc<Store>,
    supervisor: Rc<dyn LiveSupervisor>,
    doors: Rc<dyn live::Doors>,
    /// The developer pack and Jira, for what a delete asks of them (`call pack.items.*`).
    pack: Rc<dyn Pack>,
    /// The machine's dialogs and windows (W8 C2's files), asked as the shell answers them.
    machine: std::sync::Arc<dyn super::machine::Machine>,
    /// The module catalogue's test runner and module host (W8 C5).
    modules: Rc<modules::Modules>,
    /// The gallery's seams and the cards it last listed (W8 C6).
    gallery: Rc<gallery::Held>,
    /// The creation door's module checks, where this core can run them (W8 LA-1).
    entry_checker: Option<super::jobs::entry::EntryChecker>,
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
        let store = Rc::new(store);
        // No module host until one is given (`with_module_host`): every run says so.
        let modules = Rc::new(modules::Modules {
            store: Rc::clone(&store),
            tests: modules::runner::ModuleTests::new(
                Rc::clone(&store),
                None,
                std::sync::Arc::new(super::timers::TokioTimers),
                None,
            ),
            host: None,
        });
        Self {
            modules,
            store,
            supervisor,
            doors: Rc::new(live::Unwired),
            pack: Rc::new(super::supervisor::seams::Unwired),
            machine: std::sync::Arc::new(super::machine::NoMachine),
            gallery: Rc::new(gallery::Held::default()),
            entry_checker: None,
        }
    }

    /// The same handlers, the creation door's module checks run by `checker` (W8 LA-1).
    #[must_use]
    pub fn with_entry_checker(mut self, checker: Option<super::jobs::entry::EntryChecker>) -> Self {
        self.entry_checker = checker;
        self
    }

    /// The same handlers, asking the machine's dialogs through `machine` (W8 C2).
    #[must_use]
    pub fn with_machine(mut self, machine: std::sync::Arc<dyn super::machine::Machine>) -> Self {
        self.machine = machine;
        self
    }

    /// The same handlers, the module catalogue's tests run on `host` (W8 C5), on `timers`, the
    /// core held busy while they run.
    #[must_use]
    pub fn with_module_host(
        mut self,
        host: Option<super::jobs::module_host::ModuleHost>,
        timers: std::sync::Arc<dyn super::timers::Timers>,
        core: Option<std::rc::Weak<Core>>,
    ) -> Self {
        // What a save beside these channels judges a module entry rule by (W8 LC-1).
        pipelines::save::set_installed_module_host(Some(host.is_some()));
        let launcher = host.as_ref().map(|host| super::jobs::run_module::Launcher {
            node: host.command().node.clone(),
            host_path: host.command().host_path.clone(),
            host_env: vec![("ELECTRON_RUN_AS_NODE".to_owned(), "1".to_owned())],
            items: None,
        });
        self.modules = Rc::new(modules::Modules {
            store: Rc::clone(&self.store),
            tests: modules::runner::ModuleTests::new(
                Rc::clone(&self.store),
                launcher,
                timers,
                core,
            ),
            host,
        });
        self
    }

    /// The same handlers, the gallery asking the machine through `seams` (W8 C6).
    #[must_use]
    pub fn with_gallery(mut self, seams: Rc<dyn gallery::Seams>) -> Self {
        self.gallery = Rc::new(gallery::Held::new(seams));
        self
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
            "assist:stop" => checks::one_string(payload, "conversationId")
                .map(|id| conversations::stop(removal(), id)),
            "assist:clear" => check_void(payload).map(|()| conversations::clear(removal())),
            "assist:send" => checks::assist_send(payload)
                .map(|input| conversations::send(removal(), input, false)),
            "assist:remove" => checks::one_string(payload, "conversationId")
                .map(|id| conversations::remove(removal(), id)),
            "assist:removeMany" => checks::conversation_ids(payload)
                .map(|ids| conversations::remove_many(removal(), ids)),
            "scenario:clear" => checks::one_string(payload, "moduleId")
                .map(|id| conversations::clear_scenario(removal(), id)),
            "scenario:send" => checks::scenario_send(payload)
                .map(|input| conversations::send(removal(), input, true)),
            "repositoryIntelligence:initializeRepositoryIndex"
            | "repositoryIntelligence:syncRepositoryIndex"
            | "repositoryIntelligence:rebuildRepositoryIndex" => {
                let verb = indexes::verb_of(channel).unwrap_or("update");
                checks::index_ref(payload).map(|id| indexes::act(removal(), id, verb))
            }
            "record:work" => checks::record_work(payload)
                .map(|input| record_work::serve_work(Rc::clone(&self.supervisor), input)),
            "comments:post" => {
                comments::check(payload).map(|input| comments::post(removal(), input))
            }
            "settings:get" => check_void(payload).map(|()| {
                let packs: Vec<&dyn crate::pack::Pack> =
                    crate::pack::installed().iter().map(AsRef::as_ref).collect();
                settings::read(Rc::clone(&self.store), &packs)
            }),
            "settings:set" => {
                let packs: Vec<&dyn crate::pack::Pack> =
                    crate::pack::installed().iter().map(AsRef::as_ref).collect();
                settings::check_write(payload, &packs)
                    .map(|input| settings::write(Rc::clone(&self.store), input, &packs))
            }
            // A moved project's consolidations are its organisation's record's, asked over HTTP.
            "memory:consolidations" => checks::consolidate_now(payload).map(|scope| {
                let store = Rc::clone(&self.store);
                let supervisor = Rc::clone(&self.supervisor);
                let doors = Rc::clone(&self.doors);
                Box::pin(async move {
                    commands::memory_consolidations(
                        &store,
                        supervisor.as_ref(),
                        doors.as_ref(),
                        &scope,
                    )
                    .await
                }) as LocalFuture<Outcome<Value>>
            }),
            // Run until the destination's module entry rules have their verdicts (EO-736).
            "items:move" => checks::move_item(payload).map(|input| {
                let input = Rc::new(input);
                let supervisor = Rc::clone(&self.supervisor);
                let store = Rc::clone(&self.store);
                self.with_entry_checks(move |doors| {
                        let input = Rc::clone(&input);
                        let supervisor = Rc::clone(&supervisor);
                        let store = Rc::clone(&store);
                        async move {
                            moves::move_item(&store, supervisor.as_ref(), doors.as_ref(), &input)
                        }
                    })
            }),
            "items:decide" => checks::decide(payload).map(|input| {
                let input = Rc::new(input);
                let supervisor = Rc::clone(&self.supervisor);
                let store = Rc::clone(&self.store);
                let pack = Rc::clone(&self.pack);
                self.with_entry_checks(move |doors| {
                    let input = Rc::clone(&input);
                    let supervisor = Rc::clone(&supervisor);
                    let store = Rc::clone(&store);
                    let pack = Rc::clone(&pack);
                    async move {
                        decide::decide_item(
                            &store,
                            supervisor.as_ref(),
                            doors.as_ref(),
                            pack.as_ref(),
                            &input,
                        )
                        .await
                    }
                })
            }),
            // W8 LF-2: `items:update` whole, where `routes.rs` sends it here (no backend is
            // spawned); a pack's field the pack cannot read handed back whole.
            item_update::CHANNEL => {
                let editing = item_update::Editing {
                    store: Rc::clone(&self.store),
                    files: self.supervisor.attachments(),
                    record: Rc::new(item_update::InstalledRecord),
                    packs: crate::pack::installed().iter().map(AsRef::as_ref).collect(),
                };
                let answering = item_update::answer_later(editing, payload);
                let writer = Rc::clone(&self.store);
                let payload = payload.cloned();
                return Some(Box::pin(async move {
                    match answering.await {
                        item_update::Answered::Envelope(answer) => answer,
                        item_update::Answered::HandBack => {
                            writer
                                .writer()
                                .forward(crate::router::Request {
                                    window: "main".to_owned(),
                                    channel: item_update::CHANNEL.to_owned(),
                                    payload,
                                })
                                .await
                        }
                    }
                }));
            }
            // `items:assign`, where `routes.rs` sends it here (no backend is spawned):
            // `knowAssignee` on the core's sign-in, then `assignItem` (`items_writes`).
            ASSIGN => {
                let fields = payload.and_then(Value::as_object);
                let named = |key: &str| {
                    fields
                        .and_then(|fields| fields.get(key))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                };
                let store = Rc::clone(&self.store);
                let request = crate::router::Request {
                    window: "main".to_owned(),
                    channel: ASSIGN.to_owned(),
                    payload: payload.cloned(),
                };
                let (item_id, person_id) = (named("itemId"), named("personId"));
                return Some(Box::pin(async move {
                    // A payload zod refuses is refused by `assignItem`'s own checks.
                    if let (Some(item_id), Some(person_id)) = (item_id, person_id) {
                        let identity = identity::Identity::installed(Rc::clone(&store));
                        if let Err(error) = identity::people::know_assignee(
                            &store,
                            identity.as_ref(),
                            &item_id,
                            &person_id,
                        )
                        .await
                        {
                            eprintln!("[eo-core] {ASSIGN} could not be answered: {}", error.0);
                            return serde_json::json!({ "ok": false, "error": { "message": "Internal error" } });
                        }
                    }
                    let writer = std::sync::Arc::clone(store.writer());
                    crate::ported::items_writes::assign_known(&writer, request).await
                }));
            }
            // W8 LA-2: a pipeline's held template update and origin, on whichever record holds
            // them; a payload the reader cannot follow handed back whole.
            _ if pipelines::HELD_CHANNELS.contains(&channel) => {
                let answering = pipelines::answer_held(
                    Rc::clone(&self.store),
                    Rc::clone(&self.gallery),
                    channel,
                    payload,
                    Some(self.modules.host.is_some()),
                )?;
                let writer = Rc::clone(&self.store);
                let channel = channel.to_owned();
                let payload = payload.cloned();
                return Some(Box::pin(async move {
                    match answering.await {
                        pipelines::Answered::Envelope(answer) => answer,
                        pipelines::Answered::HandBack => {
                            writer
                                .writer()
                                .forward(crate::router::Request {
                                    window: "main".to_owned(),
                                    channel,
                                    payload,
                                })
                                .await
                        }
                    }
                }));
            }
            // W8 LD-2: a suggested change, sent from a desktop and filed on the record; a document
            // only the backend can judge handed back whole.
            _ if pipelines::suggesting::CHANNELS.contains(&channel) => {
                let answering = pipelines::suggesting::answer_later(
                    Rc::clone(&self.store),
                    Rc::new(pipelines::suggesting::SignedIn),
                    channel,
                    payload,
                )?;
                let writer = Rc::clone(&self.store);
                let channel = channel.to_owned();
                let payload = payload.cloned();
                return Some(Box::pin(async move {
                    match answering.await {
                        pipelines::suggesting::Answered::Envelope(answer) => answer,
                        pipelines::suggesting::Answered::HandBack => {
                            writer
                                .writer()
                                .forward(crate::router::Request {
                                    window: "main".to_owned(),
                                    channel,
                                    payload,
                                })
                                .await
                        }
                    }
                }));
            }
            // W8 C4a: divergence and the published sections, on the core's store; a section
            // whose document is the backend's handed back to it whole.
            _ if pipelines::CHANNELS.contains(&channel) => {
                return match pipelines::answer_with_host(
                    &self.store,
                    self.supervisor.as_ref(),
                    channel,
                    payload,
                    Some(self.modules.host.is_some()),
                )? {
                    pipelines::Answered::Envelope(answer) => {
                        Some(Box::pin(std::future::ready(answer)) as LocalFuture<Value>)
                    }
                    pipelines::Answered::HandBack => {
                        let forwarded = self.store.writer().forward(crate::router::Request {
                            window: "main".to_owned(),
                            channel: channel.to_owned(),
                            payload: payload.cloned(),
                        });
                        Some(Box::pin(forwarded) as LocalFuture<Value>)
                    }
                };
            }
            // W8 C1: identity, session and policy, over the device record's sign-in.
            _ if identity::CHANNELS.contains(&channel) => {
                let identity = identity::Identity::installed(Rc::clone(&self.store))?;
                return identity::answer(&identity, channel, payload);
            }
            // W8 C6: the gallery; what it does not judge handed back to the backend whole.
            _ if gallery::CHANNELS.contains(&channel) => {
                let answering = gallery::answer_later(
                    gallery::Gallery {
                        store: Rc::clone(&self.store),
                        pack: Rc::clone(&self.pack),
                        modules: Rc::clone(&self.modules),
                        held: Rc::clone(&self.gallery),
                    },
                    channel,
                    payload,
                )?;
                let writer = Rc::clone(&self.store);
                let channel = channel.to_owned();
                return Some(Box::pin(async move {
                    match answering.await {
                        gallery::Answered::Envelope(answer) => answer,
                        gallery::Answered::HandBack(payload) => {
                            writer
                                .writer()
                                .forward(crate::router::Request {
                                    window: "main".to_owned(),
                                    channel,
                                    payload,
                                })
                                .await
                        }
                    }
                }));
            }
            // W8 C7: a pipeline exported and imported; a document only the backend can judge
            // handed back whole.
            _ if transfer::CHANNELS.contains(&channel) => {
                let answering = transfer::answer_later(
                    transfer::Transfer {
                        store: Rc::clone(&self.store),
                        machine: std::sync::Arc::clone(&self.machine),
                        modules: Rc::clone(&self.modules),
                        gallery: Rc::clone(&self.gallery),
                    },
                    channel,
                    payload,
                )?;
                let writer = Rc::clone(&self.store);
                let channel = channel.to_owned();
                return Some(Box::pin(async move {
                    match answering.await {
                        gallery::Answered::Envelope(answer) => answer,
                        gallery::Answered::HandBack(payload) => {
                            writer
                                .writer()
                                .forward(crate::router::Request {
                                    window: "main".to_owned(),
                                    channel,
                                    payload,
                                })
                                .await
                        }
                    }
                }));
            }
            // W8 LA-1: work filed through the creation door.
            _ if making::CHANNELS.contains(&channel) => {
                let making = making::Making {
                    store: Rc::clone(&self.store),
                    supervisor: Rc::clone(&self.supervisor),
                    checker: self.entry_checker.clone(),
                };
                return making::answer_later(&making, channel, payload);
            }
            // W8 C2: records, memory and files.
            // W8 C5: the module catalogue.
            _ if modules::CHANNELS.contains(&channel) => {
                return modules::answer(&self.modules, channel, payload);
            }
            // W8 LB-1: a project made, and moved to the organisation's record.
            _ if projects::CHANNELS.contains(&channel) => {
                let handover = Rc::new(projects::DeviceHandover {
                    store: Rc::clone(&self.store),
                    supervisor: Rc::clone(&self.supervisor),
                });
                return projects::answer_later(Rc::clone(&self.store), handover, channel, payload);
            }
            // W8 C9: the record answering a device.
            _ if record::CHANNELS.contains(&channel) => {
                let record = record::Record {
                    store: Rc::clone(&self.store),
                    supervisor: Rc::clone(&self.supervisor),
                    doors: Rc::clone(&self.doors),
                    pack: Rc::clone(&self.pack),
                };
                return record::answer(&record, channel, payload);
            }
            // W8 LD-1: the decision's brief, its renderers asked of the pack the supervisor asks:
            // the Rust packs' under `pack-developer`, Node's packs' without it (W8 LE-2).
            _ if item_brief::CHANNELS.contains(&channel) => {
                return Some(item_brief::answer_with(
                    Rc::clone(&self.store),
                    payload,
                    Some(Rc::clone(&self.pack)),
                ));
            }
            _ if records::CHANNELS.contains(&channel) => {
                let records = records::Records {
                    store: Rc::clone(&self.store),
                    supervisor: Rc::clone(&self.supervisor),
                    pack: Rc::clone(&self.pack),
                    doors: Rc::clone(&self.doors),
                    machine: std::sync::Arc::clone(&self.machine),
                };
                return records::answer(&records, channel, payload);
            }
            _ => {
                return self
                    .answer(channel, payload)
                    .map(|answer| Box::pin(std::future::ready(answer)) as LocalFuture<Value>)
                    // A pack's own channel (rust/W8.md P1a), which `register` routes here only
                    // under `pack-developer`.
                    .or_else(|| {
                        crate::pack::installed()
                            .iter()
                            .find_map(|pack| pack.answer_channel(&self.store, channel, payload))
                    });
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

    /// `withModuleEntryChecks(db, door, body)` over this part's store, doors and pack.
    fn with_entry_checks<F, Fut>(&self, body: F) -> LocalFuture<Outcome<Value>>
    where
        F: Fn(Rc<entry::EntryDoors>) -> Fut + 'static,
        Fut: std::future::Future<Output = Outcome<Value>> + 'static,
    {
        Box::pin(entry::with_module_entry_checks(
            Rc::clone(&self.store),
            Rc::clone(&self.doors),
            Rc::clone(&self.pack),
            body,
        ))
    }

    /// `core.channels.discardTrial({ trialPipelineId })` (S13b): a trial pipeline discarded where
    /// the backend's handlers ask it (Approve design replacing a design under test, Publish on the
    /// publish card, a person's Discard on a stop), since the runs it stops are the core's.
    pub fn discard_trial(&self, trial_pipeline_id: String) -> LocalFuture<Outcome<Value>> {
        removals::discard_trial(
            removals::Removal {
                store: Rc::clone(&self.store),
                supervisor: Rc::clone(&self.supervisor),
                pack: Rc::clone(&self.pack),
            },
            trial_pipeline_id,
        )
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
            "items:moveToVersion" => checks::move_to_version(payload)
                .map(|input| moves::move_item_to_version(store, supervisor, doors, &input)),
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
        // The core's one module test runner, for a module saved by a press beside the view
        // (`assist:applyChange`, `scenario:apply`, rust/W8.md LA-3), so it queues where
        // `modules:*` do.
        if method == "scheduleModuleTests" {
            let Some(module_id) = args.get("moduleId").and_then(Value::as_str) else {
                return Some(Box::pin(std::future::ready(Err(
                    "core.channels.scheduleModuleTests needs a moduleId".to_owned(),
                ))));
            };
            let force = args.get("force") == Some(&Value::Bool(true));
            let scheduled = self
                .modules
                .tests
                .schedule(module_id, force)
                .map(|()| Value::Null)
                .map_err(|Thrown(error)| error);
            return Some(Box::pin(std::future::ready(scheduled)));
        }
        // The same runner's answer, awaited: the tests of a module the assistant's Approve and
        // publish or a trial's Publish judges (`assist_approve`, rust/W8.md LC-1).
        if method == "runModuleTests" {
            let Some(module_id) = args.get("moduleId").and_then(Value::as_str) else {
                return Some(Box::pin(std::future::ready(Err(
                    "core.channels.runModuleTests needs a moduleId".to_owned(),
                ))));
            };
            let running = self.modules.tests.run(module_id);
            return Some(Box::pin(async move { Ok(running.await) }));
        }
        if method == "discardTrial" {
            let Some(trial) = args.get("trialPipelineId").and_then(Value::as_str) else {
                return Some(Box::pin(std::future::ready(Err(
                    "core.channels.discardTrial needs a trialPipelineId".to_owned(),
                ))));
            };
            let discarding = self.discard_trial(trial.to_owned());
            return Some(Box::pin(async move {
                discarding.await.map_err(|Thrown(error)| error)
            }));
        }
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
    // The installed packs' own channels, answered on the actor under `pack-developer` (rust/W8.md
    // P1a), the same way as the core's.
    let packs: Vec<&'static str> = if owns.has(super::owns::PACK_DEVELOPER) {
        crate::pack::installed()
            .iter()
            .flat_map(|pack| pack.channels().iter().copied())
            // And the core's channels with a pack's fields (W8 C3's `settings:get`).
            .chain(settings::CHANNELS)
            .collect()
    } else {
        Vec::new()
    };
    for channel in CHANNELS
        .into_iter()
        .chain(identity::CHANNELS)
        .chain(records::CHANNELS)
        .chain(record::CHANNELS)
        .chain(pipelines::CHANNELS)
        .chain(pipelines::suggesting::CHANNELS)
        .chain(pipelines::HELD_CHANNELS)
        .chain(modules::CHANNELS)
        .chain(gallery::CHANNELS)
        .chain(transfer::CHANNELS)
        .chain(making::CHANNELS)
        .chain(projects::CHANNELS)
        // W8 LD-1's `items:brief`, its renderers the pack's the supervisor asks (W8 LE-2).
        .chain(item_brief::CHANNELS)
        .chain(packs)
    {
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
    // W8 C3's `jobs:runNow`, answered by the job scheduler where the core owns it too.
    super::jobs::run_now::register(router, owns, core)
}

#[cfg(test)]
mod tests;
