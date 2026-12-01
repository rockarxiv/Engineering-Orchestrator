//! `agentAttachments/adminDelivery.ts`: whether a dispatch delivers EO's administrative server
//! (EO-182), and with what. **Invariant 11**: the grant is `adminToolsEnabled(agent)` —
//! `allowedTools` naming `eo_admin`, which only the system agent's does — asked here, in the
//! one place both backends ask, before any bearer is minted; an agent without it is handed
//! nothing, whatever host is listening. The bearer is one turn's (EO-444), leased from the
//! administrative host `core::mcp` runs (`core.mcp.adminLease`) and let go of when the turn's
//! process is over (`core.mcp.adminRelease`).
//!
//! What reaches a file or a command line is [`AdminMcpDelivery`]: a URL and the *name* of the
//! variable the bearer arrives in. Only [`AdminMcpDispatch::environment`] carries the value,
//! and only into the CLI's environment.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use serde_json::{Value, json};

use crate::core::actor::Core;

/// `ADMIN_TOKEN_ENV` (`mcpHost/admin.ts`).
pub const ADMIN_TOKEN_ENV: &str = "EO_ADMIN_TOKEN";
/// `ADMIN_MCP_SERVER_NAME` (`packages/core/src/schemas/mcpServers.ts`).
pub const ADMIN_MCP_SERVER_NAME: &str = "eo_admin";

/// One turn's bearer and how to let it go (`AdminMcpLease`).
pub struct AdminLease {
    pub token: String,
    release: Rc<dyn Fn()>,
}

impl AdminLease {
    pub fn new(token: String, release: Rc<dyn Fn()>) -> Self {
        Self { token, release }
    }
}

/// `AdminMcpLookup`: where the administrative host is, asked per dispatch, and a bearer from it.
pub trait AdminHost {
    /// `lookup()?.url`: the listener's URL, or `None` where none has bound (or there is none).
    fn url(&self) -> Option<String>;
    /// `endpoint.lease(agentId, directory)`.
    fn lease(&self, agent_id: Option<&str>, directory: Option<&str>) -> AdminLease;
}

/// `AdminMcpDelivery`: a loopback URL and the name of the variable the bearer arrives in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminMcpDelivery {
    pub url: String,
    pub env_name: String,
}

impl AdminMcpDelivery {
    pub fn to_json(&self) -> Value {
        json!({ "url": self.url, "envName": self.env_name })
    }
}

/// `AdminMcpDispatch`: both halves of one dispatch, off one reading of the host.
pub struct AdminMcpDispatch {
    pub server: AdminMcpDelivery,
    /// `{ [ADMIN_TOKEN_ENV]: token }`.
    pub environment: (String, String),
    release: Rc<dyn Fn()>,
    released: Cell<bool>,
}

impl AdminMcpDispatch {
    /// The environment, as JSON.
    pub fn environment_json(&self) -> Value {
        let (name, token) = &self.environment;
        let mut environment = serde_json::Map::new();
        environment.insert(name.clone(), json!(token));
        Value::Object(environment)
    }

    /// `release()`: lets the bearer go. The host's own release is idempotent; this calls it
    /// once however often it is asked.
    pub fn release(&self) {
        if !self.released.replace(true) {
            (self.release)();
        }
    }
}

/// `adminToolsEnabled(agent)`: the grant (invariant 11).
pub fn admin_tools_enabled(agent: &Value) -> bool {
    core_agent_capabilities_rs::port::admin_tools_enabled(agent.clone()).unwrap_or(false)
}

fn endpoint_url(agent: &Value, host: Option<&dyn AdminHost>) -> Option<String> {
    if !admin_tools_enabled(agent) {
        return None;
    }
    host?.url()
}

fn delivery_of(url: String) -> AdminMcpDelivery {
    AdminMcpDelivery {
        url,
        env_name: ADMIN_TOKEN_ENV.to_owned(),
    }
}

/// `adminDeliveryFor(agent, lookup)`: what to write into this agent's `.mcp.json`, or `None`.
/// Mints nothing.
pub fn admin_delivery_for(agent: &Value, host: Option<&dyn AdminHost>) -> Option<AdminMcpDelivery> {
    endpoint_url(agent, host).map(delivery_of)
}

/// `adminDispatchFor(agent, lookup, directory)`: the configuration entry and a bearer for it,
/// leased for this agent (EO-585) and the directory its turn runs in (EO-700); `None` without
/// the grant or without a host.
pub fn admin_dispatch_for(
    agent: &Value,
    host: Option<&dyn AdminHost>,
    directory: Option<&str>,
) -> Option<AdminMcpDispatch> {
    let url = endpoint_url(agent, host)?;
    let host = host?;
    let lease = host.lease(agent["id"].as_str(), directory);
    Some(AdminMcpDispatch {
        server: delivery_of(url),
        environment: (ADMIN_TOKEN_ENV.to_owned(), lease.token),
        release: lease.release,
        released: Cell::new(false),
    })
}

/// The administrative host `core::mcp` runs, as `mcpHost/remote.ts`'s `remoteAdminHost` presents
/// it: its URL once `core.mcp.adminEndpoint` has answered ([`CoreAdminHost::start`]), and a lease
/// per turn told to it as `core.mcp.adminLease` — the bearer drawn here, as `newToken()` draws
/// it, and filed before the CLI that presents it is spawned.
pub struct CoreAdminHost {
    core: Weak<Core>,
    url: RefCell<Option<String>>,
}

impl CoreAdminHost {
    pub fn new(core: &Rc<Core>) -> Rc<Self> {
        Rc::new(Self {
            core: Rc::downgrade(core),
            url: RefCell::new(None),
        })
    }

    /// `start()`: asks the core where its administrative host listens; the problem, if any.
    pub async fn start(&self) -> Option<String> {
        let core = self.core.upgrade()?;
        let answer = core.call("core.mcp.adminEndpoint", json!({})).await;
        let endpoint = answer.unwrap_or(Value::Null);
        let url = endpoint["url"].as_str().map(str::to_owned);
        *self.url.borrow_mut() = url.clone();
        match endpoint["problem"].as_str() {
            Some(problem) => Some(problem.to_owned()),
            None if url.is_none() => Some("the Rust core did not say where it is listening".into()),
            None => None,
        }
    }

    /// `tell(method, args)`: the core's answer to a lease or a release is ready at once.
    fn tell(core: &Weak<Core>, method: &str, args: Value) {
        let Some(core) = core.upgrade() else {
            return;
        };
        let mut answer = core.call(method, args);
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        if let std::task::Poll::Ready(Err(error)) = answer.as_mut().poll(&mut context) {
            eprintln!("[eo] the Rust core's MCP host did not take {method}: {error}");
        }
    }
}

impl AdminHost for CoreAdminHost {
    fn url(&self) -> Option<String> {
        self.url.borrow().clone()
    }

    fn lease(&self, agent_id: Option<&str>, directory: Option<&str>) -> AdminLease {
        let token = crate::core::mcp::token::new_token();
        let mut args = serde_json::Map::new();
        args.insert("token".into(), json!(token));
        if let Some(agent) = agent_id {
            args.insert("agentId".into(), json!(agent));
        }
        if let Some(directory) = directory {
            args.insert("directory".into(), json!(directory));
        }
        Self::tell(&self.core, "core.mcp.adminLease", Value::Object(args));
        let core = self.core.clone();
        let released = Cell::new(false);
        let bearer = token.clone();
        AdminLease::new(
            token,
            Rc::new(move || {
                if !released.replace(true) {
                    Self::tell(&core, "core.mcp.adminRelease", json!({ "token": bearer }));
                }
            }),
        )
    }
}
