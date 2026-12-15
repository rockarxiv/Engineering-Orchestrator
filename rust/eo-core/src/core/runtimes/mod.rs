//! `runtimes`: W3, the runtime manager, in the core (rust/CORE.md §2, W3; §1.5). While Rust owns
//! `runtimes` the router answers every `runtime:*` channel here ([`register`]), and the backend
//! reaches the rest of it over the link:
//!
//! - **The auth cache** ([`auth`], `runtimes/auth.ts`): whether the CLI a dispatch would run is
//!   signed in, asked of the binary and kept fifteen seconds. The backend's dispatch preflight,
//!   its side calls, its Codex home preflight and its own status reads ask it with
//!   `core.runtimes.auth` and `core.runtimes.cached`; the run supervisor's two invalidations (a run
//!   refused for being signed out, a Try again) are `core.runtimes.invalidate`. Whoever causes an
//!   invalidation announces it (`runtime:changed`): this side for what it does (a sign-in started,
//!   finished or abandoned, a key stored or removed, an install), the backend for what the
//!   supervisor does, at the moment its own synchronous code did, so a window hears the two in the
//!   order the TypeScript said them.
//! - **Sign-in sessions** ([`sign_in`], `runtimes/signIn.ts`): the CLI's own login, spawned, read
//!   for its URL, handed a code, waited on or killed. A sign-in the CLI says worked is announced
//!   with the new effect `runtimeSignedIn {runtime}` (`ipc/shellEffects.ts`), which feeds the
//!   supervisor's `onRuntimeSignedIn` and lifts a runtime block (EO-795, EO-796).
//! - **API keys** (`runtimes/apiKey.ts`): Claude's key, stored with the keychain `hello` names, in
//!   the file the backend's provider reads at spawn; Codex's piped to `codex login
//!   --with-api-key` and held by the CLI.
//! - **Installs** ([`install`], `runtimes/install.ts`, `runtimes/packages.ts`,
//!   `ipc/runtimeCommands.ts`): the registry asked for the pinned version, the tarball verified
//!   against its integrity before anything is written, unpacked beside its target and renamed into
//!   place; enable, disable, remove; and the reconciliation at launch (`core.runtimes.reconcile`,
//!   where `startMain` started its own), with the updates in flight held here, so a status read
//!   says "updating" while one runs.
//!
//! The runtime's status ([`status`]) reads the disk and the database as the backend's does, and
//! writes the one setting it infers (a managed copy on disk is consent to keep it updated).
//! `EO_RUST_OFF=runtimes` returns all of it to the backend.

pub mod auth;
pub mod catalog;
mod check;
mod inflate;
mod install;
pub mod matchers;
mod sign_in;
mod status;
#[cfg(test)]
mod tests;

/// What fetching a runtime is made of, for a pack that fetches a binary of its own the same way
/// (the developer pack's index, `repositoryIntelligence/binary/install.ts`, rust/W8.md LF-1): a
/// request as Node's `fetch` sends it, `gunzipSync`, and the one tar reader with its path check.
pub mod download {
    pub use super::inflate::{InflateError, gunzip};
    pub use super::install::{TarEntry, extract_tar, fetch, is_safe_entry_path};
}

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::core::actor::{Core, CoreHandle, Install, LocalAnswer, Subsystem};
use crate::core::bus::Announcement;
use crate::core::machine::Machine;
use crate::link::Keychain;
use crate::ported::store::Store;
use crate::ported::write::Writer;
use crate::ported::{ok, ready, refused};
use crate::router::{Answer, Request, Router};

use auth::AuthCache;
use catalog::Runtime;

/// The subsystem's name: `core.runtimes.*`, and what `rustOwns` names.
pub const NAME: &str = "runtimes";

/// Where the npm registry is (`REGISTRY`).
pub const REGISTRY: &str = "https://registry.npmjs.org";

/// The channels answered here while Rust owns `runtimes`.
pub const CHANNELS: [&str; 11] = [
    "runtime:status",
    "runtime:describe",
    "runtime:install",
    "runtime:setAutomaticUpdates",
    "runtime:setEnabled",
    "runtime:remove",
    "runtime:startSignIn",
    "runtime:submitSignInCode",
    "runtime:cancelSignIn",
    "runtime:signInWithApiKey",
    "runtime:removeApiKey",
];

/// What the subsystem is made with. `Send`, so the shell can hand it to the core's thread.
pub struct Config {
    pub store: Arc<Store>,
    /// Its writes, and the pushes they owe (`config:changed`, `runtime:changed`).
    pub writer: Arc<Writer>,
    /// Where a sign-in's URL is opened (`openExternal`).
    pub machine: Arc<dyn Machine>,
    /// The data directory: the runtimes under `runtimes/`, Claude's key under `credentials/`.
    pub user_data: PathBuf,
    /// The keychain Claude's key is encrypted with (the one `hello` hands the backend).
    pub keychain: Keychain,
    /// The npm registry: [`REGISTRY`], unless the harness serves a fake one.
    pub registry: String,
    /// The person's Codex home, whose `config.toml` says where their sign-in is kept: read from
    /// `$CODEX_HOME` or `~/.codex` when `None`, as `personCodexHome()` reads it.
    pub codex_home: Option<PathBuf>,
}

/// An update's state while it is not simply done (`UpdateState`).
#[derive(Debug, Clone)]
pub(crate) struct Update {
    /// `updating` or `error`.
    pub state: &'static str,
    pub problem: Option<String>,
}

/// Something others may wait on while it runs: an install in flight, joined by whoever asks for
/// the same runtime meanwhile (`inFlight`).
pub(crate) struct Shared {
    pub waiting: RefCell<Vec<tokio::sync::oneshot::Sender<Value>>>,
}

/// The subsystem's state, on the actor.
pub struct Inner {
    pub(crate) deps: Config,
    pub(crate) core: Weak<Core>,
    pub(crate) me: Weak<Inner>,
    pub(crate) auth: Rc<AuthCache>,
    pub(crate) updates: RefCell<HashMap<Runtime, Update>>,
    pub(crate) in_flight: RefCell<HashMap<Runtime, Rc<Shared>>>,
    pub(crate) sessions: RefCell<Vec<Rc<sign_in::Session>>>,
    pub(crate) reconciled: Cell<bool>,
    pub(crate) platform: &'static str,
    pub(crate) arch: &'static str,
}

/// `runtimes`, as [`crate::core::Config::subsystems`] takes it.
pub fn install(config: Config) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |core: &Rc<Core>| {
            let inner = Rc::new_cyclic(|me| Inner {
                deps: config,
                core: Rc::downgrade(core),
                me: me.clone(),
                auth: Rc::default(),
                updates: RefCell::new(HashMap::new()),
                in_flight: RefCell::new(HashMap::new()),
                sessions: RefCell::new(Vec::new()),
                reconciled: Cell::new(false),
                platform: catalog::node_platform(),
                arch: catalog::node_arch(),
            });
            Rc::new(Runtimes(inner)) as Rc<dyn Subsystem>
        }),
    )
}

/// The subsystem as the core holds it.
pub struct Runtimes(Rc<Inner>);

impl Inner {
    pub(crate) fn me(&self) -> Option<Rc<Inner>> {
        self.me.upgrade()
    }

    pub(crate) fn root(&self) -> PathBuf {
        catalog::runtime_root(&self.deps.user_data)
    }

    pub(crate) fn now(&self) -> i64 {
        self.deps.writer.now()
    }

    /// `invalidateRuntimeAuth(provider)` for something this side did: forgotten, and every window
    /// told to ask again (EO-903).
    pub(crate) fn invalidate_and_announce(&self, runtime: Option<Runtime>) {
        for forgotten in self.auth.invalidate(runtime) {
            self.deps
                .writer
                .push("runtime:changed", json!({ "provider": forgotten.id() }));
        }
    }

    /// `runtimeSignedIn(runtime)`: forgotten, announced, and the backend's listeners told.
    pub(crate) fn signed_in(&self, runtime: Runtime) {
        self.invalidate_and_announce(Some(runtime));
        if let Some(core) = self.core.upgrade() {
            core.bus.announce(&Announcement::RuntimeSignedIn {
                runtime: runtime.id().to_owned(),
            });
        }
    }

    /// `context.onChanged(provider)`: `config:changed`, then `runtime:changed` naming it.
    pub(crate) fn changed(&self, runtime: Runtime) {
        self.deps.writer.push("config:changed", json!({}));
        self.deps
            .writer
            .push("runtime:changed", json!({ "provider": runtime.id() }));
    }

    /// `engine?.notifyStateChange()`.
    pub(crate) fn state_changed(&self) {
        if let Some(core) = self.core.upgrade() {
            core.bus
                .announce(&Announcement::StateChanged { promptly: false });
        }
    }
}

/// `{provider, executablePath, storedKey}`, as the backend asks about a binary.
fn binary(args: &Value) -> Result<(Runtime, Option<String>, bool), String> {
    let runtime = args["provider"]
        .as_str()
        .and_then(Runtime::of)
        .ok_or_else(|| format!("not a runtime EO manages: {}", args["provider"]))?;
    let path = args["executablePath"].as_str().map(str::to_owned);
    Ok((runtime, path, args["storedKey"].as_bool().unwrap_or(false)))
}

impl Subsystem for Runtimes {
    fn call(&self, core: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        let inner = Rc::clone(&self.0);
        let answer: LocalAnswer = match method {
            // The backend's: the dispatch preflight, side calls, its status reads.
            "auth" => match binary(&args) {
                Ok((runtime, path, stored_key)) => {
                    let asked = inner.auth.runtime_auth(runtime, path, stored_key, core);
                    Box::pin(async move { Ok(asked.await) })
                }
                Err(error) => Box::pin(std::future::ready(Err(error))),
            },
            "cached" => Box::pin(std::future::ready(binary(&args).map(
                |(runtime, path, stored_key)| {
                    inner
                        .auth
                        .cached(runtime, path.as_deref(), stored_key, inner.now())
                },
            ))),
            // Announced by the backend, which caused it.
            "invalidate" => {
                let runtime = args["provider"].as_str().and_then(Runtime::of);
                inner.auth.invalidate(runtime);
                Box::pin(std::future::ready(Ok(Value::Null)))
            }
            "reconcile" => {
                inner.reconcile_at_launch();
                Box::pin(std::future::ready(Ok(Value::Null)))
            }
            // The router's, each with a payload the contract has already accepted.
            "status" => Box::pin(async move { inner.status_with_auth(&args).await }),
            "describe" => Box::pin(async move { inner.describe(&args).await }),
            "install" => Box::pin(async move { inner.install_command(&args).await }),
            "setAutomaticUpdates" => {
                Box::pin(async move { inner.set_automatic_updates(&args).await })
            }
            "setEnabled" => Box::pin(std::future::ready(inner.set_enabled(&args))),
            "remove" => Box::pin(std::future::ready(inner.remove(&args))),
            "startSignIn" => Box::pin(async move { inner.start_sign_in(&args).await }),
            "submitSignInCode" => Box::pin(async move { inner.submit_sign_in_code(&args).await }),
            "cancelSignIn" => Box::pin(std::future::ready(inner.cancel_sign_in_command(&args))),
            "signInWithApiKey" => Box::pin(async move { inner.sign_in_with_api_key(&args).await }),
            "removeApiKey" => Box::pin(std::future::ready(inner.remove_api_key(&args))),
            // W8 C4b's channels (`core::channels::backends`): `runtimeStatus`, which asks the
            // binary nothing, and the sandbox asked of the binary a dispatch would run
            // (`sandboxStatus`'s `check(provider, dispatchedRuntimePath(context, payload))`).
            "statusWithoutAuth" => Box::pin(std::future::ready(inner.status(
                args["provider"].as_str().unwrap_or_default(),
                args["executablePath"].as_str(),
            ))),
            "sandbox" => {
                let provider = args["provider"].as_str().unwrap_or_default().to_owned();
                let target = match status::provider_of(&provider) {
                    Some(runtime) => inner.auth_target(runtime, args["executablePath"].as_str()),
                    None => Ok(None),
                };
                Box::pin(async move {
                    let target = target?;
                    Ok(
                        crate::core::supervisor::agent_sandbox::sandbox_availability(
                            &provider,
                            target.as_deref(),
                        )
                        .await
                        .unwrap_or(Value::Null),
                    )
                })
            }
            _ => return None,
        };
        Some(answer)
    }
}

/// A checked payload, answered on the actor by `core.runtimes.<method>`.
fn on_actor(core: &CoreHandle, request: &Request, check: check::Check, method: &str) -> Answer {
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

/// The channels this subsystem answers, on the router, reaching the core through `core`.
pub fn register(router: Router, core: &CoreHandle) -> Router {
    let routes: [(&str, check::Check, &str); 11] = [
        ("runtime:status", check::status, "status"),
        ("runtime:describe", check::provider_string, "describe"),
        ("runtime:install", check::provider_string, "install"),
        (
            "runtime:setAutomaticUpdates",
            check::provider_enabled,
            "setAutomaticUpdates",
        ),
        ("runtime:setEnabled", check::provider_enabled, "setEnabled"),
        ("runtime:remove", check::managed_provider, "remove"),
        ("runtime:startSignIn", check::start_sign_in, "startSignIn"),
        (
            "runtime:submitSignInCode",
            check::submit_sign_in_code,
            "submitSignInCode",
        ),
        ("runtime:cancelSignIn", check::session, "cancelSignIn"),
        (
            "runtime:signInWithApiKey",
            check::sign_in_with_api_key,
            "signInWithApiKey",
        ),
        (
            "runtime:removeApiKey",
            check::managed_provider,
            "removeApiKey",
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
