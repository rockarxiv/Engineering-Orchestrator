//! The shell: the windows, the backend beside them, and the link between (LINK.md).
//!
//! Started in Tauri's `setup`: it finds the data directory and the keychain, starts the backend
//! with `hello`, and from then on does three things — answers the backend's lines (results,
//! pushes, Platform calls, close decisions), carries windows' `invoke`s through the router to
//! the backend, and reports what happens to the windows (`state`, `closeRequested`, `wake`).
//!
//! **A launch with no Node** (rust/W8.md, L1). Where this launch owns every subsystem and no kill
//! switch is set (`owns::Launch::spawns_node`), no backend is spawned: the core migrates the
//! database and boots itself (`core::boot`, B1) into these windows, its pushes go to them
//! directly, the shell's `closeRequested` is the core's quit to decide (`core::quit`, D1), and a
//! channel the core does not answer is refused by name (`router::Refusal`) rather than forwarded.
//! Any kill switch is a launch with Node, exactly as before.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

use serde_json::{Value, json};
use tauri::{AppHandle, Manager, RunEvent, WebviewWindow, WindowEvent};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

use crate::backend::{self, Link, Spawned};
use crate::bounds::{self, Bounds};
use crate::core::{self as eo_core, CoreHandle};
use crate::dialogs::{self, Question};
use crate::link::{self, Args, CloseKind, FromBackend, Hello, ToBackend, WindowState};
use crate::paths::Os;
use crate::ported;
use crate::recovery::MainRecovery;
use crate::router::{Answer, Fallback, Refusal, Request, Router};
use crate::ui::{self, CANVAS, DEBUG, MAIN};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
struct State {
    full_screen: bool,
    online: bool,
    /// The last `state` sent, so an unchanged one is not sent again.
    reported: Option<(WindowState, bool)>,
    /// A quit has been decided: windows close without asking, and the shell exits when the
    /// backend does.
    quitting: bool,
    exit_code: Option<i32>,
    /// Whether the main window's page has loaded since it was made; `openUserInterface` calls
    /// waiting for that.
    main_loaded: bool,
    load_waiters: Vec<u64>,
    /// `closeRequested`s the backend has not decided yet.
    asked: HashMap<u64, CloseKind>,
    /// The overlay's colours, from the last `setTitleBarColours`.
    title_bar: Option<(String, String)>,
    /// With no backend: the core's own `openUserInterface`s (its boot), waiting for the page.
    own_load_waiters: Vec<tokio::sync::oneshot::Sender<Result<Value, String>>>,
    /// The canvas's and debug window's last normal bounds.
    normal: HashMap<String, Bounds>,
    /// The main window's recovery from a page that failed or a web process that went (EO-793),
    /// one per main window.
    recovery: Option<Arc<MainRecovery>>,
}

/// Everything the shell holds, managed by Tauri.
pub struct Shell {
    app: AppHandle,
    /// The backend's link; with no backend (rust/W8.md, L1), [`Link::without_backend`].
    link: Arc<Link>,
    /// Whether this launch spawned no Node backend (rust/W8.md, L1).
    node_free: bool,
    /// This shell, as the core's subsystems reach it (`core::machine`).
    machine: Arc<ShellMachine>,
    /// The Rust core (rust/CORE.md): what the backend's `call core.*` reaches.
    core: CoreHandle,
    /// What the core owns this launch.
    owns: eo_core::RustOwns,
    /// What the updater answers while the core owns `view`.
    updates: eo_core::view::Updates,
    /// The ported channels; set once the shell exists, since they answer from it.
    router: OnceLock<Router>,
    user_data: PathBuf,
    state: Mutex<State>,
}

/// Why the shell could not start: the error box's title and message.
pub struct Stopped {
    pub title: String,
    pub message: String,
}

impl From<String> for Stopped {
    fn from(message: String) -> Self {
        Self {
            title: "EO could not start".to_owned(),
            message,
        }
    }
}

impl From<&str> for Stopped {
    fn from(message: &str) -> Self {
        Self::from(message.to_owned())
    }
}

/// Starts the backend and the shell around it, or, where this launch spawns no Node (rust/W8.md,
/// L1), the core on its own. Called once, from `setup`.
pub fn start(app: &AppHandle) -> Result<(), Stopped> {
    let user_data = crate::paths::current_user_data_dir()
        .map(PathBuf::from)
        .ok_or("EO could not tell where its data directory is: there is no home directory")?;
    let keychain = crate::keychain::find(&user_data);
    let secrets = Arc::new(ported::secrets::Secrets {
        keychain: keychain.clone(),
        user_data: user_data.clone(),
    });
    let online = crate::monitor::online();
    let platform = Os::current().node_platform();
    // Decided once, before the backend starts, and never changed while the app runs: what the
    // core owns, and whether a backend is spawned at all (rust/W8.md, L1).
    let launch = eo_core::owns::launch(&user_data, platform);
    let node_free = !launch.spawns_node();
    let rust_owns = launch.owns;
    let hello = ToBackend::Hello(Box::new(Hello {
        user_data_path: user_data.to_string_lossy().into_owned(),
        version: app.package_info().version.to_string(),
        // A backend is spawned only where a kill switch is set (rust/W8.md, L1), and is treated
        // as the development build, so not packaged; but in a bundle it reads the same
        // resources the core does (`resources.ts`, rust/W8.md N1).
        is_packaged: false,
        resources_path: ::eo_core::resources::resources_path()
            .map(|path| path.to_string_lossy().into_owned()),
        platform,
        keychain: keychain.clone(),
        window: WindowState {
            full_screen: false,
            canvas: false,
            online,
        },
        rust_owns: rust_owns.names(),
    }));

    // Where a module host's Node and `moduleHost.mjs` are found (`ModuleHostCommand::this_launch`)
    // whether or not a backend is spawned.
    let command = backend::backend_command(&|name| std::env::var_os(name));
    let (link, running) = if node_free {
        eprintln!(
            "[eo-shell] this launch owns every subsystem and no kill switch is set, so no Node backend is spawned (rust/W8.md, L1)"
        );
        // The core migrates the database before anything reads a table, or refuses to start
        // in startMain's words (B1).
        migrate_or_refuse(&user_data)?;
        (Arc::new(Link::without_backend()), None)
    } else {
        let Spawned { link, lines, exit } = backend::spawn(&command, &hello).map_err(|error| {
            format!(
                "EO could not start its backend ({} {}): {error}",
                command.node.to_string_lossy(),
                command.entry.display()
            )
        })?;
        (link, Some((lines, exit)))
    };

    // One clock for the ported writes and the core, so both read the same `Date.now()`.
    let clock: Arc<dyn eo_core::Clock> = Arc::new(eo_core::SystemClock);
    let ids: Arc<dyn eo_core::Ids> = Arc::new(eo_core::Uuidv7);
    // Each wave installs its subsystem here when `rust_owns` names it (CORE.md §2).
    let mut subsystems = Vec::new();
    // The windows the core's subsystems open, close and raise: this shell, once it exists.
    let machine = Arc::new(ShellMachine(OnceLock::new()));
    // Where a ported write's or a subsystem's push goes: the backend, which emits it as its own,
    // or, with no backend, these windows (rust/W8.md, L1).
    let pusher = || {
        Arc::new(BackendPusher {
            link: Arc::clone(&link),
            windows: node_free.then(|| Arc::clone(&machine)),
        })
    };
    if rust_owns.has(eo_core::outbound::NAME) {
        // W2: the archive and message sweeps, the outbox drain and the Jira pull, each started when
        // the backend asks (`core.outbound.sweep`, `core.outbound.start`), and the pull's kick
        // (`core.jira.kick`).
        let database = user_data.join("eo.db");
        subsystems.extend(eo_core::outbound::install(eo_core::outbound::Config {
            store: Arc::new(ported::store::Store::new(database.clone())),
            writer: Arc::new(
                ported::write::Writer::new(database, Arc::clone(&clock), pusher())
                    .with_ids(Arc::clone(&ids)),
            ),
            interval: eo_core::outbound::DAILY,
            user_data: user_data.clone(),
            keychain: keychain.clone(),
        }));
    }
    if rust_owns.has(eo_core::notifier::NAME) {
        // W2: the inbox's badge and notifications.
        subsystems.push(eo_core::notifier::install(eo_core::notifier::Config {
            store: Arc::new(ported::store::Store::new(user_data.join("eo.db"))),
            pusher: pusher(),
            machine: Arc::clone(&machine) as Arc<dyn eo_core::machine::Machine>,
        }));
    }
    if rust_owns.has(eo_core::view::NAME) {
        // W2: the current view, the canvas's tabs and the updater's answers.
        subsystems.push(eo_core::view::install(eo_core::view::Config {
            pusher: pusher(),
            machine: Arc::clone(&machine) as Arc<dyn eo_core::machine::Machine>,
        }));
    }
    if rust_owns.has(eo_core::runtimes::NAME) {
        // W3: the runtime manager: the auth cache, sign-ins, Claude's key and installs.
        let database = user_data.join("eo.db");
        subsystems.push(eo_core::runtimes::install(eo_core::runtimes::Config {
            store: Arc::new(ported::store::Store::new(database.clone())),
            writer: Arc::new(
                ported::write::Writer::new(database, Arc::clone(&clock), pusher())
                    .with_ids(Arc::clone(&ids)),
            ),
            machine: Arc::clone(&machine) as Arc<dyn eo_core::machine::Machine>,
            user_data: user_data.clone(),
            keychain: keychain.clone(),
            registry: eo_core::runtimes::REGISTRY.to_owned(),
            codex_home: None,
        }));
    }
    // W4: the MCP hosts reach the router for a tool's channels, once it is built below.
    let routed = Arc::new(eo_core::mcp::Routed::default());
    if rust_owns.has(eo_core::mcp::NAME) {
        // W4: the outside clients' MCP host and EO's administrative one.
        let database = user_data.join("eo.db");
        subsystems.push(eo_core::mcp::install(eo_core::mcp::Config {
            store: Arc::new(ported::store::Store::new(database.clone())),
            writer: Arc::new(
                ported::write::Writer::new(database, Arc::clone(&clock), pusher())
                    .with_ids(Arc::clone(&ids)),
            ),
            user_data: user_data.clone(),
            keychain: keychain.clone(),
            version: app.package_info().version.to_string(),
            dispatch: Arc::clone(&routed) as Arc<dyn eo_core::mcp::ChannelDispatch>,
        }));
    }
    if rust_owns.has(eo_core::jobs::NAME) {
        // W1: the job scheduler and the watch intake, on the backend's database, telling the
        // backend what their writes owe over the same link the ported writes use.
        let database = user_data.join("eo.db");
        subsystems.push(eo_core::jobs::install(eo_core::jobs::Config {
            store: Arc::new(ported::store::Store::new(database.clone())),
            writer: Arc::new(
                ported::write::Writer::new(database, Arc::clone(&clock), pusher())
                    .with_ids(Arc::clone(&ids)),
            ),
            clock: Arc::clone(&clock),
            ids: Arc::clone(&ids),
            // The module host its checks run on: the backend's Node and `moduleHost.mjs`, with
            // the keychain this shell found, which module secrets decrypt with.
            check: Arc::new(eo_core::jobs::module_host::ModuleHost::new(
                eo_core::jobs::module_host::ModuleHostCommand::this_launch(
                    command.node.clone(),
                    &command.entry,
                ),
                user_data.clone(),
                eo_core::jobs::module_host::KeychainSource::Known(secrets.keychain.clone()),
            )),
            attachments: Some(user_data.join("attachments")),
            interval: eo_core::jobs::MINUTE,
        }));
    }
    if rust_owns.has(eo_core::owns::CORE) {
        // W7d: the loop — the supervisor, then the channels that reach it — owned on Linux by
        // `DEFAULTS` since F2, unless `EO_RUST_OFF=core` keeps it with Node (organisation mode
        // too since W8 LB-3).
        let writer = Arc::new(
            ported::write::Writer::new(user_data.join("eo.db"), Arc::clone(&clock), pusher())
                .with_ids(Arc::clone(&ids)),
        );
        subsystems.push(eo_core::supervisor::install::install(
            eo_core::supervisor::install::Config {
                user_data: user_data.clone(),
                writer: Arc::clone(&writer),
                pusher: pusher(),
                keychain: keychain.clone(),
                provider_host: None,
                // S8: a module step's host, the one a watch job's check runs on.
                module_host: Some(eo_core::jobs::module_host::ModuleHostCommand::this_launch(
                    command.node.clone(),
                    &command.entry,
                )),
                rust_pack: rust_owns.has(eo_core::owns::PACK_DEVELOPER),
            },
        ));
        subsystems.push(eo_core::supervisor::install::channels_on(
            Arc::clone(&writer),
            Arc::clone(&machine) as Arc<dyn eo_core::machine::Machine>,
        ));
        // M1a: the door's asks, answered from the device record the supervisor made.
        subsystems.push(eo_core::door::install(writer));
    }
    if node_free {
        // With no backend the core boots itself (rust/W8.md, B1) — its own passes before the
        // window, installed with the rest — renders the assistant's view (C8a), and decides
        // every way out of EO (D1), each with the writer the router's writes go through.
        let writer = Arc::new(
            ported::write::Writer::new(
                user_data.join(eo_core::owns::DATABASE_FILE),
                Arc::clone(&clock),
                pusher(),
            )
            .with_ids(Arc::clone(&ids)),
        );
        subsystems.push(eo_core::boot::install(eo_core::boot::Config {
            user_data: user_data.clone(),
            writer: Arc::clone(&writer),
            pusher: pusher(),
            prompts: prompts_dir(&command),
            gallery: ::eo_core::resources::gallery_dir(),
        }));
        let windows = Arc::clone(&machine);
        subsystems.push(eo_core::channels::assist_view::install(
            Arc::clone(&writer),
            Arc::new(move || {
                windows
                    .shell()
                    .is_some_and(|shell| shell.window(MAIN).is_some())
            }),
            Arc::clone(&routed),
        ));
        subsystems.push(eo_core::quit::install(eo_core::quit::Config {
            machine: Arc::clone(&machine) as Arc<dyn eo_core::machine::Machine>,
            writer,
            owns: rust_owns.clone(),
        }));
    }
    let owns = rust_owns.clone();
    let core = eo_core::start(eo_core::Config {
        owns: rust_owns,
        clock: Arc::clone(&clock),
        ids: Arc::clone(&ids),
        relay: pusher(),
        subsystems,
    });
    // Under `core` the door's asks are the core's (rust/W8.md M1a).
    if owns.has(eo_core::owns::CORE) {
        link.door.answer_with(core.clone());
    }

    let shell = Arc::new(Shell {
        app: app.clone(),
        link: Arc::clone(&link),
        node_free,
        machine: Arc::clone(&machine),
        core,
        owns,
        // A backend is the development build (`hello.is_packaged`), so a launch with one is never
        // packaged; one with none is, when it runs from a bundle.
        updates: eo_core::view::Updates {
            packaged: node_free && ::eo_core::resources::bundle().is_some(),
            manual: platform == "darwin",
        },
        router: OnceLock::new(),
        user_data,
        state: Mutex::new(State {
            online,
            ..State::default()
        }),
    });
    let _ = machine.0.set(Arc::downgrade(&shell));
    let writer = Arc::new(ported::write::Writer::new(
        shell.user_data.join("eo.db"),
        clock,
        pusher(),
    ));
    // With no backend, a template update's choice of agent is answered by the core (B2).
    if node_free {
        writer.on_message_answered(
            eo_core::boot::templates::agents::TEMPLATE_AGENT_CHOICE_SOURCE,
            eo_core::boot::answer_hook(shell.core.clone()),
        );
        // And "Run it now" on a skip's message, where the core owns the scheduler (LF-2).
        if shell.owns.has(eo_core::jobs::NAME) {
            writer.on_message_answered(
                eo_core::jobs::rows::source::SKIPPED,
                eo_core::jobs::answer_skip::skip_answer_hook(shell.core.clone()),
            );
        }
    }
    // Where the core runs the packs' loops, a ported write kicks them there (rust/W8.md C3).
    if shell.owns.has(eo_core::outbound::NAME) {
        writer.on_kick(eo_core::outbound::kicker(shell.core.clone()));
    }
    // What only the core answers for a ported write, where it does (rust/W8.md LE-1).
    writer.on_reach(Arc::new(eo_core::reach::CoreReach {
        core: shell.core.clone(),
        owns: shell.owns.clone(),
        machine: Arc::clone(&machine) as Arc<dyn eo_core::machine::Machine>,
    }));
    // The router, composed as `eo-core-host` composes it (rust/W8.md, L1).
    let router = eo_core::routes::router(eo_core::routes::Routes {
        platform: Arc::new(ShellPlatform(Arc::downgrade(&shell))),
        store: Arc::new(ported::store::Store::new(shell.user_data.join("eo.db"))),
        writer,
        secrets,
        prompts: prompts_dir(&command),
        owns: shell.owns.clone(),
        core: shell.core.clone(),
        updates: shell.updates,
        backend: !node_free,
    });
    let _ = routed.0.set(router.clone());
    let _ = shell.router.set(router);
    app.manage(Arc::clone(&shell));

    let _ = app.notification().on_action({
        let shell = Arc::clone(&shell);
        move |performed| {
            if performed.action_id() == "tap"
                && let Some(notification) = performed.notification()
            {
                let id = i64::from(notification.id());
                // The core showed it while it owns the notifier, and answers its click.
                if shell.owns.has(eo_core::notifier::NAME) {
                    drop(
                        shell
                            .core
                            .call("core.notifier.clicked", json!({ "id": id })),
                    );
                } else {
                    shell.link.send(&ToBackend::NotificationClicked { id });
                }
            }
        }
    });

    // Where no backend hears the network or a wake, the core's supervisor does, as `startMain`
    // hands the engine `platform.isOnline` and `platform.onWake` (rust/W8.md L1b).
    let supervisor_hears = node_free && shell.owns.has(eo_core::owns::CORE);
    if supervisor_hears && !online {
        drop(
            shell
                .core
                .call("core.supervisor.online", json!({ "online": false })),
        );
    }
    crate::monitor::watch(
        {
            let shell = Arc::clone(&shell);
            move |online| {
                lock(&shell.state).online = online;
                if supervisor_hears {
                    drop(
                        shell
                            .core
                            .call("core.supervisor.online", json!({ "online": online })),
                    );
                }
                shell.report();
            }
        },
        {
            let shell = Arc::clone(&shell);
            move || {
                if supervisor_hears {
                    drop(shell.core.call("core.supervisor.noteWake", json!({})));
                } else {
                    shell.link.send(&ToBackend::Wake);
                }
            }
        },
    );

    match running {
        Some((lines, exit)) => {
            tauri::async_runtime::spawn(Arc::clone(&shell).read(lines));
            tauri::async_runtime::spawn(Arc::clone(&shell).watch_exit(exit));
        }
        // The rest of `startMain`, from the passes before the window to the housekeeping
        // (rust/W8.md, B1), into these windows.
        None => {
            let supervisor = eo_core::boot::supervisor_start_options(
                &shell.user_data,
                std::env::home_dir().as_deref(),
                eo_core::boot::demo_provider_delay_ms(),
            );
            let window = Arc::new(ShellWindow(Arc::clone(&shell)));
            tauri::async_runtime::spawn(eo_core::boot::start(
                shell.core.clone(),
                window,
                shell.owns.clone(),
                supervisor,
            ));
        }
    }
    Ok(())
}

/// The role prompts the backend reads (`usePromptsDir`), which the ported agent channels and the
/// core's passes read too: the bundle's, else where the backend's entry finds them.
fn prompts_dir(command: &backend::BackendCommand) -> PathBuf {
    ::eo_core::resources::bundle().map_or_else(
        || ported::registry::development_prompts_dir(&command.entry),
        |bundle| bundle.prompts(),
    )
}

/// Step 1 of a launch with no backend (rust/W8.md, B1): the database migrated before anything
/// reads it, or the refusal `startMain` shows, its error box shown by `setup` before EO exits.
fn migrate_or_refuse(user_data: &std::path::Path) -> Result<(), Stopped> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    let _ = std::fs::create_dir_all(user_data);
    match eo_core::boot::migrate_at_start(
        &user_data.join(eo_core::owns::DATABASE_FILE),
        &::eo_core::resources::migrations_dir(),
        now,
    ) {
        Ok(()) => Ok(()),
        Err(eo_core::boot::NotMigrated::Unopened(error)) => Err(Stopped::from(format!(
            "EO could not open its database: {error}"
        ))),
        Err(eo_core::boot::NotMigrated::Refused(error)) => {
            eprintln!("[eo] migration failed, refusing to start: {error}");
            let (title, message) = eo_core::boot::refusal(&error);
            Err(Stopped { title, message })
        }
    }
}

impl Shell {
    pub fn get(app: &AppHandle) -> Option<Arc<Self>> {
        app.try_state::<Arc<Self>>().map(|state| Arc::clone(&state))
    }

    /// A window's contract call: ported channels in Rust, the rest to the backend, or, with no
    /// backend, refused by name (rust/W8.md, L1).
    pub fn invoke(&self, window: &str, channel: String, payload: Option<Value>) -> Answer {
        let fallback: &dyn Fallback = if self.node_free {
            &Refusal
        } else {
            &*self.link
        };
        self.router.get_or_init(Router::default).dispatch(
            Request {
                window: window.to_owned(),
                channel,
                payload,
            },
            fallback,
        )
    }

    fn window(&self, label: &str) -> Option<WebviewWindow> {
        self.app.get_webview_window(label)
    }

    fn colours(&self) -> (String, String) {
        lock(&self.state).title_bar.clone().unwrap_or_else(|| {
            (
                ui::DEFAULT_TITLE_BAR.0.to_owned(),
                ui::DEFAULT_TITLE_BAR.1.to_owned(),
            )
        })
    }

    // ─── What the backend writes ───

    async fn read(self: Arc<Self>, mut lines: tokio::sync::mpsc::UnboundedReceiver<FromBackend>) {
        while let Some(line) = lines.recv().await {
            match line {
                FromBackend::Ready => {
                    eprintln!("[eo-shell] the backend is ready");
                    // The backend has migrated the database and served IPC: the core's loops may
                    // read it now, as `startMain` starts its own only after its migrations.
                    self.core.run(|_| {
                        eo_core::jobs::start_installed();
                    });
                    if self.owns.has(eo_core::view::NAME) {
                        self.updates.started(&BackendPusher {
                            link: Arc::clone(&self.link),
                            windows: None,
                        });
                    }
                }
                FromBackend::Result { id, result } => self.link.resolve(id, result),
                FromBackend::Push { channel, payload } => self.push(&channel, payload.as_ref()),
                FromBackend::Decided { id, prevented } => self.decided(id, prevented),
                FromBackend::Answered { id, value, error } => self.link.answered(
                    id,
                    match error {
                        Some(error) => Err(error),
                        None => Ok(value),
                    },
                ),
                FromBackend::Effect { effect } => self.core.heard(effect),
                FromBackend::Call { id, method, args } if eo_core::is_core_method(&method) => {
                    self.link.answer_core(&self.core, id, &method, args);
                }
                FromBackend::Call { id, method, args } => {
                    // Electron's showErrorBox is synchronous and holds the main process while
                    // it is up — so an `exit` the backend sends after one waits for the person.
                    if method == "showErrorBox" {
                        let outcome = self.call(id, &method, args).await;
                        self.reply(id, outcome);
                    } else {
                        let shell = Arc::clone(&self);
                        tauri::async_runtime::spawn(async move {
                            let outcome = shell.call(id, &method, args).await;
                            shell.reply(id, outcome);
                        });
                    }
                }
            }
        }
    }

    fn reply(&self, id: u64, outcome: Option<Result<Value, String>>) {
        if let Some(outcome) = outcome {
            self.link.send(&ToBackend::Reply { id, outcome });
        }
    }

    /// A push, to every window.
    fn push(&self, channel: &str, payload: Option<&Value>) {
        let script = format!(
            "window.__EO_SHELL_PUSH__ && window.__EO_SHELL_PUSH__({})",
            link::js_literal(&link::push_message(channel, payload))
        );
        for window in self.app.webview_windows().values() {
            let _ = window.eval(&script);
        }
    }

    async fn watch_exit(self: Arc<Self>, exit: tokio::sync::oneshot::Receiver<Option<i32>>) {
        let code = exit.await.ok().flatten();
        let (quitting, exit_code) = {
            let state = lock(&self.state);
            (state.quitting, state.exit_code)
        };
        if quitting {
            self.app.exit(exit_code.unwrap_or(0));
            return;
        }
        // Nothing asked it to stop. Under Electron this is the app crashing; here the windows
        // would stay up over nothing, so the person is told and the shell goes too.
        let said = code.map_or_else(
            || "it was stopped by a signal".to_owned(),
            |code| format!("it exited with code {code}"),
        );
        eprintln!("[eo-shell] the backend stopped unexpectedly: {said}");
        lock(&self.state).quitting = true;
        dialogs::error_box(
            self.app.clone(),
            "EO stopped".into(),
            format!("EO's backend stopped unexpectedly ({said}). Its log is in the terminal EO was started from."),
        )
        .await;
        self.app.exit(1);
    }

    // ─── Platform calls ───

    /// One Platform call, and its reply. `None` when there is none to send now: `exit` has none,
    /// `quit` has sent its own, and `openUserInterface` is answered when the page loads.
    async fn call(
        self: &Arc<Self>,
        id: u64,
        method: &str,
        args: Value,
    ) -> Option<Result<Value, String>> {
        let app = self.app.clone();
        let args_ = Args(&args);
        let value = match method {
            "pickDirectory" => json!(dialogs::pick_directory(app, args.clone()).await),
            "pickFile" => json!(dialogs::pick_file(app, args.clone()).await),
            "saveFile" => json!(dialogs::save_file(app, args.clone()).await),
            "openPath" => {
                let path = args_.string("path");
                json!(match app.opener().open_path(path, None::<&str>) {
                    Ok(()) => String::new(),
                    Err(error) => error.to_string(),
                })
            }
            "openExternal" => {
                if let Err(error) = app.opener().open_url(args_.string("url"), None::<&str>) {
                    eprintln!("[eo-shell] could not open a link: {error}");
                }
                Value::Null
            }
            "notify" => {
                let mut notification = app
                    .notification()
                    .builder()
                    .title(args_.string("title"))
                    .body(args_.string("body"));
                if let Some(id) = args_.i64("id").and_then(|id| i32::try_from(id).ok()) {
                    notification = notification.id(id);
                }
                if let Err(error) = notification.show() {
                    eprintln!("[eo-shell] notification not shown: {error}");
                }
                Value::Null
            }
            "askQuestion" => json!(dialogs::ask(app, Question::from_args(&args_)).await),
            "showErrorBox" => {
                dialogs::error_box(app, args_.string("title"), args_.string("message")).await;
                Value::Null
            }
            "openUserInterface" => {
                if let Err(error) = self.open_main() {
                    return Some(Err(format!("the main window could not be opened: {error}")));
                }
                let mut state = lock(&self.state);
                if state.main_loaded {
                    Value::Null
                } else {
                    // Answered by `main_page_loaded`.
                    state.load_waiters.push(id);
                    return None;
                }
            }
            "openCanvas" => json!(
                self.open_secondary(CANVAS, Some(args_.string("path")))
                    .is_ok()
            ),
            "closeCanvas" => {
                if let Some(window) = self.window(CANVAS) {
                    let _ = window.close();
                }
                Value::Null
            }
            "openDebug" => json!(self.open_secondary(DEBUG, None).is_ok()),
            "setTitleBarColours" => json!(
                self.set_title_bar_colours(&args_.string("color"), &args_.string("symbolColor"))
            ),
            "setBadgeCount" => {
                let count = args_.i64("count").unwrap_or(0);
                if let Some(window) = self.window(MAIN) {
                    // Supported on macOS and some Linux desktops; nothing elsewhere, as Electron.
                    let _ = window.set_badge_count((count > 0).then_some(count));
                }
                Value::Null
            }
            "showWindow" => {
                self.show_main();
                Value::Null
            }
            "quit" => {
                // Answered before stdin closes, which is what ends the backend.
                self.reply(id, Some(Ok(Value::Null)));
                self.quit();
                return None;
            }
            // With no backend there is no exit to wait for: the core performed its quit after
            // stopping what it runs (`core::quit`), so the shell goes now (rust/W8.md, L1).
            "exit" if self.node_free => {
                let code = args_
                    .i64("code")
                    .and_then(|code| i32::try_from(code).ok())
                    .unwrap_or(0);
                {
                    let mut state = lock(&self.state);
                    state.quitting = true;
                    state.exit_code = Some(code);
                }
                self.close_everything();
                self.app.exit(code);
                return None;
            }
            "exit" => {
                let code = args_
                    .i64("code")
                    .and_then(|code| i32::try_from(code).ok())
                    .unwrap_or(0);
                {
                    let mut state = lock(&self.state);
                    state.quitting = true;
                    state.exit_code = Some(code);
                }
                self.close_everything();
                return None;
            }
            other => return Some(Err(format!("the shell has no Platform method {other}"))),
        };
        Some(Ok(value))
    }

    // ─── Windows ───

    fn open_main(self: &Arc<Self>) -> tauri::Result<()> {
        if self.window(MAIN).is_some() {
            return Ok(());
        }
        let recovery = MainRecovery::new();
        {
            let mut state = lock(&self.state);
            state.main_loaded = false;
            state.recovery = Some(Arc::clone(&recovery));
        }
        let colours = self.colours();
        let shell = Arc::clone(self);
        ui::create_main(
            &self.app,
            (&colours.0, &colours.1),
            recovery,
            move |window| shell.main_page_loaded(window),
        )?;
        self.report();
        Ok(())
    }

    fn main_page_loaded(&self, window: &WebviewWindow) {
        let (waiters, own) = {
            let mut state = lock(&self.state);
            state.main_loaded = true;
            (
                std::mem::take(&mut state.load_waiters),
                std::mem::take(&mut state.own_load_waiters),
            )
        };
        for waiting in own {
            let _ = waiting.send(Ok(Value::Null));
        }
        let colours = self.colours();
        let full_screen = window.is_fullscreen().unwrap_or(false);
        let maximized = window.is_maximized().unwrap_or(false);
        self.chrome(json!({ "color": colours.0, "symbolColor": colours.1, "fullScreen": full_screen, "maximized": maximized }));
        for id in waiters {
            self.reply(id, Some(Ok(Value::Null)));
        }
    }

    /// What a second launch and a clicked notification ask for: the main window, in front.
    pub fn show_main(self: &Arc<Self>) {
        match self.window(MAIN) {
            Some(window) => ui::raise(&window),
            None => {
                if let Err(error) = self.open_main() {
                    eprintln!("[eo-shell] the main window could not be opened: {error}");
                }
            }
        }
    }

    fn open_secondary(self: &Arc<Self>, label: &str, path: Option<String>) -> tauri::Result<()> {
        if let Some(window) = self.window(label) {
            // Raised rather than remade or reloaded: it holds tabs, or the run it was on.
            ui::raise(&window);
            return Ok(());
        }
        let saved =
            ui::bounds_path(&self.user_data, label).and_then(|path| bounds::read_saved(&path));
        let areas = ui::work_areas(&self.app);
        let window = if label == CANVAS {
            let hash = path.unwrap_or_else(|| "/".into());
            ui::create_secondary(
                &self.app,
                CANVAS,
                ui::app_path(Some("window=canvas"), Some(&hash)),
                "Canvas",
                &ui::CANVAS_SIZES,
                saved,
                &areas,
            )?
        } else {
            ui::create_secondary(
                &self.app,
                DEBUG,
                ui::app_path(Some("window=debug"), Some("/")),
                "Debug",
                &ui::DEBUG_SIZES,
                saved,
                &areas,
            )?
        };
        if let Some(bounds) = ui::normal_bounds(&window) {
            lock(&self.state).normal.insert(label.to_owned(), bounds);
        }
        self.report();
        Ok(())
    }

    /// Colours the drawn window controls, as `platform.setTitleBarColours` does: not on macOS,
    /// and not without a main window, and a colour not applied is not kept.
    fn set_title_bar_colours(&self, color: &str, symbol_color: &str) -> bool {
        if cfg!(target_os = "macos") || self.window(MAIN).is_none() {
            return false;
        }
        lock(&self.state).title_bar = Some((color.to_owned(), symbol_color.to_owned()));
        self.chrome(json!({ "color": color, "symbolColor": symbol_color }));
        true
    }

    /// The main window's web content process went where only the app hears it (macOS).
    #[cfg(target_os = "macos")]
    pub fn main_process_gone(&self, reason: &str, exit_code: Option<i32>) {
        let recovery = lock(&self.state).recovery.clone();
        if let (Some(recovery), Some(window)) = (recovery, self.window(MAIN)) {
            recovery.process_gone(&window, reason, exit_code);
        }
    }

    /// The desktop's button layout changed: the overlay moves its controls (ui.rs
    /// `watch_button_layout`).
    pub fn button_layout_changed(&self, layout: &ui::ButtonLayout) {
        self.chrome(json!({ "leading": layout.leading, "trailing": layout.trailing }));
    }

    /// Tells the main window's `bridge.js` about its chrome.
    fn chrome(&self, update: Value) {
        if let Some(window) = self.window(MAIN) {
            let _ = window.eval(format!(
                "window.__EO_SHELL_CHROME__ && window.__EO_SHELL_CHROME__({})",
                link::js_literal(&update)
            ));
        }
    }

    /// Sends `state` if anything in it changed.
    fn report(&self) {
        let canvas = self.window(CANVAS).is_some();
        let main_window = self.window(MAIN).is_some();
        let (window, changed) = {
            let mut state = lock(&self.state);
            let window = WindowState {
                full_screen: state.full_screen,
                canvas,
                online: state.online,
            };
            let changed = state.reported != Some((window, main_window));
            state.reported = Some((window, main_window));
            (window, changed)
        };
        if changed {
            // The canvas and the view follow the windows while the core owns `view`.
            if self.owns.has(eo_core::view::NAME) {
                drop(self.core.call(
                    "core.view.reported",
                    json!({ "canvas": window.canvas, "mainWindow": main_window }),
                ));
            }
            self.link.send(&ToBackend::State {
                window,
                main_window,
            });
        }
    }

    // ─── Closing ───

    /// Asks the backend before closing the main window or quitting. False when there is
    /// nobody to ask, and the close should simply go ahead. With no backend the core's quit is
    /// asked (`core.quit.requestClose`, rust/W8.md D1), as `eo-core-host` asks it.
    fn ask_to_close(self: &Arc<Self>, kind: CloseKind) -> bool {
        if lock(&self.state).quitting {
            return false;
        }
        if self.node_free {
            let answer = self.core.call(
                &format!("core.{}.requestClose", eo_core::quit::NAME),
                json!({}),
            );
            let shell = Arc::clone(self);
            tauri::async_runtime::spawn(async move {
                let prevented = match answer.await {
                    Ok(decided) => decided["prevented"].as_bool().unwrap_or(false),
                    Err(error) => {
                        eprintln!("[eo-shell] the core did not decide the close: {error}");
                        false
                    }
                };
                if !prevented {
                    shell.close_as_decided(kind);
                }
            });
            return true;
        }
        if !self.link.alive() {
            return false;
        }
        let id = self.link.next_id();
        lock(&self.state).asked.insert(id, kind);
        if self.link.send(&ToBackend::CloseRequested { id, kind }) {
            true
        } else {
            lock(&self.state).asked.remove(&id);
            false
        }
    }

    fn decided(&self, id: u64, prevented: bool) {
        let Some(kind) = lock(&self.state).asked.remove(&id) else {
            return;
        };
        if prevented {
            // The backend calls `quit` itself when it is ready.
            return;
        }
        self.close_as_decided(kind);
    }

    /// A close nobody prevented: the main window goes, or EO does.
    fn close_as_decided(&self, kind: CloseKind) {
        match kind {
            CloseKind::Window => {
                if let Some(window) = self.window(MAIN) {
                    let _ = window.destroy();
                }
            }
            CloseKind::Quit => self.quit(),
        }
    }

    /// `quit`: every window closes without asking again, and the backend is told to stop; the
    /// shell exits when it has. With no backend, the shell exits now: the core's quit has
    /// already stopped what it runs (rust/W8.md, L1).
    fn quit(&self) {
        let code = {
            let mut state = lock(&self.state);
            state.quitting = true;
            state.exit_code.unwrap_or(0)
        };
        self.close_everything();
        if self.node_free {
            self.app.exit(code);
        }
    }

    fn close_everything(&self) {
        for (label, window) in self.app.webview_windows() {
            self.remember_bounds(&label);
            let _ = window.destroy();
        }
        self.link.close_stdin();
    }

    fn remember_bounds(&self, label: &str) {
        let Some(path) = ui::bounds_path(&self.user_data, label) else {
            return;
        };
        if let Some(window) = self.window(label)
            && let Some(bounds) = ui::normal_bounds(&window)
        {
            lock(&self.state).normal.insert(label.to_owned(), bounds);
        }
        if let Some(bounds) = lock(&self.state).normal.get(label).copied() {
            bounds::write_saved(&path, bounds);
        }
    }

    // ─── Tauri's events ───

    pub fn on_window_event(self: &Arc<Self>, label: &str, event: &WindowEvent) {
        match event {
            WindowEvent::CloseRequested { api, .. } => {
                if label == MAIN {
                    if self.ask_to_close(CloseKind::Window) {
                        api.prevent_close();
                    }
                } else {
                    // Written on the way out: `close` is the last moment the bounds can be read.
                    self.remember_bounds(label);
                }
            }
            WindowEvent::Destroyed => {
                if label == MAIN {
                    // The canvas and the debug window are windows onto this one, and go with it.
                    for other in [CANVAS, DEBUG] {
                        if let Some(window) = self.window(other) {
                            self.remember_bounds(other);
                            let _ = window.destroy();
                        }
                    }
                    let mut state = lock(&self.state);
                    state.full_screen = false;
                    state.main_loaded = false;
                }
                self.report();
            }
            WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
                let Some(window) = self.window(label) else {
                    return;
                };
                if label == MAIN {
                    self.main_resized(&window);
                } else if let Some(bounds) = ui::normal_bounds(&window) {
                    lock(&self.state).normal.insert(label.to_owned(), bounds);
                }
            }
            _ => {}
        }
    }

    /// Full screen has no window controls and nothing to drag (EO-668): the renderer is told
    /// with `window:changed`, as Electron's `enter-full-screen` and `leave-full-screen` tell it.
    fn main_resized(&self, window: &WebviewWindow) {
        let full_screen = window.is_fullscreen().unwrap_or(false);
        let maximized = window.is_maximized().unwrap_or(false);
        let changed = {
            let mut state = lock(&self.state);
            let changed = state.full_screen != full_screen;
            state.full_screen = full_screen;
            changed
        };
        self.chrome(json!({ "fullScreen": full_screen, "maximized": maximized }));
        if changed {
            // `state` first, so the renderer's `window:state` asked on hearing the push is
            // answered from the new one: both travel in order on the same pipe.
            self.report();
            self.push("push:window:changed", Some(&json!({})));
        }
    }

    pub fn on_run_event(self: &Arc<Self>, event: &RunEvent) {
        match event {
            RunEvent::WindowEvent { label, event, .. } => self.on_window_event(label, event),
            // The last window closed, or the person or the OS asked to quit. Only the shell's
            // own `exit` (a code) goes straight through; everything else waits on the backend.
            RunEvent::ExitRequested {
                code: None, api, ..
            } if self.ask_to_close(CloseKind::Quit)
                || (lock(&self.state).quitting && self.link_running()) =>
            {
                api.prevent_exit();
            }
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } if self.window(MAIN).is_none() => self.show_main(),
            _ => {}
        }
    }

    /// Whether the backend process is still there, whether or not its stdin is open.
    fn link_running(&self) -> bool {
        !self.link.exited()
    }

    /// For `eo_chrome`: the main window's controls and its drag region.
    pub fn chrome_action(self: &Arc<Self>, window: &WebviewWindow, action: &str) -> Value {
        if window.label() != MAIN {
            return Value::Null;
        }
        match action {
            "drag" => {
                let _ = window.start_dragging();
            }
            "minimize" => {
                let _ = window.minimize();
            }
            "toggleMaximize" => {
                if window.is_maximized().unwrap_or(false) {
                    let _ = window.unmaximize();
                } else {
                    let _ = window.maximize();
                }
            }
            "close" => {
                let _ = window.close();
            }
            "toggleFullScreen" => {
                let full_screen = window.is_fullscreen().unwrap_or(false);
                let _ = window.set_fullscreen(!full_screen);
            }
            // Asked like any quit; with nobody to ask, it simply quits.
            "quit" if !self.ask_to_close(CloseKind::Quit) => self.quit(),
            _ => {}
        }
        json!({ "maximized": window.is_maximized().unwrap_or(false) })
    }
}

/// Hands a push a Rust write caused to the backend, which emits it as its own (LINK.md); with no
/// backend (rust/W8.md, L1), to the windows, as the backend's own push reaches them.
struct BackendPusher {
    link: Arc<Link>,
    /// With no backend: the shell, once it exists, whose windows hear the push.
    windows: Option<Arc<ShellMachine>>,
}

impl ported::write::Pusher for BackendPusher {
    fn push(&self, channel: &str, payload: Value) {
        let Some(windows) = &self.windows else {
            self.link.send(&ToBackend::Pushed {
                channel: channel.to_owned(),
                payload,
                heard: self.link.heard(),
            });
            return;
        };
        // Before the shell exists there is no window to tell.
        let Some(shell) = windows.shell() else {
            return;
        };
        // What `startMain`'s listeners did with a push, as `eo-core-host` does it with no
        // backend: the assistant's watcher first (C8a), then the windows, then the inbox read
        // again in the supervisor's window (B1).
        if channel == "items:changed" {
            eo_core::channels::assist_view::heard_push(&shell.core, channel, &payload);
        }
        shell.push(&format!("push:{channel}"), Some(&payload));
        eo_core::boot::heard_push(&shell.core, &shell.owns, channel);
    }

    /// To the backend's listeners, and to the core's own subscribers once it owns `core`
    /// (`Answering::heard_write`, rust/W8.md LD-1); with no backend, to the core's alone.
    fn effect(&self, effect: Value) {
        self.link.door.heard_write(&effect, self.windows.is_none());
        if self.windows.is_none() {
            self.link.send(&ToBackend::Effect { effect });
        }
    }

    fn ask(&self, question: &str, args: Value) -> ported::write::Asked {
        if let Some(answered) = self.link.door.ask(question, &args) {
            return answered;
        }
        if self.windows.is_some() {
            let refused = format!(
                "EO's Node backend is not running in this launch, so \"{question}\" could not be asked"
            );
            return Box::pin(std::future::ready(Err(refused)));
        }
        self.link.ask(question, args)
    }

    fn forward(&self, request: Request) -> Answer {
        if self.windows.is_some() {
            return Refusal.forward(request);
        }
        self.link.invoke(request)
    }
}

/// Where the core's announcements go while Node holds their listeners: the same `effect` line.
/// With no backend no listener is Node's, so the core's bus tells its own and nothing is sent.
impl eo_core::Relay for BackendPusher {
    fn effect(&self, effect: Value) {
        if self.windows.is_none() {
            self.link.send(&ToBackend::Effect { effect });
        }
    }

    fn comment_heard(&self, comment_id: &str) {
        self.link.comment_heard(comment_id);
    }
}

/// The windows the core boots into with no backend (rust/W8.md, B1 and L1): this shell's, as
/// `eo-core-host`'s `HostWindow` plays them for the harness.
struct ShellWindow(Arc<Shell>);

impl eo_core::boot::Window for ShellWindow {
    /// What the shell does when a backend says `ready`: the loops of what the core owns started,
    /// and the updater's first answer.
    fn served(&self) {
        let shell = &self.0;
        shell.core.run(|_| {
            eo_core::jobs::start_installed();
        });
        if shell.owns.has(eo_core::view::NAME) {
            shell.updates.started(&BackendPusher {
                link: Arc::clone(&shell.link),
                windows: shell.node_free.then(|| Arc::clone(&shell.machine)),
            });
        }
    }

    /// `openUserInterface`: the main window opened, answered once its page has loaded.
    fn open_user_interface(&self) -> eo_core::boot::Boxed<Result<Value, String>> {
        let shell = &self.0;
        if let Err(error) = shell.open_main() {
            let refused = format!("the main window could not be opened: {error}");
            return Box::pin(std::future::ready(Err(refused)));
        }
        let (answer, answered) = tokio::sync::oneshot::channel();
        {
            let mut state = lock(&shell.state);
            if state.main_loaded {
                return Box::pin(std::future::ready(Ok(Value::Null)));
            }
            state.own_load_waiters.push(answer);
        }
        Box::pin(async move {
            answered
                .await
                .unwrap_or_else(|_| Err("the main window went away before it loaded".to_owned()))
        })
    }

    fn background(&self, work: eo_core::boot::Boxed<()>) {
        tauri::async_runtime::spawn(work);
    }
}

/// The shell, as the core's subsystems ask things of the machine (`core::machine`): each call
/// performed as the backend's would be. Set once the shell exists, which is after the core.
struct ShellMachine(OnceLock<Weak<Shell>>);

impl ShellMachine {
    /// The shell, once it exists and while it does.
    fn shell(&self) -> Option<Arc<Shell>> {
        self.0.get().and_then(Weak::upgrade)
    }
}

impl eo_core::machine::Machine for ShellMachine {
    fn perform(&self, method: &str, args: Value) {
        let Some(shell) = self.0.get().and_then(Weak::upgrade) else {
            return;
        };
        let method = method.to_owned();
        tauri::async_runtime::spawn(async move {
            if let Some(Err(error)) = shell.call(0, &method, args).await {
                eprintln!("[eo-shell] the core's {method} could not be performed: {error}");
            }
        });
    }

    /// A question the core asks the person (the quit's, rust/W8.md D1), on the dialog a
    /// backend's `askQuestion` gets.
    fn ask(&self, method: &str, args: Value) -> eo_core::machine::Asked {
        let Some(shell) = self.0.get().and_then(Weak::upgrade) else {
            let refused = format!("the shell is gone, so {method} could not be asked");
            return Box::pin(std::future::ready(Err(refused)));
        };
        let method = method.to_owned();
        Box::pin(async move {
            shell.call(0, &method, args).await.unwrap_or_else(|| {
                Err(format!(
                    "the shell answers {method} later, which the core cannot wait for"
                ))
            })
        })
    }
}

/// The shell, as the ported platform channels see it. Weak, since the shell holds the router
/// that holds this.
struct ShellPlatform(Weak<Shell>);

impl ported::platform::Platform for ShellPlatform {
    fn version(&self) -> String {
        self.0
            .upgrade()
            .map(|shell| shell.app.package_info().version.to_string())
            .unwrap_or_default()
    }

    fn is_full_screen(&self) -> bool {
        self.0
            .upgrade()
            .is_some_and(|shell| shell.window(MAIN).is_some() && lock(&shell.state).full_screen)
    }

    fn set_title_bar_colours(&self, color: &str, symbol_color: &str) -> bool {
        self.0
            .upgrade()
            .is_some_and(|shell| shell.set_title_bar_colours(color, symbol_color))
    }
}

/// `eo_invoke`: a window's contract call.
#[tauri::command]
pub async fn eo_invoke(
    window: WebviewWindow,
    channel: String,
    payload: Value,
    has_payload: bool,
) -> Value {
    let Some(shell) = Shell::get(window.app_handle()) else {
        return link::ipc_error("EO's shell has not finished starting.");
    };
    shell
        .invoke(
            window.label(),
            channel,
            link::renderer_payload(payload, has_payload),
        )
        .await
}

/// `eo_chrome`: what `bridge.js`'s window controls and drag region ask of the main window, and
/// its inspector shortcut of any window.
#[tauri::command]
pub fn eo_chrome(window: WebviewWindow, action: String) -> Value {
    // Every window's, not only the main one's.
    if action == "toggleDevTools" {
        ui::toggle_devtools(&window);
        return Value::Null;
    }
    match Shell::get(window.app_handle()) {
        Some(shell) => shell.chrome_action(&window, &action),
        None => Value::Null,
    }
}
