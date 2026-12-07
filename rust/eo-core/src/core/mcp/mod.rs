//! `mcp`: W4, EO's two MCP hosts, in the core (rust/CORE.md §2, W4; §1.6 but the agent write
//! bridge, which stays in the backend with the turns it writes for).
//!
//! - **The outside-client host** (`mcpHost/index.ts`, `gate.ts`, `token.ts`, `http.ts`,
//!   `server.ts`): off unless a person turns it on in Settings, on their port, answering a bearer
//!   kept under `<userData>/mcp` with the keychain `hello` names. Its listener, its sessions and
//!   the slots reserved for them, the reconcile queue that starts, stops and rebinds it, and the
//!   problem it reports are here; the router answers `mcp:getStatus`, `mcp:setConfig` and
//!   `mcp:regenerateToken` ([`register`]), with `mcp:detectClients` and `mcp:registerWith`,
//!   which run the person's own MCP clients ([`clients`], rust/W8.md LF-1), and the backend
//!   starts it where `startMain` reconciled its own (`core.mcp.reconcile`).
//! - **The administrative host** (`mcpHost/admin.ts`): the whole catalogue, ungated, on an
//!   ephemeral loopback port, for the system agent. It answers a bearer only while a lease names
//!   it. A lease is made by one call, `core.mcp.adminLease`, which the backend makes from
//!   `adminDispatchFor` once the grant has been checked there (`agentAttachments/adminDelivery.ts`,
//!   invariant 11); nothing here makes one of its own accord. `core.mcp.adminRelease` lets it go
//!   and closes the sessions it opened.
//!
//! A tool call is answered by the backend's `answerToolCall` (`mcpHost/remote.ts`, asked as
//! `ask mcpTool`), and every channel a tool reaches comes back through the router
//! (`core.mcp.dispatch`): a channel ported to Rust is answered here, the rest by the backend.
//! What a client reads before a tool runs (`initialize`, `tools/list`, `prompts/*`) is answered
//! here from the catalogue the TypeScript writes out ([`catalog`]). `EO_RUST_OFF=mcp` returns all
//! of it to the backend.

pub mod alias_use;
pub mod catalog;
pub mod clients;
pub mod http;
pub mod runs;
pub mod session;
#[cfg(test)]
mod tests;
pub mod token;
pub mod tools;
pub mod write_bridge;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::{Arc, OnceLock};

use serde_json::{Value, json};

use crate::core::actor::{Core, CoreHandle, Install, LocalAnswer, Subsystem};
use crate::link::Keychain;
use crate::ported::store::Store;
use crate::ported::write::Writer;
use crate::ported::{check_void, object, ok, ready, refused};
use crate::router::{Answer, DOOR_STAMPS, Fallback, Request, Router};

use catalog::{Audience, catalog};
use token::Tokens;

/// The subsystem's name: `core.mcp.*`, and what `rustOwns` names.
pub const NAME: &str = "mcp";

/// The channels answered here while Rust owns `mcp`: the server's three, and the two that run
/// this machine's MCP clients ([`clients`], rust/W8.md LF-1).
pub const CHANNELS: [&str; 5] = [
    "mcp:getStatus",
    "mcp:setConfig",
    "mcp:regenerateToken",
    "mcp:detectClients",
    "mcp:registerWith",
];

/// `MCP_ENABLED_KEY`, `MCP_PORT_KEY`, `MCP_DANGEROUS_KEY`, `DEFAULT_PORT`.
const ENABLED_KEY: &str = "mcp.enabled";
const PORT_KEY: &str = "mcp.port";
const DANGEROUS_KEY: &str = "mcp.dangerousOperations";
const DEFAULT_PORT: u16 = 4319;

/// How a tool's channel reaches the router (`core.mcp.dispatch`).
pub trait ChannelDispatch: Send + Sync {
    /// The router's answer, or `None` when the backend answers this one.
    fn dispatch(&self, channel: &str, payload: Option<Value>) -> Option<Answer>;
}

/// The router, once the shell has built it: a channel ported to Rust answered there, unless the
/// call is stamped; everything else is the backend's.
#[derive(Default)]
pub struct Routed(pub OnceLock<Router>);

/// What a partial handler declines is the backend's too: `null` says so.
struct Declined;

impl Fallback for Declined {
    fn forward(&self, _: Request) -> Answer {
        ready(Value::Null)
    }
}

impl ChannelDispatch for Routed {
    fn dispatch(&self, channel: &str, payload: Option<Value>) -> Option<Answer> {
        let router = self.0.get()?;
        if !router.holds(channel) {
            return None;
        }
        // The core's own channels (S13a) read the stamps their contract declares, as the
        // backend's handlers do, and the backend's no longer reach the loop they ask of. The
        // ported handlers take the door's stamps (`withActingAgent`, `withPathsFrom`,
        // `withMcpClient`) off, as a window's door does, so a stamped call to one is the
        // backend's, whose handler reads them: one that read it as the person's would widen
        // what an agent may do (invariant 11).
        if let Some(Value::Object(fields)) = &payload
            && DOOR_STAMPS.iter().any(|stamp| fields.contains_key(*stamp))
            && !crate::core::channels::CHANNELS.contains(&channel)
        {
            return None;
        }
        // Through the router's door with the stamps the host put on (`dispatch_stamped`): the
        // section lock asked as a window's call asks it, nothing taken off.
        Some(router.dispatch_stamped(
            Request {
                window: "main".into(),
                channel: channel.to_owned(),
                payload,
            },
            &Declined,
        ))
    }
}

/// What the subsystem is made with. `Send`, so the shell can hand it to the core's thread.
pub struct Config {
    pub store: Arc<Store>,
    /// The server's own settings, and the backend asked to run a tool (`ask mcpTool`).
    pub writer: Arc<Writer>,
    pub user_data: PathBuf,
    /// The keychain the outside client's token is encrypted with.
    pub keychain: Keychain,
    /// What both servers say their version is at initialize.
    pub version: String,
    /// Where a tool's channels go.
    pub dispatch: Arc<dyn ChannelDispatch>,
}

/// A listener and the protocol host behind it.
struct Running {
    listener: http::Listener,
    host: Rc<session::Host>,
}

/// The subsystem's state, on the actor.
pub struct Inner {
    deps: Config,
    core: Weak<Core>,
    me: Weak<Inner>,
    tokens: Tokens,
    external: RefCell<Option<Running>>,
    problem: RefCell<Option<String>>,
    /// `queue`: reconciles one at a time.
    queue: Rc<tokio::sync::Mutex<()>>,
    admin: RefCell<Option<Running>>,
    admin_problem: RefCell<Option<String>>,
    /// Held while the admin socket is being bound, so a second caller waits for the first.
    admin_start: Rc<tokio::sync::Mutex<bool>>,
    /// The admin host's bearers, each to the owner its sessions are filed under.
    leases: Rc<RefCell<HashMap<String, String>>>,
    /// Which system agent each owner is (EO-585).
    agents: Rc<RefCell<HashMap<String, String>>>,
    /// The directory each owner's turn runs in (EO-700).
    directories: Rc<RefCell<HashMap<String, String>>>,
}

/// `mcp`, as [`crate::core::Config::subsystems`] takes it.
pub fn install(config: Config) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |core: &Rc<Core>| {
            let tokens = Tokens {
                directory: config.user_data.join("mcp"),
                keychain: config.keychain.clone(),
            };
            let inner = Rc::new_cyclic(|me| Inner {
                deps: config,
                core: Rc::downgrade(core),
                me: me.clone(),
                tokens,
                external: RefCell::new(None),
                problem: RefCell::new(None),
                queue: Rc::new(tokio::sync::Mutex::new(())),
                admin: RefCell::new(None),
                admin_problem: RefCell::new(None),
                admin_start: Rc::new(tokio::sync::Mutex::new(false)),
                leases: Rc::default(),
                agents: Rc::default(),
                directories: Rc::default(),
            });
            Rc::new(Mcp(inner)) as Rc<dyn Subsystem>
        }),
    )
}

/// The subsystem as the core holds it.
pub struct Mcp(Rc<Inner>);

/// JavaScript's truthiness, for a stored setting read as `if (value)`.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `readMcpConfig(db)`: each setting as stored, or its default.
struct McpConfig {
    enabled: Value,
    port: Value,
    dangerous: Value,
}

impl McpConfig {
    fn port(&self) -> Option<u16> {
        self.port.as_u64().and_then(|port| u16::try_from(port).ok())
    }
}

impl Inner {
    fn config(&self) -> McpConfig {
        let read = |key: &str, fallback: Value| match self.deps.store.setting(key) {
            Ok(Some(value)) => value,
            Ok(None) => fallback,
            Err(error) => {
                eprintln!("[eo-core] the MCP setting {key} could not be read: {error}");
                fallback
            }
        };
        McpConfig {
            enabled: read(ENABLED_KEY, json!(false)),
            port: read(PORT_KEY, json!(DEFAULT_PORT)),
            dangerous: read(DANGEROUS_KEY, json!(false)),
        }
    }

    fn core(&self) -> Option<Rc<Core>> {
        self.core.upgrade()
    }

    /// `status()` with the token itself, as `mcp:*` answers (`withToken`).
    fn status_with_token(&self) -> Value {
        let config = self.config();
        let listening = self
            .external
            .borrow()
            .as_ref()
            .map(|running| running.listener.port);
        json!({
            "enabled": config.enabled,
            "dangerousOperations": config.dangerous,
            "port": config.port,
            "listeningPort": listening,
            "token": self.tokens.read(),
            "problem": *self.problem.borrow(),
            "toolCount": catalog().tools_for(truthy(&config.dangerous), Audience::External).count(),
        })
    }

    /// The protocol host's options both listeners share.
    fn options(
        &self,
        audience: Audience,
        name: String,
        dangerous: Rc<dyn Fn() -> bool>,
        token: Rc<dyn Fn(&str) -> bool>,
    ) -> Option<session::Options> {
        let core = self.core()?;
        let writer = Arc::clone(&self.deps.writer);
        let dispatch = Arc::clone(&self.deps.dispatch);
        let busy_core = Rc::downgrade(&core);
        Some(session::Options {
            audience,
            name,
            version: self.deps.version.clone(),
            dangerous,
            token,
            session_owner: None,
            acting_agent: Rc::new(|_| None),
            paths_from: Rc::new(move |_| json!({ "kind": "anywhere" })),
            run: Rc::new(move |args| {
                // Work the core is doing, so the harness waits for the answer.
                let busy = busy_core.upgrade().map(|core| core.busy());
                // W8 M1b, M1c, LC-1: where the core owns the loop, it runs every tool itself
                // (`tools.rs`, `runs.rs`).
                let call = tools::Call::from_ask(&args).filter(|call| {
                    busy_core
                        .upgrade()
                        .is_some_and(|core| core.owns.has(crate::core::owns::CORE))
                        && tools::answered_here(call)
                });
                if let Some(call) = call {
                    let host: Rc<dyn tools::Host> = Rc::new(tools::OnTheCore {
                        core: busy_core.clone(),
                        writer: Arc::clone(&writer),
                        dispatch: Arc::clone(&dispatch),
                    });
                    return Box::pin(async move {
                        let answer = tools::answer(call, host).await;
                        drop(busy);
                        answer
                    });
                }
                let asked = writer.ask("mcpTool", args);
                Box::pin(async move {
                    let answer = asked.await;
                    drop(busy);
                    answer
                })
            }),
            session_id: Rc::new(token::random_uuid),
            clock: Arc::clone(&core.clock),
            timers: Arc::clone(&core.timers),
            catalog: catalog(),
        })
    }

    // ── The outside-client host (`mcpHost/index.ts`) ────────────────────

    /// `reconcile()`: applies whatever the configuration now says, one at a time.
    async fn reconcile(&self) -> Value {
        let queue = Rc::clone(&self.queue);
        let _turn = queue.lock().await;
        self.apply_config().await;
        self.status_with_token()
    }

    /// `restart()`: closed and opened again on the current configuration.
    async fn restart(&self) {
        let queue = Rc::clone(&self.queue);
        let _turn = queue.lock().await;
        self.stop_listening().await;
        self.apply_config().await;
    }

    async fn apply_config(&self) {
        let config = self.config();
        if !truthy(&config.enabled) {
            self.stop_listening().await;
            *self.problem.borrow_mut() = None;
            return;
        }
        let same_port = self
            .external
            .borrow()
            .as_ref()
            .is_some_and(|running| Some(running.listener.port) == config.port());
        if same_port {
            if let Some(running) = self.external.borrow().as_ref() {
                running.host.notify_tools_changed();
            }
            return;
        }
        self.stop_listening().await;
        self.start(&config).await;
    }

    async fn stop_listening(&self) {
        let running = self.external.borrow_mut().take();
        if let Some(running) = running {
            if let Some(core) = self.core() {
                running.listener.close(core.timers.as_ref()).await;
            }
            running.host.close();
        }
    }

    /// `mcpHost.stop()` and `adminMcpHost.stop()`, as the quit's `stopBackgroundServices` makes
    /// them (rust/W8.md D1): an outside client holding the notification stream open would
    /// otherwise keep the socket, and the process, from closing; EO's own host goes with it.
    async fn stop(&self) {
        {
            let queue = Rc::clone(&self.queue);
            let _turn = queue.lock().await;
            self.stop_listening().await;
        }
        let admin = self.admin.borrow_mut().take();
        if let Some(running) = admin {
            if let Some(core) = self.core() {
                running.listener.close(core.timers.as_ref()).await;
            }
            running.host.close();
        }
    }

    async fn start(&self, config: &McpConfig) {
        let token = match self.tokens.ensure() {
            Ok(token) => token,
            Err(reason) => {
                *self.problem.borrow_mut() = Some(reason);
                return;
            }
        };
        let store = Arc::clone(&self.deps.store);
        let dangerous: Rc<dyn Fn() -> bool> = Rc::new(move || {
            store
                .setting(DANGEROUS_KEY)
                .ok()
                .flatten()
                .is_some_and(|value| truthy(&value))
        });
        let check: Rc<dyn Fn(&str) -> bool> =
            Rc::new(move |presented| token::token_matches(&token, presented));
        let Some(options) = self.options(
            Audience::External,
            catalog().external_name.clone(),
            dangerous,
            check,
        ) else {
            return;
        };
        let asked = config.port();
        let bound = match asked {
            Some(port) => http::bind(port).await,
            None => Err(http::BindError::Other(format!(
                "options.port should be >= 0 and < 65536. Received {}.",
                config.port
            ))),
        };
        let listener = match bound {
            Ok(listener) => listener,
            Err(http::BindError::InUse) => {
                *self.problem.borrow_mut() = Some(format!(
                    "Port {} is already in use. Choose another in Settings → MCP server.",
                    config.port
                ));
                return;
            }
            Err(http::BindError::Other(message)) => {
                *self.problem.borrow_mut() =
                    Some(format!("The MCP server could not start: {message}"));
                return;
            }
        };
        let host = session::Host::new(options);
        let listener = http::serve(listener, host.handle());
        host.set_port(listener.port);
        *self.external.borrow_mut() = Some(Running { listener, host });
        *self.problem.borrow_mut() = None;
    }

    /// `mcp:setConfig`.
    async fn set_config(&self, payload: Value) -> Value {
        let mut port = payload.get("port").cloned();
        if port.as_ref().and_then(Value::as_u64) == Some(0) {
            match http::free_port().await {
                Some(found) => port = Some(json!(found)),
                None => {
                    let mut status = self.status_with_token();
                    status["problem"] = json!(
                        "EO could not find a free port to offer. Choose one yourself in Settings."
                    );
                    return status;
                }
            }
        }
        // `writeMcpConfig`: each given, in its order; then its listener's reconcile, which is
        // not awaited, and this handler's own, which is.
        let writes: Vec<(&str, Value)> = [
            (ENABLED_KEY, payload.get("enabled").cloned()),
            (PORT_KEY, port),
            (DANGEROUS_KEY, payload.get("dangerousOperations").cloned()),
        ]
        .into_iter()
        .filter_map(|(key, value)| value.map(|value| (key, value)))
        .collect();
        let written = self.deps.writer.write(|transaction| {
            for (key, value) in &writes {
                self.deps.writer.set_setting(transaction, key, value)?;
            }
            Ok(())
        });
        if let Err(error) = written {
            eprintln!("[eo-core] the MCP settings could not be written: {error}");
        }
        if let Some(me) = self.me.upgrade() {
            tokio::task::spawn_local(async move {
                me.reconcile().await;
            });
        }
        // Behind the one just queued, as `await context.host.reconcile()` is.
        tokio::task::yield_now().await;
        self.reconcile().await
    }

    /// `currentRegistration(context)`: where the server listens and its token, or `None` while
    /// there is nothing for a client to join.
    fn registration(&self) -> Option<clients::Registration> {
        let status = self.status_with_token();
        let port = status["listeningPort"].as_u64()?;
        let token = status["token"].as_str()?;
        Some(clients::Registration {
            url: format!("http://127.0.0.1:{port}/mcp"),
            token: token.to_owned(),
        })
    }

    /// `mcp:detectClients` (`detectMcpClients`).
    async fn detect_clients(&self) -> Value {
        let alias_use = match self.deps.store.setting(alias_use::ALIAS_USE_KEY) {
            Ok(stored) => stored,
            Err(error) => {
                eprintln!("[eo-core] which names the MCP clients call could not be read: {error}");
                None
            }
        };
        let registration = self.registration();
        clients::detect_answer(
            &clients::context(),
            registration.as_ref(),
            alias_use.as_ref(),
        )
        .await
    }

    /// `mcp:registerWith` (`registerMcpWith`).
    async fn register_with(&self, payload: &Value) -> Value {
        let id = payload["id"].as_str().unwrap_or_default().to_owned();
        let registration = self.registration();
        clients::register_answer(&clients::context(), &id, registration.as_ref()).await
    }

    /// `mcp:regenerateToken`.
    async fn regenerate_token(&self) -> Value {
        if let Err(reason) = self.tokens.mint() {
            let mut status = self.status_with_token();
            status["problem"] = json!(reason);
            return status;
        }
        self.restart().await;
        self.status_with_token()
    }

    // ── The administrative host (`mcpHost/admin.ts`) ───────────────────

    /// `start()`, once: the socket bound on a port the OS picks.
    async fn start_admin(&self) {
        let starting = Rc::clone(&self.admin_start);
        let mut started = starting.lock().await;
        if *started {
            return;
        }
        *started = true;
        let leases = Rc::clone(&self.leases);
        let current: Rc<dyn Fn(&str) -> bool> = Rc::new(move |presented| {
            // Constant-time per token, as `current` is.
            let mut found = false;
            for token in leases.borrow().keys() {
                if token::token_matches(token, presented) {
                    found = true;
                }
            }
            found
        });
        let Some(mut options) = self.options(
            Audience::Admin,
            catalog().admin_name.clone(),
            Rc::new(|| true),
            current,
        ) else {
            return;
        };
        let leases = Rc::clone(&self.leases);
        options.session_owner = Some(Rc::new(move |bearer| {
            bearer.and_then(|bearer| leases.borrow().get(bearer).cloned())
        }));
        let agents = Rc::clone(&self.agents);
        options.acting_agent = Rc::new(move |owner| agents.borrow().get(owner).cloned());
        let directories = Rc::clone(&self.directories);
        options.paths_from = Rc::new(move |owner| {
            let directory = owner.and_then(|owner| directories.borrow().get(owner).cloned());
            json!({ "kind": "directory", "directory": directory })
        });
        let listener = match http::bind(0).await {
            Ok(listener) => listener,
            Err(http::BindError::InUse) => {
                *self.admin_problem.borrow_mut() = Some(
                    "Port 0 is already in use. Choose another in Settings → MCP server.".into(),
                );
                return;
            }
            Err(http::BindError::Other(message)) => {
                *self.admin_problem.borrow_mut() =
                    Some(format!("The MCP server could not start: {message}"));
                return;
            }
        };
        let host = session::Host::new(options);
        let listener = http::serve(listener, host.handle());
        host.set_port(listener.port);
        *self.admin.borrow_mut() = Some(Running { listener, host });
    }

    /// `endpoint()`'s URL, and why there is none.
    fn admin_endpoint(&self) -> Value {
        let url = self
            .admin
            .borrow()
            .as_ref()
            .map(|running| format!("http://127.0.0.1:{}/mcp", running.listener.port));
        json!({ "url": url, "problem": *self.admin_problem.borrow() })
    }

    /// `lease(agentId, directory)`: this bearer answers for one turn, filed under a new owner.
    fn admin_lease(&self, args: &Value) -> Result<Value, String> {
        let token = args["token"]
            .as_str()
            .filter(|token| !token.is_empty())
            .ok_or("an admin lease needs its bearer")?;
        let owner = token::random_uuid();
        self.leases
            .borrow_mut()
            .insert(token.to_owned(), owner.clone());
        if let Some(agent) = args["agentId"].as_str() {
            self.agents
                .borrow_mut()
                .insert(owner.clone(), agent.to_owned());
        }
        if let Some(directory) = args["directory"].as_str() {
            self.directories
                .borrow_mut()
                .insert(owner, directory.to_owned());
        }
        Ok(Value::Null)
    }

    /// The lease's `release()`: idempotent; the sessions it opened closed.
    fn admin_release(&self, args: &Value) -> Value {
        let Some(token) = args["token"].as_str() else {
            return Value::Null;
        };
        let Some(owner) = self.leases.borrow_mut().remove(token) else {
            return Value::Null;
        };
        self.agents.borrow_mut().remove(&owner);
        self.directories.borrow_mut().remove(&owner);
        if let Some(running) = self.admin.borrow().as_ref() {
            running.host.close_sessions_of(&owner);
        }
        Value::Null
    }

    /// How many sessions each host holds, for the tests.
    pub fn open_sessions(&self) -> (usize, usize) {
        let count = |running: &RefCell<Option<Running>>| {
            running
                .borrow()
                .as_ref()
                .map_or(0, |running| running.host.session_count())
        };
        (count(&self.external), count(&self.admin))
    }
}

impl Subsystem for Mcp {
    fn call(&self, _core: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        let inner = Rc::clone(&self.0);
        let answer: LocalAnswer = match method {
            "adminEndpoint" => Box::pin(async move {
                inner.start_admin().await;
                Ok(inner.admin_endpoint())
            }),
            "adminLease" => Box::pin(std::future::ready(inner.admin_lease(&args))),
            "adminRelease" => Box::pin(std::future::ready(Ok(inner.admin_release(&args)))),
            "reconcile" => Box::pin(async move { Ok(inner.reconcile().await) }),
            "status" => Box::pin(std::future::ready(Ok(inner.status_with_token()))),
            "dispatch" => {
                let channel = args["channel"].as_str().unwrap_or_default().to_owned();
                let payload = args.get("payload").cloned();
                match inner.deps.dispatch.dispatch(&channel, payload) {
                    Some(answer) => Box::pin(async move { Ok(answer.await) }),
                    None => Box::pin(std::future::ready(Ok(Value::Null))),
                }
            }
            // The router's.
            "getStatus" => Box::pin(std::future::ready(Ok(inner.status_with_token()))),
            "setConfig" => Box::pin(async move { Ok(inner.set_config(args).await) }),
            "regenerateToken" => Box::pin(async move { Ok(inner.regenerate_token().await) }),
            "detectClients" => Box::pin(async move { Ok(inner.detect_clients().await) }),
            "registerWith" => Box::pin(async move { Ok(inner.register_with(&args).await) }),
            // The quit's: started, not waited for (`void mcpHost.stop()`).
            "stop" => {
                tokio::task::spawn_local(async move { inner.stop().await });
                Box::pin(std::future::ready(Ok(Value::Null)))
            }
            _ => return None,
        };
        Some(answer)
    }
}

/// `mcp:setConfig`'s request: `{enabled?, dangerousOperations?, port?: 0 | 1024..65535}`, in
/// zod's words.
fn check_set_config(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    let given = object(payload)?;
    let mut out = serde_json::Map::new();
    let mut issues = Vec::new();
    for key in ["enabled", "dangerousOperations"] {
        match given.get(key) {
            None => {}
            Some(value @ Value::Bool(_)) => {
                out.insert(key.into(), value.clone());
            }
            other => issues.push(crate::ported::expected("boolean", other)),
        }
    }
    match given.get("port") {
        None => {}
        // `z.union([z.literal(0), z.number().int().min(1024).max(65535)])`: a whole number out of
        // range is the second branch's own issue, anything else the union's.
        Some(value) => match value.as_f64() {
            Some(n) if n == 0.0 || (n.fract() == 0.0 && (1024.0..=65535.0).contains(&n)) => {
                out.insert("port".into(), value.clone());
            }
            Some(n) if n.fract() == 0.0 && n < 1024.0 => {
                issues.push("Too small: expected number to be >=1024".to_owned());
            }
            Some(n) if n.fract() == 0.0 => {
                issues.push("Too big: expected number to be <=65535".to_owned());
            }
            _ => issues.push("Invalid input".to_owned()),
        },
    }
    if issues.is_empty() {
        Ok(Value::Object(out))
    } else {
        Err(issues)
    }
}

/// A request schema: the payload zod hands the handler, or its issues.
type Check = fn(Option<&Value>) -> Result<Value, Vec<String>>;

/// A checked payload, answered on the actor by `core.mcp.<method>`.
fn on_actor(core: &CoreHandle, request: &Request, check: Check, method: &str) -> Answer {
    match check(request.payload.as_ref()) {
        Err(issues) => ready(refused(&request.channel, issues)),
        Ok(payload) => {
            let answer = core.call(&format!("core.{NAME}.{method}"), payload);
            let channel = request.channel.clone();
            Box::pin(async move {
                match answer.await {
                    Ok(data) => ok(data),
                    Err(error) => {
                        eprintln!("[eo-core] {channel} could not be answered: {error}");
                        json!({ "ok": false, "error": { "message": "Internal error" } })
                    }
                }
            })
        }
    }
}

fn void(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    check_void(payload).map(|()| Value::Null)
}

/// The channels this subsystem answers, on the router, reaching the core through `core`.
pub fn register(router: Router, core: &CoreHandle) -> Router {
    let routes: [(&str, Check, &str); 5] = [
        ("mcp:getStatus", void, "getStatus"),
        ("mcp:setConfig", check_set_config, "setConfig"),
        ("mcp:regenerateToken", void, "regenerateToken"),
        ("mcp:detectClients", void, "detectClients"),
        (
            "mcp:registerWith",
            clients::check_register_with,
            "registerWith",
        ),
    ];
    let mut router = router;
    for (channel, check, method) in routes {
        let core = core.clone();
        router = router.with(channel, move |request: Request| -> Answer {
            on_actor(&core, &request, check, method)
        });
    }
    router
}
