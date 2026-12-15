//! The supervisor as a subsystem of the core (`core.supervisor.*`), installed only when the core
//! owns `core` (rust/W7D.md, "The flip", step 1), with the channels that reach it (S13a's
//! `LiveSupervisor`, made real here).
//!
//! It is made with the core and started by the backend at the moment `startMain` would have
//! started its own engine (once the window is open, EO-793): `call core.supervisor.start` carries
//! where the backend keeps what a dispatch is prepared from (the `eo` server, the database, the
//! runtimes, the tool directories, the Codex homes, the secrets' directories). The backend's
//! `RemoteEngine` hands `notifyStateChange` over as the link's `effect stateChanged`, which the
//! supervisor hears on the bus.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use super::dispatch::NodeContextCache;
use super::run_supervisor::{Cancellation, CheckAuth, Options, Providers, Supervisor};
use super::seams::{LocalFuture, NodePack, Pack, Seams};
use crate::core::actor::{Core, Install, LocalAnswer, Subsystem};
use crate::core::bus::{Announcement, Kind};
use crate::core::channels::live::LiveSupervisor;
use crate::core::providers::client::{Launch, ProviderHostClient};
use crate::core::providers::engine::{ProviderCache, ProviderContext, SecretsHome};
use crate::core::store::{Announce, Fired, Store};
use crate::core::unported::Unported;
use crate::link::Keychain;
use crate::ported::write::{Pusher, Writer};

/// The subsystem's name: `core.supervisor.<method>`.
pub const NAME: &str = "supervisor";

/// What the supervisor is installed with.
pub struct Config {
    pub user_data: PathBuf,
    pub writer: Arc<Writer>,
    pub pusher: Arc<dyn Pusher>,
    pub keychain: Keychain,
    /// `rust/eo-provider-host`, as the shell finds it.
    pub provider_host: Option<PathBuf>,
    /// The module host a `module` step runs on (S8): the backend's Node and `moduleHost.mjs`, as
    /// a watch job's check runs on; none refuses every module step, saying so.
    pub module_host: Option<crate::core::jobs::module_host::ModuleHostCommand>,
    /// Whether this launch owns `pack-developer` (`core::owns::PACK_DEVELOPER`): what a pack
    /// contributes is then asked of the installed Rust pack, which answers what it has ported and
    /// asks Node's pack for the rest; otherwise of Node's pack, as before (rust/W8.md R1).
    pub rust_pack: bool,
}

thread_local! {
    /// The supervisor this thread's core installed, for the channels installed after it.
    static INSTALLED: RefCell<Option<Rc<Supervisor>>> = const { RefCell::new(None) };
    /// Its composition, for the Node context the core says itself (rust/W8.md LE-2).
    static COMPOSITION: RefCell<std::rc::Weak<super::composition::Composition>> =
        const { RefCell::new(std::rc::Weak::new()) };
}

/// The supervisor installed on this actor's thread, if any.
pub fn installed() -> Option<Rc<Supervisor>> {
    INSTALLED.with(|installed| installed.borrow().clone())
}

/// PROTOCOL.md's `node` as the composition installed on this thread says it (`engine.providerFacts`'
/// `node`, without asking the pack for the rest), if one is installed.
pub fn own_node_context() -> Option<Value> {
    COMPOSITION
        .with(|composition| composition.borrow().upgrade())
        .map(|composition| composition.own_node_context())
}

/// The core's bus, as the store announces to it.
struct CoreBus(std::rc::Weak<Core>);

impl Announce for CoreBus {
    fn held(&self) -> bool {
        self.0.upgrade().is_some_and(|core| core.bus.held())
    }

    fn hold(&self, work: &mut dyn FnMut()) {
        match self.0.upgrade() {
            Some(core) => core.bus.hold(work),
            None => work(),
        }
    }

    fn fired(&self, fired: &Fired) {
        if let Some(core) = self.0.upgrade() {
            Announce::fired(&core.bus, fired);
        }
    }
}

/// A store on the core's bus.
pub fn store_on(core: &Rc<Core>, writer: &Arc<Writer>) -> Store {
    Store::new(Arc::clone(writer), Rc::new(CoreBus(Rc::downgrade(core))))
}

/// Where `rust/eo-provider-host` is: `EO_PROVIDER_HOST`, else beside this binary, else the
/// bundle's (`resources`, rust/W8.md N1), else the workspace's own build.
pub fn provider_host_binary() -> Option<PathBuf> {
    let binary = if cfg!(windows) {
        "eo-provider-host.exe"
    } else {
        "eo-provider-host"
    };
    if let Some(named) = std::env::var_os("EO_PROVIDER_HOST") {
        let named = PathBuf::from(named);
        return named.exists().then_some(named);
    }
    // Beside this binary, unless that is a Cargo output directory (it holds `.fingerprint`):
    // there a provider host is whatever some other build last left, not the one this launch
    // ships with, and the `built` path below is the one a development run means.
    if let Ok(me) = std::env::current_exe()
        && let Some(directory) = me.parent()
        && !directory.join(".fingerprint").is_dir()
        && directory.join(binary).exists()
    {
        return Some(directory.join(binary));
    }
    if let Some(bundle) = crate::resources::bundle() {
        let packaged = bundle.provider_host();
        return packaged.exists().then_some(packaged);
    }
    // `rust/eo-provider-host` beside this crate, spelled without `..`: the path the process is
    // started with is the one its `argv[0]` names, which the scenario harness reads to know the
    // host for what it is (rust/W8.md P3a, the first `rust` run to reach a provider).
    let built = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()?
        .join("eo-provider-host/target/release")
        .join(binary);
    built.exists().then_some(built)
}

/// `isEnginePausePreferred(db)`: the person's saved pause (`engine.paused`).
fn pause_preferred(store: &Store) -> bool {
    store
        .read(|connection| {
            crate::core::repo::settings::get_setting(connection, "engine.paused", &json!(false))
        })
        .is_ok_and(|paused| paused == json!(true))
}

/// The pack's answers, with the effects of what the backend wrote while answering told to the
/// core's subscribers before the answer is read (`{ value, effects }`).
struct HeardPack {
    pack: NodePack,
    core: std::rc::Weak<Core>,
}

impl Pack for HeardPack {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        cancel: Option<super::side_call_slots::AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        let asked = self.pack.call(kind, method, args, cancel);
        let core = self.core.clone();
        Box::pin(async move {
            let answer = asked.await?;
            if let Some(core) = core.upgrade() {
                for effect in answer["effects"].as_array().cloned().unwrap_or_default() {
                    core.heard(effect);
                }
            }
            Ok(answer.get("value").cloned().unwrap_or(Value::Null))
        })
    }
}

/// What the provider client and its cache ask that is not theirs.
struct ProviderAnswers {
    supervisor: std::rc::Weak<Supervisor>,
    intelligence: Rc<RefCell<Value>>,
}

impl Unported for ProviderAnswers {
    fn call(&self, function: &str, args: Vec<Value>) -> crate::core::store::Outcome<Value> {
        if function == "repositoryIntelligenceFingerprint" {
            return Ok(self.intelligence.borrow().clone());
        }
        match self.supervisor.upgrade() {
            Some(supervisor) => supervisor.ask(function, args),
            None => Err(crate::core::store::Thrown("the supervisor has gone".into())),
        }
    }
}

/// The sign-in check, asked of the engine's composition (`checkAgentAuth`).
struct EngineAuth(Rc<dyn Pack>);

impl CheckAuth for EngineAuth {
    fn check(&self, agent: &Value, item_id: Option<&str>) -> LocalFuture<Value> {
        let asked = self.0.call(
            "engine",
            "checkAuth",
            json!({ "agentId": agent["id"], "itemId": item_id }),
            None,
        );
        Box::pin(async move {
            asked
                .await
                .unwrap_or_else(|reason| json!({ "ok": false, "reason": reason }))
        })
    }
}

/// The subsystem.
pub struct SupervisorSubsystem {
    supervisor: Rc<Supervisor>,
    config: Rc<Config>,
    /// S10a's side calls, told the small model's default when the backend starts the supervisor.
    side_calls: Rc<super::side_calls::SupervisorSideCalls>,
    pack: Rc<dyn Pack>,
    /// The engine's composition the core answers (W8 R2), for the Node context it says itself.
    composition: Rc<super::composition::Composition>,
    /// S9's guards, whose plan usage store `planUsage:get` reads and the reads fill (W8 C4b).
    guards: Rc<super::guards::SupervisorGuards>,
    /// The supervisor generation the plan usage reads were last started for.
    reads_started: std::cell::Cell<Option<u64>>,
}

/// `supervisor`, as [`crate::core::Config::subsystems`] takes it.
pub fn install(config: Config) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |core: &Rc<Core>| {
            // S12b: the device record (this process's own record signed out, the organisation's
            // signed in), whose replica marker the store asks before it pushes to a tracker.
            let record = crate::core::record::device_record::install(
                core,
                &config.writer,
                &config.user_data,
                &config.keychain,
            );
            let store = Rc::new(store_on(core, &config.writer).with_replicas(record.replicas()));
            let heard = HeardPack {
                pack: NodePack::of(Arc::clone(&config.pusher)),
                core: Rc::downgrade(core),
            };
            // The registry the core folds, answered here; a pack's contributions asked of the
            // Rust pack or of Node's; the rest of the core's composition still Node's (W8 R1).
            let pack: Rc<dyn Pack> = Rc::new(super::registry_answers::CorePack::new(
                Rc::new(heard),
                Rc::clone(&store),
                config.rust_pack,
            ));
            // The engine's composition and a turn's context, answered by the core over what the
            // pack and Node still answer (W8 R2).
            let composition = Rc::new(super::composition::Composition::new(
                pack,
                config.user_data.clone(),
                config
                    .module_host
                    .as_ref()
                    .map(|command| command.node.clone()),
            ));
            let pack: Rc<dyn Pack> = Rc::clone(&composition) as Rc<dyn Pack>;
            let options = Options {
                initial_paused: pause_preferred(&store),
                tool_directory_root: Some(
                    config
                        .user_data
                        .join("agent-tools")
                        .to_string_lossy()
                        .into_owned(),
                ),
                ..Options::default()
            };
            // S9's guards, blocks and inactivity, bound to the supervisor once it is made.
            let guards = super::guards::SupervisorGuards::new(Arc::clone(&core.clock));
            // S6: the agent write bridge is the core's own, on `core::mcp`'s listener.
            let bridge = super::agent_writes::CoreWriteBridge::new(config.user_data.clone());
            // S7: mentions, replies, reruns, resume, steering and reconcile.
            let mentions = super::mentions::SupervisorMentions::new();
            // S11: the assistant's prewarm and suggested replies.
            let assistant = super::assistant::SupervisorAssistant::new(Arc::clone(&core.timers));
            // S10a: side calls, and memory's model calls through them.
            let side_calls = super::side_calls::SupervisorSideCalls::new();
            // S10b: the quiet chats' reviews and the notes they committed.
            let reviews = super::reviews::SupervisorReviews::new();
            // S8: builtins, module steps on the core's module host, mocked steps and watches.
            let builtins = super::builtin_steps::SupervisorBuiltins::new(
                config.module_host.clone().map(|command| {
                    crate::core::jobs::module_host::ModuleHost::new(
                        command,
                        config.user_data.clone(),
                        crate::core::jobs::module_host::KeychainSource::Known(
                            config.keychain.clone(),
                        ),
                    )
                }),
                Some((
                    Arc::new(crate::ported::store::Store::new(
                        config.user_data.join("eo.db"),
                    )),
                    Arc::clone(&config.writer),
                )),
            );
            let seams = Seams {
                builtins: Rc::clone(&builtins) as Rc<dyn super::seams::Builtins>,
                side_calls: Rc::clone(&side_calls) as Rc<dyn super::seams::SideCalls>,
                guards: Rc::clone(&guards) as Rc<dyn super::seams::Guards>,
                write_bridge: Rc::clone(&bridge) as Rc<dyn super::seams::WriteBridge>,
                mentions: Rc::clone(&mentions) as Rc<dyn super::seams::Mentions>,
                assistant: Rc::clone(&assistant) as Rc<dyn super::seams::Assistant>,
                reviews: Rc::clone(&reviews) as Rc<dyn super::seams::Reviews>,
                record: Rc::new(record) as Rc<dyn super::seams::DeviceRecord>,
                ..Seams::with_pack(Rc::clone(&pack))
            };
            let supervisor = Supervisor::new(
                core,
                store,
                options,
                seams,
                Rc::new(NodeContextCache::default()),
            );
            composition.bind(&supervisor);
            // What the composition reads before `start` says where the backend's files are: the
            // paths `startMain` names under `<userData>` (rust/W8.md LE-2).
            composition.set_before_start(facts_before_start(&config, &supervisor.store));
            guards.bind(core, &supervisor);
            mentions.bind(&supervisor);
            builtins.bind(&supervisor);
            side_calls.bind(core, &supervisor);
            assistant.bind(core, &supervisor);
            reviews.bind(&supervisor);
            // S10b: the trial loop listens on the core's write bus.
            super::reviews::install_trial_loop(core, &supervisor);
            bridge.serve(&supervisor);
            subscribe(core, &supervisor);
            INSTALLED.with(|installed| *installed.borrow_mut() = Some(Rc::clone(&supervisor)));
            COMPOSITION.with(|own| *own.borrow_mut() = Rc::downgrade(&composition));
            // Where a pack's channels read its credentials (rust/W8.md P4).
            crate::pack::set_home(crate::pack::Home {
                user_data: config.user_data.clone(),
                keychain: config.keychain.clone(),
            });
            Rc::new(SupervisorSubsystem {
                supervisor,
                config: Rc::new(config),
                side_calls,
                pack,
                composition,
                guards,
                reads_started: std::cell::Cell::new(None),
            }) as Rc<dyn Subsystem>
        }),
    )
}

/// What the engine heard on the write buses (`engine.ts:603-615`, `notifyStateChange`): a
/// comment posted or removed announces its item; the backend's nudge brings a tick.
fn subscribe(core: &Rc<Core>, supervisor: &Rc<Supervisor>) {
    let weak = Rc::downgrade(supervisor);
    let _ = core
        .bus
        .subscribe(Kind::CommentPosted, move |announcement| {
            let (Some(supervisor), Announcement::CommentPosted { comment_id, .. }) =
                (weak.upgrade(), announcement)
            else {
                return Ok(());
            };
            let comment = crate::core::store::comments::get_comment(&supervisor.store, comment_id)
                .map_err(|error| error.0)?;
            if let Some(item_id) = comment
                .as_ref()
                .and_then(|comment| comment.get("itemId"))
                .and_then(Value::as_str)
            {
                supervisor.announcers.announce_item(item_id);
            }
            Ok(())
        });
    let weak = Rc::downgrade(supervisor);
    let _ = core
        .bus
        .subscribe(Kind::CommentsRemoved, move |announcement| {
            if let (Some(supervisor), Announcement::CommentsRemoved { item_id }) =
                (weak.upgrade(), announcement)
            {
                supervisor.announcers.announce_item(item_id);
            }
            Ok(())
        });
    let weak = Rc::downgrade(supervisor);
    let _ = core.bus.subscribe(Kind::StateChanged, move |announcement| {
        if let (Some(supervisor), Announcement::StateChanged { promptly }) =
            (weak.upgrade(), announcement)
        {
            supervisor.notify_state_change(*promptly);
        }
        Ok(())
    });
    // `watchDependencyRegressions(db)`: a dependency moving back past a `reached` gate (S1).
    let weak = Rc::downgrade(supervisor);
    let _ = core
        .bus
        .subscribe(Kind::TransitionApplied, move |announcement| {
            if let (Some(supervisor), Announcement::TransitionApplied { transition }) =
                (weak.upgrade(), announcement)
            {
                let (answers, store) = supervisor.deps();
                super::dependency_gates::note_dependency_regression(
                    crate::core::unported::Deps::new(store, &answers),
                    transition,
                )
                .map_err(|error| error.0)?;
            }
            Ok(())
        });
}

/// `repositorySearchNudge` (KAN-126), asked of the backend over the link's
/// `call pack.search.nudge` (`shell/coreLoop.ts`), as `rustProvider.ts` answers the host's
/// `searchNudge` under `ts` (F2): the judgement is the developer pack's, and the index it asks is
/// the one the turn's repository server was handed for (`knows`, which the backend keeps by the
/// server it was attached with). `null` is no interception; a throw is what it threw.
struct PackSearchNudge(Rc<dyn Pack>);

impl crate::core::providers::seams::SearchNudge for PackSearchNudge {
    fn nudge(
        &self,
        server: &Value,
        tool: &str,
        input: &Value,
        root: &str,
        spelling: &str,
    ) -> LocalFuture<Result<Value, String>> {
        self.0.call(
            "search",
            "nudge",
            json!({ "server": server, "tool": tool, "input": input, "root": root, "spelling": spelling }),
            None,
        )
    }
}

/// `createDemoProvider`'s routes (`demoScriptFor`), asked of the backend over the link's
/// `hasApiKey(apiKeys, "claude")`'s read: the stored key under `<userData>/credentials`, decrypted
/// with the keychain's key.
fn claude_api_key(
    user_data: &std::path::Path,
    keychain: &crate::link::Keychain,
) -> crate::core::providers::client::ApiKeyFn {
    let keychain = keychain.clone();
    let file = user_data
        .join("credentials")
        .join("runtime-claude-api-key.bin");
    Rc::new(move || {
        let encrypted = std::fs::read(&file).ok()?;
        crate::ported::secrets::OsCrypt::from_keychain(&keychain)
            .decrypt_string(&encrypted)
            .ok()
    })
}

/// Whether EO's managed copy of a runtime is switched on, read on the store per call.
fn managed_enabled(store: &Rc<Store>) -> crate::core::providers::engine::ManagedEnabledFn {
    let store = Rc::clone(store);
    Rc::new(move |provider: &str| {
        crate::core::providers::engine::managed_runtime_enabled(&store, provider)
    })
}

/// What the composition reads before `start` has said where the backend keeps its files: the paths
/// `supervisorStartOptions` names under `<userData>` and the home (boot's
/// `supervisor_start_options`, which a core that boots itself starts with).
fn facts_before_start(config: &Config, store: &Rc<Store>) -> super::composition::Facts {
    let options = crate::core::boot::supervisor_start_options(
        &config.user_data,
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
        None,
    );
    super::composition::Facts {
        runtime_root: options["runtimeRoot"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        codex_home_roots: options["codexHomeRoots"].as_array().map(|roots| {
            roots
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        }),
        claude_api_key: Some(claude_api_key(&config.user_data, &config.keychain)),
        managed_enabled: managed_enabled(store),
        surroundings: None,
    }
}

/// `call pack.demo.script` (`shell/coreLoop.ts`, F2): what each answers names the developer
/// pack's item types. Its pause is the core's timers.
struct PackDemo {
    pack: Rc<dyn Pack>,
    timers: Arc<dyn crate::core::timers::Timers>,
}

impl crate::core::providers::demo::DemoScripts for PackDemo {
    fn script(&self, context: &str) -> LocalFuture<Result<Value, String>> {
        self.pack
            .call("demo", "script", json!({ "context": context }), None)
    }

    fn sleep(&self, ms: u64) -> LocalFuture<()> {
        self.timers.sleep(ms)
    }
}

impl SupervisorSubsystem {
    /// `start` with the backend's paths: the providers built, then the supervisor started.
    fn start(&self, core: &Rc<Core>, args: &Value) -> Result<Value, String> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_owned);
        let named = text("providerHost")
            .map(PathBuf::from)
            .filter(|path| path.exists());
        let Some(host) = named
            .or_else(|| self.config.provider_host.clone())
            .or_else(provider_host_binary)
        else {
            return Err(
                "the supervisor could not find rust/eo-provider-host (EO_PROVIDER_HOST)".into(),
            );
        };
        // Node's context as the core says it (W8 R2), so the host's first line finds it said;
        // every turn reads it again (`engine.providerFacts`). What the backend still sends is
        // held to it, and a difference said once.
        let said = args.get("node").filter(|node| node.is_object());
        tokio::task::spawn_local(async {
            eo_process::search_path::resolve_search_path(
                &eo_process::search_path::ReadShellPathOptions::default(),
            )
            .await;
        });
        let own = self
            .composition
            .node_context_for(text("eoMcpServerPath").as_deref());
        if let Some(node) = said {
            let differ = super::node_context::differences(node, &own);
            if !differ.is_empty() {
                eprintln!(
                    "[eo] the core's own Node context differs from the one the backend said: {}",
                    differ.join("; ")
                );
            }
        }
        self.supervisor.node_context.set(own);
        let node: Rc<dyn crate::core::providers::seams::NodeContext> =
            Rc::clone(&self.supervisor.node_context)
                as Rc<dyn crate::core::providers::seams::NodeContext>;
        let client = ProviderHostClient::new(
            Launch::binary(host),
            crate::core::providers::client::Seams {
                node,
                // `callFence.ts`, the core's own since W8 R3: the fence value is the pack's
                // (`workFence.ts`, with the workspace), judging a call against it is the core's.
                fence: Rc::new(crate::core::providers::call_fence::CoreFence),
                ids: Arc::clone(&core.ids),
                clock: Arc::clone(&core.clock),
                date_parse: Rc::new(date_parse),
            },
        );
        // The host's own work in flight, which the harness cannot see from here (apps/shell/LINK.md, "The
        // core host"): folded into every quiescence answer.
        {
            let client = client.clone();
            core.add_quiet_probe(Rc::new(move || {
                let client = client.clone();
                Box::pin(async move {
                    let said = client.quiet().await?;
                    Some((
                        said["busy"].as_u64().unwrap_or(0) as usize,
                        said["lines"].as_u64().unwrap_or(0),
                    ))
                })
            }));
        }
        let secrets = |key: &str| {
            text(key).map(|directory| SecretsHome {
                directory: PathBuf::from(directory),
                store: Rc::new(crate::core::providers::secrets::KeychainStore::new(
                    &self.config.keychain,
                )),
            })
        };
        let api_key = claude_api_key(&self.config.user_data, &self.config.keychain);
        let admin = crate::core::providers::admin_delivery::CoreAdminHost::new(core);
        {
            let admin = Rc::clone(&admin);
            tokio::task::spawn_local(async move {
                if let Some(problem) = admin.start().await {
                    eprintln!(
                        "[eo] the administrative MCP host is not reachable for agents: {problem}"
                    );
                }
            });
        }
        let context = ProviderContext {
            client,
            unported: Rc::new(ProviderAnswers {
                supervisor: Rc::downgrade(&self.supervisor),
                intelligence: Rc::clone(&self.supervisor.intelligence),
            }),
            managed_enabled: managed_enabled(&self.supervisor.store),
            eo_mcp_server_path: text("eoMcpServerPath").unwrap_or_default(),
            db_path: text("dbPath"),
            runtime_root: text("runtimeRoot").unwrap_or_default(),
            demo_provider_delay_ms: args.get("demoProviderDelayMs").and_then(Value::as_f64),
            api_keys: text("apiKeysDirectory").map(|directory| (directory, api_key)),
            mcp_server_secrets: secrets("mcpServerSecretsDirectory"),
            organisation_secrets: secrets("organisationSecretsDirectory"),
            admin: Some(admin as Rc<dyn crate::core::providers::admin_delivery::AdminHost>),
            codex_home_roots: args
                .get("codexHomeRoots")
                .and_then(Value::as_array)
                .map(|roots| {
                    roots
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                }),
            codex_search_hook_command_path: text("codexSearchHookCommandPath"),
            search_nudge: Rc::new(PackSearchNudge(Rc::clone(&self.supervisor.seams.pack))),
            demo: Some(Rc::new(PackDemo {
                pack: Rc::clone(&self.supervisor.seams.pack),
                timers: Arc::clone(&self.supervisor.timers),
            })),
            warn: Rc::new(|line: &str| eprintln!("[eo] {line}")),
        };
        self.side_calls
            .set_claude_small_model(text("claudeSmallModel"));
        self.supervisor.set_providers(Providers {
            cache: ProviderCache::new(),
            context,
            check_auth: Rc::new(EngineAuth(Rc::clone(&self.pack))),
        });
        self.supervisor.start();
        // The plan usage reads, where `startMain` started its own (W8 C4b).
        let generation = self.supervisor.state.borrow().generation;
        if self.reads_started.replace(Some(generation)) != Some(generation) {
            super::plan_usage_reads::start(&self.supervisor, &self.guards);
        }
        Ok(Value::Null)
    }

    /// A question for the provider host the supervisor was started with (W8 C4b's channels):
    /// `{t, args}`, with Claude's small model default added to `smallModelDefault`, as
    /// `smallModelSources` asks it.
    fn ask_provider_host(&self, args: &Value) -> LocalAnswer {
        let providers = match self.supervisor.providers() {
            Ok(providers) => providers,
            Err(error) => return Box::pin(std::future::ready(Err(error.0))),
        };
        let t = args["t"].as_str().unwrap_or_default().to_owned();
        let mut asked = args["args"].as_object().cloned().unwrap_or_default();
        if t == "smallModelDefault" {
            asked.insert(
                "claudeDefault".into(),
                json!(self.side_calls.claude_small_model()),
            );
        }
        let client = providers.context.client.clone();
        Box::pin(async move { client.ask(&t, asked).await })
    }
}

/// `Date.parse(text)` for the ISO 8601 forms a usage limit's reset is said in
/// (`YYYY-MM-DD`, `YYYY-MM-DDTHH:MM[:SS[.sss]]` with `Z` or an offset); `None` (`NaN`) for
/// anything else. A date-time with no zone is read as UTC here, where V8 reads it as local time.
fn date_parse(text: &str) -> Option<f64> {
    let text = text.trim();
    let digits = |part: &str| -> Option<i64> {
        (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse().ok())?
    };
    let (date, rest) = text.split_at(text.find('T').unwrap_or(text.len()));
    let mut parts = date.split('-');
    let year = digits(parts.next()?)?;
    let month = digits(parts.next()?)?;
    let day = digits(parts.next()?)?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days from 1970-01-01 to the civil date (Howard Hinnant's `days_from_civil`).
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let of_era = shifted - era * 400;
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = era * 146_097 + of_cycle - 719_468;
    let mut ms = days as f64 * 86_400_000.0;
    let Some(time) = rest.strip_prefix('T') else {
        return Some(ms);
    };
    let (clock, offset_ms) = if let Some(clock) = time.strip_suffix('Z') {
        (clock, 0.0)
    } else if let Some(at) = time.rfind(['+', '-']) {
        let (clock, zone) = time.split_at(at);
        let sign = if zone.starts_with('-') { -1.0 } else { 1.0 };
        let mut zone = zone[1..].split(':');
        let hours = digits(zone.next()?)? as f64;
        let minutes = zone.next().map_or(Some(0), digits)? as f64;
        (clock, sign * (hours * 3_600_000.0 + minutes * 60_000.0))
    } else {
        (time, 0.0)
    };
    let mut fields = clock.split(':');
    let hours = digits(fields.next()?)?;
    let minutes = digits(fields.next()?)?;
    let seconds = match fields.next() {
        None => 0.0,
        Some(seconds) => {
            let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
            let whole = digits(whole)? as f64;
            let fraction = if fraction.is_empty() {
                0.0
            } else {
                format!("0.{fraction}").parse::<f64>().ok()?
            };
            whole + fraction
        }
    };
    if hours > 24 || minutes > 59 || seconds >= 61.0 {
        return None;
    }
    ms += (hours as f64) * 3_600_000.0 + (minutes as f64) * 60_000.0 + (seconds * 1000.0).floor();
    Some(ms - offset_ms)
}

impl Subsystem for SupervisorSubsystem {
    fn call(&self, core: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        let ready =
            |answer: Result<Value, String>| -> LocalAnswer { Box::pin(std::future::ready(answer)) };
        Some(match method {
            // Answered once the start's reconcile has finished (S7), so what it wrote is there
            // for the backend's first read of the inbox.
            "start" => {
                let started = self.start(core, &args);
                let supervisor = Rc::clone(&self.supervisor);
                Box::pin(async move {
                    let started = started?;
                    supervisor.reconciled().await;
                    Ok(started)
                })
            }
            "stop" => {
                self.supervisor.stop();
                ready(Ok(Value::Null))
            }
            "shutdown" => {
                let supervisor = Rc::clone(&self.supervisor);
                Box::pin(async move {
                    supervisor.shutdown().await;
                    Ok(Value::Null)
                })
            }
            "waitForIdle" => {
                let supervisor = Rc::clone(&self.supervisor);
                Box::pin(async move {
                    supervisor.wait_for_idle().await;
                    Ok(Value::Null)
                })
            }
            // `notifier.scheduleRefresh()` for a `messages:changed` the backend heard (S9): read
            // in the supervisor's window, as one process reads the inbox once a window.
            // `record.sync("published")` for a push from the record (S12b): the backend's push
            // stream hears it, the core's device record takes it.
            "syncRecord" => {
                let reason = args
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or(crate::core::record::device_record::POLLING)
                    .to_owned();
                Box::pin(async move {
                    match crate::core::record::device_record::installed() {
                        Some(record) => record.sync(&reason, false).await.map_err(|error| error.0),
                        None => Ok(Value::Null),
                    }
                })
            }
            // `deviceRecord.handleMessage` for a message copied from the organisation's record
            // (`isRecordCopy`), which `ported::items_writes` asks through the writer's reach where
            // the core's device record holds the sign-in (W8 LF-1).
            "handleRecordMessage" => Box::pin(async move {
                match crate::core::record::device_record::installed() {
                    Some(record) if !record.is_the_record() => {
                        record.handle_message(&args).await.map_err(|error| error.0)
                    }
                    _ => Err("this installation holds no organisation's record to ask".into()),
                }
            }),
            "scheduleRefresh" => {
                (self.supervisor.inbox_changed)();
                ready(Ok(Value::Null))
            }
            "notifyStateChange" => {
                self.supervisor.notify_state_change(
                    args.get("promptly").and_then(Value::as_bool) == Some(true),
                );
                ready(Ok(Value::Null))
            }
            // The shell's `wake` and `state` where no backend hears them (rust/W8.md L1b), as
            // `startMain` hands the supervisor `platform.onWake` and `platform.isOnline`: a wake
            // is heard from `start()` to `stop()` (`noteWake`), and the network as last reported.
            "noteWake" => {
                if !self.supervisor.state.borrow().stopped {
                    self.guards
                        .note_wake(&self.supervisor, self.supervisor.now());
                }
                ready(Ok(Value::Null))
            }
            "online" => {
                self.supervisor.state.borrow_mut().offline =
                    args.get("online").and_then(Value::as_bool) == Some(false);
                ready(Ok(Value::Null))
            }
            "status" => ready(Ok(json!({
                "paused": self.supervisor.is_paused(),
                "activeRunCount": self.supervisor.active_run_count(),
                "finishingRunCount": self.supervisor.finishing_run_count(),
            }))),
            // `engine.resumeItem(itemId, { requestedBy })`, as `comments:post` asks it of the
            // backend's RemoteEngine (S7): started, not awaited — resuming runs an agent for
            // minutes, and the person who pressed Post is answered at once, as there.
            "resumeItem" => {
                let Some(item_id) = args.get("itemId").and_then(Value::as_str) else {
                    return Some(ready(Err("resumeItem needs an itemId".into())));
                };
                let requested_by = args
                    .get("requestedBy")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let mentions = Rc::clone(&self.supervisor.seams.mentions);
                let item_id = item_id.to_owned();
                self.supervisor
                    .spawn(async move { mentions.resume_item(item_id, requested_by).await });
                ready(Ok(Value::Null))
            }
            // `engine.steerRun(runId, message)` (S7): the delivery's outcome, once the backend has
            // taken the message or not.
            "steerRun" => {
                let Some(run_id) = args.get("runId").and_then(Value::as_str) else {
                    return Some(ready(Err("steerRun needs a runId".into())));
                };
                let Some(message) = super::steer::steered_message(&args) else {
                    return Some(ready(Err(
                        "steerRun needs a message with its commentId".into()
                    )));
                };
                let steering = self
                    .supervisor
                    .seams
                    .mentions
                    .steer_run(run_id.to_owned(), message);
                Box::pin(async move { Ok(steering.await) })
            }
            // `engine.prewarmConversation(itemId, agentId)`, as `assist:prewarm` asks it of the
            // backend's RemoteEngine (S11): whether a warm backend was asked for.
            "prewarmConversation" => {
                let (Some(item_id), Some(agent_id)) = (
                    args.get("itemId").and_then(Value::as_str),
                    args.get("agentId").and_then(Value::as_str),
                ) else {
                    return Some(ready(Err(
                        "prewarmConversation needs an itemId and an agentId".into(),
                    )));
                };
                let warming = self
                    .supervisor
                    .seams
                    .assistant
                    .prewarm(item_id.to_owned(), agent_id.to_owned());
                Box::pin(async move { warming.await.map(Value::Bool) })
            }
            // `engine.suggestedReplyMade(conversationId, runId)` (S11, EO-895).
            "suggestedReplyMade" => {
                let field = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
                ready(Ok(Value::Bool(
                    self.supervisor
                        .seams
                        .assistant
                        .suggested_reply_made(field("conversationId"), field("runId")),
                )))
            }
            // W8 C4b: `planUsage.view()`, and the provider host's answers its channels ask.
            "planUsage" => ready(Ok(self.guards.plan_usage.view())),
            "askProviderHost" => self.ask_provider_host(&args),
            "beginClose" => {
                self.supervisor
                    .begin_close(args.get("cancelRunning").and_then(Value::as_bool) == Some(true));
                ready(Ok(Value::Null))
            }
            _ => return None,
        })
    }
}

impl Supervisor {
    /// `engine.notifyStateChange({ promptly })` made from outside the loop — a channel's handler,
    /// the trial loop — through the core's bus ([`crate::core::bus::Bus::state_changed`]), the one
    /// way the core's own nudges are made, so each is observed as the backend's handlers' and
    /// listeners' were (rust/W7D.md, F1). The loop's own nudges are
    /// [`Supervisor::notify_state_change`], which nothing observes, as in the TypeScript.
    pub(crate) fn state_changed(&self, promptly: bool) {
        match self.core.upgrade() {
            Some(core) => core.bus.state_changed(promptly),
            None => self.notify_state_change(promptly),
        }
    }
}

/// S13a's seam, made real: the channels reach the supervisor this core installed.
impl LiveSupervisor for Supervisor {
    fn cancel_run(&self, run_id: &str, cancellation: Option<&str>) {
        Supervisor::cancel_run(self, run_id, Cancellation::of(cancellation));
    }
    fn pause(&self, cancel_running: bool) {
        Supervisor::pause(self, cancel_running);
    }
    fn resume(&self) {
        Supervisor::resume(self);
    }
    fn is_paused(&self) -> bool {
        Supervisor::is_paused(self)
    }
    fn active_run_count(&self) -> f64 {
        Supervisor::active_run_count(self) as f64
    }
    fn finishing_run_count(&self) -> f64 {
        Supervisor::finishing_run_count(self) as f64
    }
    fn item_lock_held(&self, item_id: &str) -> bool {
        self.item_lock.is_held(item_id)
    }
    fn dispatch_blocker_for(&self, item_id: &str) -> Value {
        self.dispatch_blocker_now(item_id).unwrap_or_else(|error| {
            eprintln!("[eo] why {item_id} waits could not be worked out: {error}");
            Value::Null
        })
    }
    fn notify_state_change(&self, promptly: Option<bool>) {
        Supervisor::state_changed(self, promptly == Some(true));
    }
    /// `consolidateMemoryNow(scope)` (EO-589): refused while EO stops, else the consolidator's.
    fn consolidate_memory_now(&self, scope: &Value) -> Value {
        let stopping = {
            let state = self.state.borrow();
            state.stopped || state.shutting_down
        };
        if stopping {
            return json!({ "outcome": "refused", "reason": "unavailable", "message": "EO is stopping, so no consolidation was queued." });
        }
        self.consolidator.request_now(scope)
    }
    fn memory_consolidation_pending(&self, scope: &Value) -> Value {
        self.consolidator.pending(scope)
    }
    /// The claim the repository index channels hold while the indexer works (F1b).
    fn claim_item(&self, item_id: &str) -> Option<crate::core::channels::live::Release> {
        self.item_lock
            .acquire(item_id)
            .map(|hold| Rc::new(move || hold.release()) as crate::core::channels::live::Release)
    }
    fn sleep(&self, ms: u64) -> LocalFuture<()> {
        self.timers.sleep(ms)
    }
    /// `record:work` (F1b).
    fn offer_work(
        &self,
        device_id: &str,
        capacity: i64,
        blocked_runtimes: &[String],
    ) -> LocalFuture<crate::core::store::Outcome<Vec<Value>>> {
        let me = self.this();
        let device_id = device_id.to_owned();
        let blocked = blocked_runtimes.to_vec();
        Box::pin(async move { me.offer_work_for(&device_id, capacity, &blocked).await })
    }
    /// `comments:post`'s resume (W8 C3): the supervisor says what went wrong itself, so the
    /// reply's own note is never needed here.
    fn resume_item(&self, item_id: &str) -> LocalFuture<crate::core::store::Outcome<()>> {
        let resuming = self.seams.mentions.resume_item(item_id.to_owned(), None);
        Box::pin(async move {
            resuming.await;
            Ok(())
        })
    }
    fn steer_run(&self, run_id: &str, message: Value) -> LocalFuture<Value> {
        self.seams.mentions.steer_run(run_id.to_owned(), message)
    }
    fn spawn(&self, work: LocalFuture<()>) {
        Supervisor::spawn(self, work);
    }
    /// `assist:prewarm` (W8 C8b): the assistant seam's prewarm, as the RemoteEngine asked it.
    fn prewarm_conversation(
        &self,
        item_id: &str,
        agent_id: &str,
    ) -> LocalFuture<Result<bool, String>> {
        self.seams
            .assistant
            .prewarm(item_id.to_owned(), agent_id.to_owned())
    }
    /// `assist:suggestionUsed` (W8 C8b).
    fn suggested_reply_made(&self, conversation_id: &str, run_id: &str) -> bool {
        self.seams
            .assistant
            .suggested_reply_made(conversation_id, run_id)
    }
    fn attachments(&self) -> Option<Rc<super::run_attachments::RunFileStore>> {
        self.attachment_files()
    }
}

/// The channels of S13a on the installed supervisor, as [`crate::core::channels::install`]
/// takes them.
pub fn channels(writer: Arc<Writer>) -> (String, Install) {
    channels_on(writer, Arc::new(crate::core::machine::NoMachine))
}

/// [`channels`], asking the machine's dialogs and windows through `machine` (W8 C2's files).
pub fn channels_on(
    writer: Arc<Writer>,
    machine: Arc<dyn crate::core::machine::Machine>,
) -> (String, Install) {
    crate::core::channels::install(move |core: &Rc<Core>| {
        let store = match crate::core::record::device_record::installed() {
            Some(record) => store_on(core, &writer).with_replicas(record.replicas()),
            None => store_on(core, &writer),
        };
        // The gallery's signed-in backends asked of the core's runtimes (W8 C6).
        let gallery = Rc::new(crate::core::channels::gallery::OnTheCore(Rc::downgrade(
            core,
        )));
        // S13a's deletes ask the pack the supervisor asks (`call pack.items.*`).
        match installed() {
            Some(supervisor) => {
                let pack = Rc::clone(&supervisor.seams.pack);
                // A version move on a record's copy told on the bus, a moved project's
                // consolidations asked of its record (F1b).
                let doors = Rc::new(crate::core::channels::entry::CoreDoors(Rc::downgrade(core)));
                // The module catalogue's tests on the module host module steps run on (W8 C5).
                let module_host = supervisor.seams.builtins.module_host();
                // The creation door's module checks on the same host, reading as a module step
                // reads (W8 LA-1).
                let entry_checker = super::module_steps::creation_checker(&supervisor);
                crate::core::channels::Channels::new(store, supervisor)
                    .with_entry_checker(entry_checker)
                    .with_pack(pack)
                    .with_doors(doors)
                    .with_machine(Arc::clone(&machine))
                    .with_module_host(
                        module_host,
                        Arc::clone(&core.timers),
                        Some(Rc::downgrade(core)),
                    )
                    .with_gallery(gallery)
            }
            None => crate::core::channels::Channels::new(
                store,
                Rc::new(crate::core::channels::live::Unwired),
            )
            .with_machine(Arc::clone(&machine))
            .with_gallery(gallery),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::date_parse;

    #[test]
    fn a_reset_is_read_as_date_parse_reads_it() {
        assert_eq!(date_parse("1970-01-01"), Some(0.0));
        assert_eq!(
            date_parse("2026-12-01T10:30:00Z"),
            Some(1_796_121_000_000.0)
        );
        assert_eq!(
            date_parse("2026-12-01T10:30:00.250Z"),
            Some(1_796_121_000_250.0)
        );
        assert_eq!(
            date_parse("2026-12-01T12:30:00+02:00"),
            Some(1_796_121_000_000.0)
        );
        assert_eq!(date_parse("not a date"), None);
        assert_eq!(date_parse("2026-13-01"), None);
    }
}
