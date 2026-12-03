//! The core without windows: `eo-core-host` (`src/bin/eo-core-host.rs`), the Rust side of the
//! link for the scenario harness's `mixed:<owns>` configuration (rust/CORE.md §3.1).
//!
//! It is what `shell.rs` is, minus Tauri: it starts the core with the subsystems it is told to own,
//! answers the backend's `call core.*`, hears the backend's `effect`s, sends the core's effects and
//! the ported writes' pushes, asks the backend its `ask`s, and carries a window's `invoke` through
//! the same [`Router`] of ported channels, which answers in Rust or forwards to the backend.
//!
//! What is not the shell's is where the far ends are. Everything arrives on one input and leaves
//! on one output, one JSON object per line (apps/shell/LINK.md, "The core host"):
//!
//! - the backend's lines, verbatim (apps/shell/LINK.md, "Backend → shell"), which the harness relays from an
//!   in-process `startMain`; and this host's lines to the backend, verbatim ("Shell → backend"),
//!   which the harness relays back;
//! - the harness's own lines, `{ "t": "harness", "op": … }` both ways: the windows (an `invoke`
//!   in, its `result` and every `push` out), the person and the machine (`event`), the Platform
//!   calls the shell would perform (out as `call`, answered by `reply`), virtual time (`time`,
//!   `sleep`), ids (`id`), and the quiescence query (`quiet`).
//!
//! Time and ids are the harness's, so a scenario reads the same in `ts` and `mixed`:
//!
//! - `--clock virtual --start <ms>`: [`VirtualTime`]. The harness moves Node's fake timers and
//!   this clock to the same instant before either side's timers fire, then fires both.
//! - `--ids harness`: every id the core or a ported write mints is asked of the harness, which
//!   answers from the one counter the TypeScript mints from (`scenarioUuidv7`). Two counters,
//!   however alike, would mint the same id twice or in another order the moment both sides mint
//!   between two observations; one counter cannot.
//!
//! And for the harness's `rust` configuration, where there is no backend at all:
//!
//! - `--no-backend`: what the core would hand a backend to announce is observed on its side
//!   instead (rust/W8.md, H1): a ported write's or a subsystem's push goes to the windows as the
//!   harness's `push`, as the backend's own would have, and every effect the core would relay to
//!   Node's listeners is the harness's `effect`, as F1 made the core's `stateChanged`. What it
//!   still asks or forwards goes out as before, for the harness to refuse by name.

use std::collections::HashMap;
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot};

use super::actor::{self, Config, CoreHandle, Install};
use super::bus::Relay;
use super::clock::{Clock, SystemClock};
use super::ids::{Ids, Uuidv7, uuidv7};
use super::machine::Machine;
use super::owns::RustOwns;
use super::timers::{Timers, TokioTimers, VirtualTime};
use crate::link::{CloseKind, FromBackend, Keychain, ToBackend, WindowState, ipc_error};
use crate::ported;
use crate::router::{Answer, Fallback, Request, Router};

pub const USAGE: &str = "usage: eo-core-host [--owns <subsystem>,…] [--clock system | --clock virtual --start <ms>] [--ids uuidv7 | --ids harness] [--prompts <dir>] [--node <path>] [--module-host <moduleHost.mjs>] [--npm-registry <url>] [--rust-off <subsystem>,…] [--no-backend]";

/// How long a harness id may take before the host mints its own and says so.
const ID_WAIT: Duration = Duration::from_secs(30);

/// Where the core's `Date.now()` and timers come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockChoice {
    /// The machine's: tokio's timers and the wall clock, as the shell runs.
    System,
    /// The harness's: [`VirtualTime`], starting at `start_ms`.
    Virtual { start_ms: i64 },
}

/// Where the core's ids come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdsChoice {
    /// The process's UUIDv7s, as the shell mints.
    Uuidv7,
    /// Asked of the harness, one `id` line each.
    Harness,
}

/// What `eo-core-host` is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub owns: RustOwns,
    pub clock: ClockChoice,
    pub ids: IdsChoice,
    /// The role prompts the ported agent channels read; the development build's by default.
    pub prompts: Option<PathBuf>,
    /// The Node a module host runs on: `EO_SHELL_NODE` or `node`, as the shell's, by default.
    pub node: Option<PathBuf>,
    /// `moduleHost.mjs`: beside the development backend, as the shell's, by default.
    pub module_host: Option<PathBuf>,
    /// The npm registry the runtime manager fetches from: the real one by default, a fake one the
    /// harness serves on the loopback when it says so.
    pub npm_registry: Option<String>,
    /// Whether a backend is at the other end of the link: true unless `--no-backend` (the
    /// harness's `rust`), when the core's pushes and effects are observed on its side.
    pub backend: bool,
}

/// The command line, without the program's name.
pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut owns = RustOwns::none();
    let mut clock = None;
    let mut start = None;
    let mut ids = IdsChoice::Uuidv7;
    let mut prompts = None;
    let mut node = None;
    let mut module_host = None;
    let mut npm_registry = None;
    let mut rust_off = None;
    let mut backend = true;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => {
                (flag.to_owned(), Some(value.to_owned()))
            }
            _ => (arg, None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--owns" => {
                let listed = value()?;
                owns = RustOwns::of(
                    listed
                        .split(',')
                        .map(str::trim)
                        .filter(|name| !name.is_empty()),
                );
            }
            "--clock" => clock = Some(value()?),
            "--start" => {
                let text = value()?;
                start =
                    Some(text.parse::<i64>().map_err(|_| {
                        format!("--start is milliseconds since the epoch, not {text}")
                    })?);
            }
            "--ids" => {
                ids = match value()?.as_str() {
                    "uuidv7" => IdsChoice::Uuidv7,
                    "harness" => IdsChoice::Harness,
                    other => return Err(format!("--ids is uuidv7 or harness, not {other}")),
                }
            }
            "--prompts" => prompts = Some(PathBuf::from(value()?)),
            "--node" => node = Some(PathBuf::from(value()?)),
            "--module-host" => module_host = Some(PathBuf::from(value()?)),
            "--npm-registry" => npm_registry = Some(value()?),
            // `EO_RUST_OFF` for this launch, over what `--owns` names, read as a launch reads it
            // (`owns::with_rust_off`): the harness relaunching under the kill switch.
            "--rust-off" => rust_off = Some(value()?),
            // The harness's `rust`: nothing at the other end of the link (rust/W8.md, H1).
            "--no-backend" if inline.is_none() => backend = false,
            other => return Err(format!("{other} is not an option")),
        }
    }
    if let Some(rust_off) = rust_off {
        owns = super::owns::with_rust_off(&owns, &rust_off);
    }
    let clock = match (clock.as_deref(), start) {
        (None | Some("system"), None) => ClockChoice::System,
        (Some("virtual"), Some(start_ms)) => ClockChoice::Virtual { start_ms },
        (Some("virtual"), None) => return Err("--clock virtual needs --start <ms>".into()),
        (None | Some("system"), Some(_)) => {
            return Err("--start goes with --clock virtual".into());
        }
        (Some(other), _) => return Err(format!("--clock is system or virtual, not {other}")),
    };
    Ok(Options {
        owns,
        clock,
        ids,
        prompts,
        node,
        module_host,
        npm_registry,
        backend,
    })
}

/// What a hosted subsystem may be installed with: the database the backend writes, and this
/// launch's data directory.
pub struct Context {
    pub user_data: PathBuf,
    pub store: Arc<ported::store::Store>,
    pub writer: Arc<ported::write::Writer>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn Ids>,
    /// The keychain the harness's `hello` names, which module secrets decrypt with.
    pub keychain: Keychain,
    /// Which Node runs which `moduleHost.mjs`.
    pub module_host: super::jobs::module_host::ModuleHostCommand,
    /// Where a subsystem's pushes go: the backend, which emits them as its own.
    pub pusher: Arc<dyn ported::write::Pusher>,
    /// Where its Platform calls go: the harness, which plays the windows.
    pub machine: Arc<dyn Machine>,
    /// The npm registry the runtime manager fetches from.
    pub npm_registry: String,
    /// What the MCP hosts say their version is: `hello.version`.
    pub version: String,
    /// The router, for a tool's channels, once it is built.
    pub routed: Arc<super::mcp::Routed>,
}

/// The subsystems `owns` names, ready to install, or why one cannot be hosted. Each wave adds its
/// subsystem here (W1: `jobs`, as `shell.rs` installs it, its loops started once the backend is
/// ready), and `test` is the W0 one that exists for tests ([`actor::Echo`]).
pub fn subsystems(owns: &RustOwns, context: &Context) -> Result<Vec<(String, Install)>, String> {
    owns.names()
        .into_iter()
        .map(|name| match name.as_str() {
            "test" => Ok(vec![actor::echo()]),
            super::jobs::NAME => Ok(vec![super::jobs::install(super::jobs::Config {
                store: Arc::clone(&context.store),
                writer: Arc::clone(&context.writer),
                clock: Arc::clone(&context.clock),
                ids: Arc::clone(&context.ids),
                check: Arc::new(super::jobs::module_host::ModuleHost::new(
                    context.module_host.clone(),
                    context.user_data.clone(),
                    super::jobs::module_host::KeychainSource::Known(context.keychain.clone()),
                )),
                attachments: Some(context.user_data.join("attachments")),
                interval: super::jobs::MINUTE,
            })]),
            super::outbound::NAME => Ok(super::outbound::install(super::outbound::Config {
                store: Arc::clone(&context.store),
                writer: Arc::clone(&context.writer),
                interval: super::outbound::DAILY,
                user_data: context.user_data.clone(),
                keychain: context.keychain.clone(),
            })),
            super::notifier::NAME => Ok(vec![super::notifier::install(super::notifier::Config {
                store: Arc::clone(&context.store),
                pusher: Arc::clone(&context.pusher),
                machine: Arc::clone(&context.machine),
            })]),
            super::view::NAME => Ok(vec![super::view::install(super::view::Config {
                pusher: Arc::clone(&context.pusher),
                machine: Arc::clone(&context.machine),
            })]),
            super::runtimes::NAME => Ok(vec![super::runtimes::install(super::runtimes::Config {
                store: Arc::clone(&context.store),
                writer: Arc::clone(&context.writer),
                machine: Arc::clone(&context.machine),
                user_data: context.user_data.clone(),
                keychain: context.keychain.clone(),
                registry: context.npm_registry.clone(),
                codex_home: None,
            })]),
            super::mcp::NAME => Ok(vec![super::mcp::install(super::mcp::Config {
                store: Arc::clone(&context.store),
                writer: Arc::clone(&context.writer),
                user_data: context.user_data.clone(),
                keychain: context.keychain.clone(),
                version: context.version.clone(),
                dispatch: Arc::clone(&context.routed) as Arc<dyn super::mcp::ChannelDispatch>,
            })]),
            // W6's adapters run in the provider host, a child of the backend
            // (rust/eo-provider-host): the core holds nothing of theirs, and the backend reads
            // the name in `hello.rustOwns`.
            provider if super::owns::PROVIDERS.contains(&provider) => Ok(Vec::new()),
            // W8's switch for the developer pack in Rust (rust/W8.md, "The pack moves dark behind
            // its own name"), the harness's `m10`: nothing of its own to install. It implies
            // `core`, whose supervisor asks the installed Rust pack what a pack contributes
            // (`install::Config::rust_pack`, R1).
            super::owns::PACK_DEVELOPER => Ok(Vec::new()),
            // The loop (rust/W7D.md, S5), dark: the supervisor, then the channels that reach it.
            super::owns::CORE => Ok(vec![
                super::supervisor::install::install(super::supervisor::install::Config {
                    user_data: context.user_data.clone(),
                    writer: Arc::clone(&context.writer),
                    pusher: Arc::clone(&context.pusher),
                    keychain: context.keychain.clone(),
                    provider_host: None,
                    module_host: Some(context.module_host.clone()),
                    rust_pack: owns.has(super::owns::PACK_DEVELOPER),
                }),
                super::supervisor::install::channels(Arc::clone(&context.writer)),
            ]),
            other => Err(format!(
                "the core has no subsystem {other} to host: add it to core::host::subsystems"
            )),
        })
        .collect::<Result<Vec<_>, String>>()
        .map(|installs| installs.into_iter().flatten().collect())
}

/// Where the host's lines go: one whole line at a time, from any thread.
pub trait Out: Send + Sync {
    /// Writes `line` and its newline. False once nobody is reading.
    fn line(&self, line: &str) -> bool;
}

/// This process's stdout.
#[derive(Default)]
pub struct StdoutLines(Mutex<()>);

impl Out for StdoutLines {
    fn line(&self, line: &str) -> bool {
        use std::io::Write;
        let _one_at_a_time = lock(&self.0);
        let mut stdout = std::io::stdout().lock();
        stdout
            .write_all(line.as_bytes())
            .and_then(|()| stdout.write_all(b"\n"))
            .and_then(|()| stdout.flush())
            .is_ok()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A harness line: `{ "t": "harness", "op": op, …fields }`.
fn harness_line(op: &str, fields: Value) -> String {
    let mut line = Map::new();
    line.insert("t".into(), "harness".into());
    line.insert("op".into(), op.into());
    if let Value::Object(fields) = fields {
        line.extend(fields);
    }
    Value::Object(line).to_string()
}

/// The host's half of the link to the backend, and its line to the harness: `backend.rs`'s
/// `Link`, on [`Out`] rather than a child's stdin.
struct Wire {
    out: Arc<dyn Out>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    asked: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    next_id: AtomicU64,
    open: AtomicBool,
    /// The newest comment the core has been told of, stamped on each push (S13b).
    heard: Mutex<Option<String>>,
    /// Whether a backend is at the other end (`Options::backend`).
    backend: bool,
}

impl Wire {
    fn new(out: Arc<dyn Out>, backend: bool) -> Self {
        Self {
            out,
            pending: Mutex::new(HashMap::new()),
            asked: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            open: AtomicBool::new(true),
            heard: Mutex::new(None),
            backend,
        }
    }

    /// A push the core made, for the backend to emit as its own; with no backend, to the windows
    /// as the harness's `push`, as the backend's own push reaches them (`channel` with its
    /// `push:` prefix).
    fn pushed(&self, channel: &str, payload: Value) -> bool {
        if !self.backend {
            return self.harness(
                "push",
                json!({ "channel": format!("push:{channel}"), "payload": payload }),
            );
        }
        let heard = lock(&self.heard).clone();
        self.backend(&ToBackend::Pushed {
            channel: channel.to_owned(),
            payload,
            heard,
        })
    }

    /// An effect for Node's listeners, which the backend applies as its own writes' and the
    /// harness observes there; with no backend, observed here, as the harness's `effect`.
    fn effect(&self, effect: Value) -> bool {
        if !self.backend {
            return self.harness("effect", json!({ "effect": effect }));
        }
        self.backend(&ToBackend::Effect { effect })
    }

    fn backend(&self, message: &ToBackend) -> bool {
        self.open.load(Ordering::SeqCst) && self.out.line(&message.encode())
    }

    fn harness(&self, op: &str, fields: Value) -> bool {
        self.open.load(Ordering::SeqCst) && self.out.line(&harness_line(op, fields))
    }

    fn invoke(&self, request: Request) -> Answer {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        lock(&self.pending).insert(id, answer);
        let sent = self.backend(&ToBackend::Invoke {
            id,
            window: request.window,
            channel: request.channel,
            payload: request.payload,
        });
        if !sent {
            lock(&self.pending).remove(&id);
            return Box::pin(async {
                ipc_error("EO's backend is not running, so this could not be answered.")
            });
        }
        Box::pin(async move {
            answered
                .await
                .unwrap_or_else(|_| ipc_error("EO's backend stopped before it answered."))
        })
    }

    fn ask(&self, question: &str, args: Value) -> ported::write::Asked {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        lock(&self.asked).insert(id, answer);
        let sent = self.backend(&ToBackend::Ask {
            id,
            question: question.to_owned(),
            args,
        });
        if !sent {
            lock(&self.asked).remove(&id);
            return Box::pin(async { Err("EO's backend is not running".to_owned()) });
        }
        Box::pin(async move {
            answered
                .await
                .unwrap_or_else(|_| Err("EO's backend stopped before it answered".to_owned()))
        })
    }

    fn resolve(&self, id: u64, result: Value) {
        if let Some(waiting) = lock(&self.pending).remove(&id) {
            let _ = waiting.send(result);
        }
    }

    fn answered(&self, id: u64, outcome: Result<Value, String>) {
        if let Some(waiting) = lock(&self.asked).remove(&id) {
            let _ = waiting.send(outcome);
        }
    }

    /// Nobody is at the other end any more: everything waiting is answered as the shell answers
    /// it when the backend has gone.
    fn close(&self) {
        self.open.store(false, Ordering::SeqCst);
        lock(&self.pending).clear();
        lock(&self.asked).clear();
    }
}

impl Fallback for Wire {
    fn forward(&self, request: Request) -> Answer {
        self.invoke(request)
    }
}

/// The ported writes' pushes, effects, asks and forwards, to the backend (`shell.rs`'s
/// `BackendPusher`).
struct Pusher(Arc<Wire>);

impl ported::write::Pusher for Pusher {
    fn push(&self, channel: &str, payload: Value) {
        self.0.pushed(channel, payload);
    }

    fn effect(&self, effect: Value) {
        self.0.effect(effect);
    }

    fn ask(&self, question: &str, args: Value) -> ported::write::Asked {
        self.0.ask(question, args)
    }

    fn forward(&self, request: Request) -> Answer {
        self.0.invoke(request)
    }
}

impl Relay for Pusher {
    fn effect(&self, effect: Value) {
        self.0.effect(effect);
    }

    fn comment_heard(&self, comment_id: &str) {
        super::bus::newest_comment(&mut lock(&self.0.heard), comment_id);
    }

    /// The core's own nudge, to the harness, which observes it as the backend's `stateChanged`
    /// (apps/shell/LINK.md, `effect`): on the one output, so in order with the backend's lines around it.
    fn state_changed(&self, promptly: bool) {
        self.0.harness(
            "effect",
            json!({ "effect": { "kind": "stateChanged", "promptly": promptly } }),
        );
    }
}

/// The core's Platform calls, to the harness, which plays the windows: `perform`, answered by
/// nothing, since the core reads nothing back (`core::machine`).
struct Performer(Arc<Wire>);

impl Machine for Performer {
    fn perform(&self, method: &str, args: Value) {
        self.0
            .harness("perform", json!({ "method": method, "args": args }));
    }
}

/// Ids asked of the harness: `{"op":"id","id":n}` out, `{"op":"id","id":n,"value":"…"}` back.
/// The answer is taken off the input by the reader thread itself, so a mint on the thread that
/// handles the other lines does not wait on that thread.
pub struct HarnessIds {
    out: Arc<dyn Out>,
    waiting: Mutex<HashMap<u64, std::sync::mpsc::Sender<String>>>,
    next: AtomicU64,
    closed: AtomicBool,
}

impl HarnessIds {
    pub fn new(out: Arc<dyn Out>) -> Self {
        Self {
            out,
            waiting: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
            closed: AtomicBool::new(false),
        }
    }

    /// The harness's answer to request `id`.
    pub fn answer(&self, id: u64, value: String) {
        if let Some(waiting) = lock(&self.waiting).remove(&id) {
            let _ = waiting.send(value);
        }
    }

    /// The harness has gone: nothing more will be answered.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        lock(&self.waiting).clear();
    }

    fn own(&self, why: &str) -> String {
        eprintln!("[eo-core-host] the harness gave no id ({why}); minting one here");
        uuidv7()
    }
}

impl Ids for HarnessIds {
    fn new_id(&self) -> String {
        if self.closed.load(Ordering::SeqCst) {
            return self.own("it has gone");
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = std::sync::mpsc::channel();
        lock(&self.waiting).insert(id, answer);
        if !self.out.line(&harness_line("id", json!({ "id": id }))) {
            lock(&self.waiting).remove(&id);
            return self.own("nobody is reading");
        }
        match answered.recv_timeout(ID_WAIT) {
            Ok(value) => value,
            Err(_) => {
                lock(&self.waiting).remove(&id);
                self.own("it did not answer")
            }
        }
    }
}

/// An `id` answer, read off a line without handing it on.
fn id_answer(line: &str) -> Option<(u64, String)> {
    if !line.contains("\"harness\"") || !line.contains("\"id\"") {
        return None;
    }
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("t")?.as_str()? != "harness" || value.get("op")?.as_str()? != "id" {
        return None;
    }
    Some((
        value.get("id")?.as_u64()?,
        value.get("value")?.as_str()?.to_owned(),
    ))
}

/// The windows, as the ported platform channels see them: what the harness has said.
#[derive(Default)]
struct Windows {
    main: bool,
    full_screen: bool,
}

struct Platform {
    version: String,
    windows: Mutex<Windows>,
}

impl ported::platform::Platform for Platform {
    fn version(&self) -> String {
        self.version.clone()
    }

    fn is_full_screen(&self) -> bool {
        let windows = lock(&self.windows);
        windows.main && windows.full_screen
    }

    fn set_title_bar_colours(&self, _color: &str, _symbol_color: &str) -> bool {
        !cfg!(target_os = "macos") && lock(&self.windows).main
    }
}

/// `hello.keychain`, as the harness wrote it.
fn keychain(hello: &Value) -> Keychain {
    let keychain = hello.get("keychain").unwrap_or(&Value::Null);
    let text = |key: &str| keychain.get(key).and_then(Value::as_str).map(str::to_owned);
    Keychain {
        scheme: match keychain.get("scheme").and_then(Value::as_str) {
            Some("darwin") => "darwin",
            Some("win32") => "win32",
            _ => "linux",
        },
        v10: text("v10"),
        v11: text("v11"),
        backend: text("backend").unwrap_or_else(|| "basic_text".into()),
        available: keychain
            .get("available")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

/// `hello` as the backend reads it: the harness's, with `rustOwns` decided here.
fn hello_line(hello: &Value, owns: &RustOwns) -> String {
    let mut line = Map::new();
    line.insert("t".into(), "hello".into());
    if let Some(fields) = hello.as_object() {
        for (key, value) in fields {
            if key != "t" && key != "rustOwns" {
                line.insert(key.clone(), value.clone());
            }
        }
    }
    line.insert("rustOwns".into(), json!(owns.names()));
    Value::Object(line).to_string()
}

/// A shell event the harness asks to be sent, as `ToBackend`.
fn shell_event(event: &Value) -> Option<ToBackend> {
    let flag = |key: &str| event.get(key).and_then(Value::as_bool).unwrap_or(false);
    Some(match event.get("name")?.as_str()? {
        "wake" => ToBackend::Wake,
        "state" => ToBackend::State {
            window: WindowState {
                full_screen: flag("fullScreen"),
                canvas: flag("canvas"),
                online: flag("online"),
            },
            main_window: flag("mainWindow"),
        },
        "notificationClicked" => ToBackend::NotificationClicked {
            id: event.get("id")?.as_i64()?,
        },
        "closeRequested" => ToBackend::CloseRequested {
            id: event.get("id")?.as_u64()?,
            kind: match event.get("kind")?.as_str()? {
                "quit" => CloseKind::Quit,
                _ => CloseKind::Window,
            },
        },
        _ => return None,
    })
}

struct Host {
    wire: Arc<Wire>,
    core: CoreHandle,
    owns: RustOwns,
    /// What the updater answers while the core owns `view`.
    updates: super::view::Updates,
    router: Router,
    time: Option<Arc<VirtualTime>>,
    platform: Arc<Platform>,
    /// Platform calls handed to the harness, by id, until it replies.
    calls: Mutex<HashMap<u64, String>>,
    /// Answers being worked out: invokes and core calls.
    pending: Arc<AtomicUsize>,
    /// Lines taken, quiescence queries apart.
    activity: AtomicU64,
}

impl Host {
    fn start(
        options: &Options,
        hello: &Value,
        out: Arc<dyn Out>,
        ids: Arc<dyn Ids>,
    ) -> Result<Self, String> {
        let user_data = hello
            .get("userDataPath")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .ok_or("the harness's hello has no userDataPath")?;
        let wire = Arc::new(Wire::new(out, options.backend));
        let (clock, timers, time): (Arc<dyn Clock>, Arc<dyn Timers>, _) = match options.clock {
            ClockChoice::System => (Arc::new(SystemClock), Arc::new(TokioTimers), None),
            ClockChoice::Virtual { start_ms } => {
                let time = Arc::new(VirtualTime::new(start_ms));
                (
                    Arc::clone(&time) as Arc<dyn Clock>,
                    Arc::clone(&time) as Arc<dyn Timers>,
                    Some(time),
                )
            }
        };
        let database = user_data.join("eo.db");
        let store = Arc::new(ported::store::Store::new(database.clone()));
        let writer = Arc::new(
            ported::write::Writer::new(
                database,
                Arc::clone(&clock),
                Arc::new(Pusher(Arc::clone(&wire))),
            )
            .with_ids(Arc::clone(&ids)),
        );
        let backend = crate::backend::backend_command(&|name| std::env::var_os(name));
        let mut module_host = super::jobs::module_host::ModuleHostCommand::beside_backend(
            backend.node,
            &backend.entry,
        );
        if let Some(node) = &options.node {
            module_host.node = node.clone().into_os_string();
        }
        if let Some(path) = &options.module_host {
            module_host.host_path.clone_from(path);
        }
        let routed = Arc::new(super::mcp::Routed::default());
        let context = Context {
            user_data: user_data.clone(),
            store: Arc::clone(&store),
            writer: Arc::clone(&writer),
            clock: Arc::clone(&clock),
            ids: Arc::clone(&ids),
            keychain: keychain(hello),
            module_host,
            pusher: Arc::new(Pusher(Arc::clone(&wire))),
            machine: Arc::new(Performer(Arc::clone(&wire))),
            npm_registry: options
                .npm_registry
                .clone()
                .unwrap_or_else(|| super::runtimes::REGISTRY.to_owned()),
            version: hello
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            routed: Arc::clone(&routed),
        };
        let core = actor::start_hosted(
            Config {
                owns: options.owns.clone(),
                clock,
                ids,
                relay: Arc::new(Pusher(Arc::clone(&wire))),
                subsystems: subsystems(&options.owns, &context)?,
            },
            timers,
        );
        let platform = Arc::new(Platform {
            version: hello
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            windows: Mutex::default(),
        });
        let prompts = options.prompts.clone().unwrap_or_else(|| {
            ported::registry::development_prompts_dir(&crate::backend::development_entry())
        });
        let mut router = ported::router(
            Arc::clone(&platform) as Arc<dyn ported::platform::Platform>,
            store,
            writer,
            Arc::new(ported::secrets::Secrets {
                keychain: keychain(hello),
                user_data,
            }),
            prompts,
        );
        let updates = super::view::Updates {
            packaged: hello
                .get("isPackaged")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            manual: hello.get("platform").and_then(Value::as_str) == Some("darwin"),
        };
        if options.owns.has(super::view::NAME) {
            router = super::view::register(router, &core, updates);
        }
        if options.owns.has(super::runtimes::NAME) {
            router = super::runtimes::register(router, &core);
        }
        if options.owns.has(super::mcp::NAME) {
            router = super::mcp::register(router, &core);
        }
        router = super::channels::register(router, &options.owns, &core);
        let _ = routed.0.set(router.clone());
        wire.out.line(&hello_line(hello, &options.owns));
        Ok(Self {
            wire,
            core,
            owns: options.owns.clone(),
            updates,
            router,
            time,
            platform,
            calls: Mutex::new(HashMap::new()),
            pending: Arc::new(AtomicUsize::new(0)),
            activity: AtomicU64::new(0),
        })
    }

    /// Answers `answer` off this line's turn, counting it as pending until it has.
    fn answer_later(&self, answer: impl std::future::Future<Output = ()> + Send + 'static) {
        let pending = Arc::clone(&self.pending);
        pending.fetch_add(1, Ordering::SeqCst);
        tokio::spawn(async move {
            answer.await;
            pending.fetch_sub(1, Ordering::SeqCst);
        });
    }

    fn take(&self, line: &str) {
        let parsed: Value = match serde_json::from_str(line) {
            Ok(parsed) => parsed,
            Err(error) => {
                eprintln!("[eo-core-host] ignored a line that is not JSON ({error}): {line}");
                return;
            }
        };
        if parsed.get("t").and_then(Value::as_str) == Some("harness") {
            let op = parsed.get("op").and_then(Value::as_str).unwrap_or_default();
            if op != "quiet" {
                self.activity.fetch_add(1, Ordering::SeqCst);
            }
            self.heard_from_harness(op, &parsed);
            return;
        }
        self.activity.fetch_add(1, Ordering::SeqCst);
        match FromBackend::decode(line) {
            Ok(message) => self.heard_from_backend(message),
            Err(error) => {
                eprintln!("[eo-core-host] ignored a line that is not the link's ({error}): {line}")
            }
        }
    }

    fn heard_from_backend(&self, message: FromBackend) {
        match message {
            // The shell opens the window here, which the harness has nothing to do for, and
            // starts the loops of what the core owns (`shell.rs`), as here.
            FromBackend::Ready => {
                self.core.run(|_| {
                    super::jobs::start_installed();
                });
                if self.owns.has(super::view::NAME) {
                    self.updates.started(&Pusher(Arc::clone(&self.wire)));
                }
            }
            FromBackend::Result { id, result } => self.wire.resolve(id, result),
            FromBackend::Answered { id, value, error } => self.wire.answered(
                id,
                match error {
                    Some(error) => Err(error),
                    None => Ok(value),
                },
            ),
            FromBackend::Push { channel, payload } => {
                let mut fields = Map::new();
                fields.insert("channel".into(), channel.into());
                if let Some(payload) = payload {
                    fields.insert("payload".into(), payload);
                }
                self.wire.harness("push", Value::Object(fields));
            }
            FromBackend::Decided { id, prevented } => {
                self.wire
                    .harness("decided", json!({ "id": id, "prevented": prevented }));
            }
            FromBackend::Effect { effect } => self.core.heard(effect),
            FromBackend::Call { id, method, args } if actor::is_core_method(&method) => {
                let answer = self.core.call(&method, args);
                let wire = Arc::clone(&self.wire);
                self.answer_later(async move {
                    let outcome = answer.await;
                    wire.backend(&ToBackend::Reply { id, outcome });
                });
            }
            FromBackend::Call { id, method, args } => {
                lock(&self.calls).insert(id, method.clone());
                self.wire
                    .harness("call", json!({ "id": id, "method": method, "args": args }));
            }
        }
    }

    fn heard_from_harness(&self, op: &str, line: &Value) {
        let number = |key: &str| line.get(key).and_then(Value::as_i64);
        match op {
            "invoke" => {
                let Some(id) = line.get("id").cloned() else {
                    eprintln!("[eo-core-host] an invoke without an id: {line}");
                    return;
                };
                let request = Request {
                    window: line
                        .get("window")
                        .and_then(Value::as_str)
                        .unwrap_or("main")
                        .to_owned(),
                    channel: line
                        .get("channel")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    // Absent is `undefined`, `null` is `null` (link.rs).
                    payload: line.get("payload").cloned(),
                };
                let answer = self.router.dispatch(request, &*self.wire);
                let wire = Arc::clone(&self.wire);
                self.answer_later(async move {
                    let result = answer.await;
                    wire.harness("result", json!({ "id": id, "result": result }));
                });
            }
            "reply" => {
                let Some(id) = line.get("id").and_then(Value::as_u64) else {
                    return;
                };
                let method = lock(&self.calls).remove(&id);
                let outcome = match line.get("error") {
                    Some(error) => Err(error
                        .as_str()
                        .map_or_else(|| error.to_string(), str::to_owned)),
                    None => Ok(line.get("value").cloned().unwrap_or(Value::Null)),
                };
                if method.as_deref() == Some("openUserInterface") && outcome.is_ok() {
                    lock(&self.platform.windows).main = true;
                }
                self.wire.backend(&ToBackend::Reply { id, outcome });
            }
            // A Platform call the harness answered itself, as the windows it plays: the host
            // keeps what the shell would have learned from performing it.
            "called" => {
                if line.get("method").and_then(Value::as_str) == Some("openUserInterface") {
                    lock(&self.platform.windows).main = true;
                }
            }
            "event" => {
                let event = line.get("event").unwrap_or(&Value::Null);
                match shell_event(event) {
                    // A notification the core showed is the core's to answer when clicked.
                    Some(ToBackend::NotificationClicked { id })
                        if self.owns.has(super::notifier::NAME) =>
                    {
                        drop(self.core.call("core.notifier.clicked", json!({ "id": id })));
                    }
                    Some(message) => {
                        if let ToBackend::State {
                            window,
                            main_window,
                        } = &message
                        {
                            {
                                let mut windows = lock(&self.platform.windows);
                                windows.full_screen = window.full_screen;
                                windows.main = *main_window;
                            }
                            // What the shell does with every report it sends while the core
                            // owns `view`: the canvas and the view follow the windows.
                            if self.owns.has(super::view::NAME) {
                                drop(self.core.call(
                                    "core.view.reported",
                                    json!({ "canvas": window.canvas, "mainWindow": main_window }),
                                ));
                            }
                        }
                        self.wire.backend(&message);
                    }
                    None => eprintln!("[eo-core-host] not an event the shell sends: {event}"),
                }
            }
            "time" => match (&self.time, number("now")) {
                (Some(time), Some(now)) => time.advance_to(now),
                _ => eprintln!("[eo-core-host] time moves only on a virtual clock: {line}"),
            },
            "sleep" => match (&self.time, number("ms")) {
                (Some(time), Some(ms)) => time.jump(ms),
                _ => eprintln!("[eo-core-host] time moves only on a virtual clock: {line}"),
            },
            "quiet" => {
                let id = line.get("id").cloned().unwrap_or(Value::Null);
                let fired = self.time.as_ref().map_or(0, |time| time.fire_due());
                let quiet = self.core.quiet();
                let time = self.time.clone();
                let wire = Arc::clone(&self.wire);
                let pending = Arc::clone(&self.pending);
                let activity = self.activity.load(Ordering::SeqCst);
                tokio::spawn(async move {
                    let core = quiet.await;
                    let busy = core.map_or(0, |core| core.busy);
                    let calls = core.map_or(0, |core| core.calls);
                    let core_activity = core.map_or(0, |core| core.activity);
                    let timers = time.as_ref().map_or(0, |time| time.fired());
                    wire.harness(
                        "quiet",
                        json!({
                            "id": id,
                            "busy": busy,
                            "calls": calls,
                            "pending": pending.load(Ordering::SeqCst),
                            "fired": fired,
                            "activity": activity.wrapping_add(core_activity).wrapping_add(timers),
                            "nextDue": time.as_ref().and_then(|time| time.next_due()),
                        }),
                    );
                });
            }
            // Taken off the input by the reader (`id_answer`); one here came after the harness
            // stopped waiting for it.
            "id" => {}
            other => eprintln!("[eo-core-host] not a harness line the host knows: {other}"),
        }
    }
}

/// Reads the input on a thread of its own, handing every line on except the harness's `id`
/// answers, which go straight to whoever is waiting for them.
fn read_input(
    input: Box<dyn BufRead + Send>,
    ids: Option<Arc<HarnessIds>>,
    lines: mpsc::UnboundedSender<String>,
) {
    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let (Some(ids), Some((id, value))) = (&ids, id_answer(&line)) {
            ids.answer(id, value);
            continue;
        }
        if lines.send(line).is_err() {
            break;
        }
    }
    if let Some(ids) = ids {
        ids.close();
    }
}

/// Runs the host until its input closes: the harness's first line is its `hello`, everything
/// after it is served. Errors are what stopped it from starting.
pub fn run(
    options: Options,
    input: Box<dyn BufRead + Send>,
    out: Arc<dyn Out>,
) -> Result<(), String> {
    let harness_ids = match options.ids {
        IdsChoice::Harness => Some(Arc::new(HarnessIds::new(Arc::clone(&out)))),
        IdsChoice::Uuidv7 => None,
    };
    let ids: Arc<dyn Ids> = match &harness_ids {
        Some(ids) => Arc::clone(ids) as Arc<dyn Ids>,
        None => Arc::new(Uuidv7),
    };
    let (send, mut lines) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("eo-core-host-input".into())
        .spawn(move || read_input(input, harness_ids, send))
        .map_err(|error| format!("the input could not be read: {error}"))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("the host's runtime could not start: {error}"))?;
    runtime.block_on(async move {
        let Some(first) = lines.recv().await else {
            return Ok(());
        };
        let hello = serde_json::from_str::<Value>(&first)
            .ok()
            .filter(|line| {
                line.get("t").and_then(Value::as_str) == Some("harness")
                    && line.get("op").and_then(Value::as_str) == Some("hello")
            })
            .and_then(|mut line| line.get_mut("hello").map(Value::take))
            .ok_or_else(|| format!("the first line must be the harness's hello, not {first}"))?;
        let host = Host::start(&options, &hello, out, ids)?;
        while let Some(line) = lines.recv().await {
            host.take(&line);
        }
        host.wire.close();
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn the_command_line_names_owns_clock_ids_and_prompts() {
        assert_eq!(
            parse_args(args("")),
            Ok(Options {
                owns: RustOwns::none(),
                clock: ClockChoice::System,
                ids: IdsChoice::Uuidv7,
                prompts: None,
                node: None,
                module_host: None,
                npm_registry: None,
                backend: true,
            })
        );
        assert_eq!(
            parse_args(args(
                "--owns jobs,test --clock virtual --start 1700000000000 --ids harness --prompts /p --node /n --module-host /m.mjs --npm-registry http://127.0.0.1:9"
            )),
            Ok(Options {
                owns: RustOwns::of(["test", "jobs"]),
                clock: ClockChoice::Virtual {
                    start_ms: 1_700_000_000_000
                },
                ids: IdsChoice::Harness,
                prompts: Some(PathBuf::from("/p")),
                node: Some(PathBuf::from("/n")),
                module_host: Some(PathBuf::from("/m.mjs")),
                npm_registry: Some("http://127.0.0.1:9".into()),
                backend: true,
            })
        );
        assert_eq!(
            parse_args(["--owns=".to_owned(), "--clock=system".to_owned()]).map(|o| o.owns),
            Ok(RustOwns::none()),
            "mixed: with nothing owned"
        );
        assert_eq!(
            parse_args(args("--owns core --no-backend")).map(|o| (o.owns, o.backend)),
            Ok((RustOwns::of(["core"]), false)),
            "rust: no backend at the other end"
        );
        assert_eq!(
            parse_args(args(
                "--rust-off core --owns core,jobs,mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view"
            ))
            .map(|o| o.owns),
            Ok(RustOwns::of([
                "jobs",
                "mcp",
                "notifier",
                "outbound",
                "provider-claude",
                "provider-codex",
                "runtimes",
                "view"
            ])),
            "the kill switch takes the loop back to Node, and leaves the rest"
        );
        for (bad, said) in [
            ("--clock virtual", "--clock virtual needs --start <ms>"),
            ("--start 5", "--start goes with --clock virtual"),
            (
                "--clock sundial",
                "--clock is system or virtual, not sundial",
            ),
            ("--ids random", "--ids is uuidv7 or harness, not random"),
            (
                "--start soon --clock virtual",
                "--start is milliseconds since the epoch, not soon",
            ),
            ("--owns", "--owns needs a value"),
            ("--verbose", "--verbose is not an option"),
            ("--no-backend=yes", "--no-backend is not an option"),
        ] {
            assert_eq!(parse_args(args(bad)), Err(said.to_owned()), "{bad}");
        }
    }

    #[test]
    fn only_a_subsystem_the_core_has_can_be_hosted() {
        let context = Context {
            user_data: PathBuf::from("/nowhere"),
            store: Arc::new(ported::store::Store::new(PathBuf::from("/nowhere/eo.db"))),
            writer: Arc::new(ported::write::Writer::new(
                PathBuf::from("/nowhere/eo.db"),
                Arc::new(SystemClock),
                Arc::new(Pusher(Arc::new(Wire::new(
                    Arc::new(Lines::default().0),
                    true,
                )))),
            )),
            clock: Arc::new(SystemClock),
            ids: Arc::new(Uuidv7),
            keychain: Keychain {
                scheme: "linux",
                v10: None,
                v11: None,
                backend: "basic_text".into(),
                available: false,
            },
            module_host: super::super::jobs::module_host::ModuleHostCommand {
                node: "node".into(),
                host_path: PathBuf::from("/nowhere/moduleHost.mjs"),
            },
            pusher: Arc::new(Pusher(Arc::new(Wire::new(
                Arc::new(Lines::default().0),
                true,
            )))),
            machine: Arc::new(crate::core::machine::NoMachine),
            npm_registry: super::super::runtimes::REGISTRY.to_owned(),
            version: "0.0.0".into(),
            routed: Arc::default(),
        };
        let names = |owns: &RustOwns| {
            subsystems(owns, &context)
                .map(|list| list.into_iter().map(|(name, _)| name).collect::<Vec<_>>())
        };
        assert_eq!(names(&RustOwns::none()), Ok(vec![]));
        assert_eq!(names(&RustOwns::of(["test"])), Ok(vec!["test".to_owned()]));
        assert_eq!(
            names(&RustOwns::of(["jobs", "test"])),
            Ok(vec!["jobs".to_owned(), "test".to_owned()])
        );
        assert_eq!(
            names(&RustOwns::of(["runtimes"])),
            Ok(vec!["runtimes".to_owned()])
        );
        assert_eq!(names(&RustOwns::of(["mcp"])), Ok(vec!["mcp".to_owned()]));
        // `pack-developer` (W8's `m10`): accepted, with nothing of its own installed yet.
        assert_eq!(names(&RustOwns::of(["pack-developer"])), Ok(vec![]));
        // `core`: the supervisor, then the channels that reach it (rust/W7D.md, S5).
        assert_eq!(
            names(&RustOwns::of(["core"])),
            Ok(vec!["supervisor".to_owned(), "channels".to_owned()])
        );
        assert_eq!(
            names(&RustOwns::of(["test", "weather"])),
            Err(
                "the core has no subsystem weather to host: add it to core::host::subsystems"
                    .to_owned()
            )
        );
    }

    /// With no backend (`--no-backend`, the harness's `rust`), what the core would hand one to
    /// announce is the harness's to observe: a push as the windows' `push`, an effect as its
    /// `effect`, whether a ported write or the bus relays it (rust/W8.md, H1).
    #[test]
    fn with_no_backend_the_cores_pushes_and_effects_are_observed_on_its_side() {
        let effect = json!({ "kind": "commentsRemoved", "itemId": "i" });
        let said = |backend: bool| {
            let Lines(sent, output) = Lines::default();
            let pusher = Pusher(Arc::new(Wire::new(Arc::new(sent), backend)));
            ported::write::Pusher::push(&pusher, "items:changed", json!({ "itemId": "i" }));
            ported::write::Pusher::effect(&pusher, effect.clone());
            Relay::effect(&pusher, effect.clone());
            Relay::state_changed(&pusher, true);
            output
                .try_iter()
                .map(|line| serde_json::from_str::<Value>(&line).expect("a JSON line"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            said(false),
            [
                json!({ "t": "harness", "op": "push", "channel": "push:items:changed", "payload": { "itemId": "i" } }),
                json!({ "t": "harness", "op": "effect", "effect": effect }),
                json!({ "t": "harness", "op": "effect", "effect": effect }),
                json!({ "t": "harness", "op": "effect", "effect": { "kind": "stateChanged", "promptly": true } }),
            ]
        );
        // With a backend, as before: the backend announces them, and only the nudge is observed here.
        assert_eq!(
            said(true),
            [
                json!({ "t": "event", "name": "pushed", "channel": "items:changed", "payload": { "itemId": "i" } }),
                json!({ "t": "event", "name": "effect", "effect": effect }),
                json!({ "t": "event", "name": "effect", "effect": effect }),
                json!({ "t": "harness", "op": "effect", "effect": { "kind": "stateChanged", "promptly": true } }),
            ]
        );
    }

    /// The host's output, line by line, for a test to read.
    struct Sent(std::sync::mpsc::Sender<String>);

    impl Out for Sent {
        fn line(&self, line: &str) -> bool {
            self.0.send(line.to_owned()).is_ok()
        }
    }

    struct Lines(Sent, std::sync::mpsc::Receiver<String>);

    impl Default for Lines {
        fn default() -> Self {
            let (send, receive) = std::sync::mpsc::channel();
            Self(Sent(send), receive)
        }
    }

    /// A host on a thread, fed through a pipe, read through a channel.
    struct Running {
        input: std::io::PipeWriter,
        output: std::sync::mpsc::Receiver<String>,
        done: std::thread::JoinHandle<Result<(), String>>,
    }

    impl Running {
        fn start(options: Options) -> Self {
            let (reader, input) = std::io::pipe().expect("a pipe");
            let Lines(sent, output) = Lines::default();
            let done = std::thread::spawn(move || {
                run(
                    options,
                    Box::new(std::io::BufReader::new(reader)),
                    Arc::new(sent),
                )
            });
            Self {
                input,
                output,
                done,
            }
        }

        fn send(&mut self, line: Value) {
            writeln!(self.input, "{line}").expect("the host reads");
        }

        fn next(&self) -> Value {
            let line = self
                .output
                .recv_timeout(Duration::from_secs(10))
                .expect("the host said something");
            serde_json::from_str(&line).expect("a JSON line")
        }

        fn quiet(&mut self, id: u64) -> Value {
            self.send(json!({ "t": "harness", "op": "quiet", "id": id }));
            let quiet = self.next();
            assert_eq!(quiet["op"], "quiet", "{quiet}");
            assert_eq!(quiet["id"], id);
            quiet
        }

        fn stop(self) -> Result<(), String> {
            drop(self.input);
            self.done
                .join()
                .unwrap_or_else(|_| Err("the host panicked".into()))
        }
    }

    fn hello(user_data: &std::path::Path) -> Value {
        json!({ "t": "harness", "op": "hello", "hello": {
            "userDataPath": user_data.to_string_lossy(),
            "version": "9.9.9",
            "isPackaged": false,
            "resourcesPath": null,
            "platform": "linux",
            "keychain": { "scheme": "linux", "v10": null, "v11": null, "backend": "basic_text", "available": false },
            "window": { "fullScreen": false, "canvas": false, "online": true },
        } })
    }

    #[test]
    fn hosted_the_core_answers_the_backend_on_the_harnesss_time_and_ids() {
        let scratch = std::env::temp_dir().join(format!("eo-core-host-{}", std::process::id()));
        let start = 1_700_000_000_000_i64;
        let mut host = Running::start(Options {
            owns: RustOwns::of(["test"]),
            clock: ClockChoice::Virtual { start_ms: start },
            ids: IdsChoice::Harness,
            prompts: None,
            node: None,
            module_host: None,
            npm_registry: None,
            backend: true,
        });
        host.send(hello(&scratch));
        let said = host.next();
        assert_eq!(said["t"], "hello");
        assert_eq!(
            said["rustOwns"],
            json!(["test"]),
            "the host decides what Rust owns"
        );
        assert_eq!(said["version"], "9.9.9");

        // A backend call reaches the core, on the harness's clock.
        host.send(json!({ "t": "call", "id": 1, "method": "core.test.now", "args": {} }));
        assert_eq!(
            host.next(),
            json!({ "t": "reply", "id": 1, "value": start })
        );

        // An id is the harness's.
        host.send(json!({ "t": "call", "id": 2, "method": "core.test.id", "args": {} }));
        let asked = host.next();
        assert_eq!(
            (asked["t"].clone(), asked["op"].clone()),
            (json!("harness"), json!("id"))
        );
        host.send(
            json!({ "t": "harness", "op": "id", "id": asked["id"], "value": "the-harnesss-id" }),
        );
        assert_eq!(
            host.next(),
            json!({ "t": "reply", "id": 2, "value": "the-harnesss-id" })
        );

        // A call waiting on a timer leaves the core quiet, with its timer due; time moves only
        // when the harness moves it, and the wait ends only when it is fired.
        host.send(
            json!({ "t": "call", "id": 3, "method": "core.test.sleep", "args": { "ms": 5000 } }),
        );
        let quiet = host.quiet(1);
        assert_eq!(
            (quiet["busy"].clone(), quiet["calls"].clone()),
            (json!(0), json!(1))
        );
        assert_eq!(quiet["nextDue"], json!(start + 5000));
        host.send(json!({ "t": "harness", "op": "sleep", "ms": 3_600_000 }));
        let quiet = host.quiet(2);
        assert_eq!(
            quiet["nextDue"],
            json!(start + 3_605_000),
            "a sleep moves wall time, not the timer"
        );
        host.send(json!({ "t": "harness", "op": "time", "now": start + 3_605_000 }));
        host.send(json!({ "t": "harness", "op": "quiet", "id": 3 }));
        // The wait ends and mints its id, which the harness answers, before the core can say
        // whether it is quiet: the reply and the answer to the query then come in either order.
        let asked = host.next();
        assert_eq!(asked["op"], "id", "{asked}");
        host.send(json!({ "t": "harness", "op": "id", "id": asked["id"], "value": "later" }));
        let (mut reply, mut fired) = (host.next(), host.next());
        if reply["op"] == "quiet" {
            std::mem::swap(&mut reply, &mut fired);
        }
        assert_eq!(
            reply,
            json!({ "t": "reply", "id": 3, "value": { "now": start + 3_605_000, "id": "later" } })
        );
        assert_eq!(
            (fired["id"].clone(), fired["fired"].clone()),
            (json!(3), json!(1))
        );
        let settled = host.quiet(4);
        assert_eq!(settled["calls"], json!(0));
        assert_eq!(settled["nextDue"], Value::Null);
        assert_eq!(
            host.quiet(5)["activity"],
            settled["activity"],
            "asking is not activity"
        );

        // A ported channel is answered in Rust; any other goes to the backend and back.
        host.send(json!({ "t": "harness", "op": "invoke", "id": 7, "window": "main", "channel": "app:getVersion" }));
        assert_eq!(
            host.next(),
            json!({ "t": "harness", "op": "result", "id": 7, "result": { "ok": true, "data": { "version": "9.9.9" } } })
        );
        host.send(json!({ "t": "harness", "op": "invoke", "id": 8, "window": "canvas", "channel": "runs:cancel", "payload": null }));
        let forwarded = host.next();
        assert_eq!(forwarded["t"], "invoke");
        assert_eq!(
            (
                forwarded["window"].clone(),
                forwarded["channel"].clone(),
                forwarded["payload"].clone()
            ),
            (json!("canvas"), json!("runs:cancel"), Value::Null)
        );
        assert!(
            forwarded
                .as_object()
                .is_some_and(|line| line.contains_key("payload"))
        );
        host.send(
            json!({ "t": "result", "id": forwarded["id"], "result": { "ok": true, "data": [] } }),
        );
        assert_eq!(
            host.next(),
            json!({ "t": "harness", "op": "result", "id": 8, "result": { "ok": true, "data": [] } })
        );

        // The backend's Platform calls and pushes reach the harness; its reply goes back.
        host.send(json!({ "t": "call", "id": 4, "method": "openUserInterface", "args": {} }));
        assert_eq!(
            host.next(),
            json!({ "t": "harness", "op": "call", "id": 4, "method": "openUserInterface", "args": {} })
        );
        host.send(json!({ "t": "harness", "op": "reply", "id": 4, "value": null }));
        assert_eq!(host.next(), json!({ "t": "reply", "id": 4, "value": null }));
        host.send(
            json!({ "t": "push", "channel": "push:items:changed", "payload": { "itemId": "i" } }),
        );
        assert_eq!(
            host.next(),
            json!({ "t": "harness", "op": "push", "channel": "push:items:changed", "payload": { "itemId": "i" } })
        );
        host.send(json!({ "t": "harness", "op": "event", "event": { "name": "wake" } }));
        assert_eq!(host.next(), json!({ "t": "event", "name": "wake" }));

        // A core method nobody has is refused in the shell's words.
        host.send(json!({ "t": "call", "id": 5, "method": "core.jobs.kickWatch", "args": {} }));
        assert_eq!(
            host.next(),
            json!({ "t": "reply", "id": 5, "error": "the shell has no core method core.jobs.kickWatch" })
        );

        assert_eq!(host.stop(), Ok(()));
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn a_host_that_owns_what_the_core_does_not_have_refuses_to_start() {
        let mut host = Running::start(Options {
            owns: RustOwns::of(["weather"]),
            clock: ClockChoice::System,
            ids: IdsChoice::Uuidv7,
            prompts: None,
            node: None,
            module_host: None,
            npm_registry: None,
            backend: true,
        });
        host.send(hello(std::path::Path::new("/nowhere")));
        assert_eq!(
            host.stop(),
            Err(
                "the core has no subsystem weather to host: add it to core::host::subsystems"
                    .into()
            )
        );
    }

    #[test]
    fn the_first_line_must_be_the_harnesss_hello() {
        let mut host = Running::start(Options {
            owns: RustOwns::none(),
            clock: ClockChoice::System,
            ids: IdsChoice::Uuidv7,
            prompts: None,
            node: None,
            module_host: None,
            npm_registry: None,
            backend: true,
        });
        host.send(json!({ "t": "ready" }));
        assert!(
            host.stop()
                .is_err_and(|error| error.starts_with("the first line must be"))
        );
    }
}
