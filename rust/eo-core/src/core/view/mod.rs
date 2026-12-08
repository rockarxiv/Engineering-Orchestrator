//! `view`: what is on the person's screen, the canvas's tabs, and the updater's answers, in the
//! core (rust/CORE.md §2, W2; §1.10's "Current view", "Canvas tabs" and "Updater status"). While
//! Rust owns `view` the router answers `view:publish`, `canvas:*` and `updates:*` here
//! ([`register`]); the backend still answers `view:current`, which resolves the snapshot against
//! the database, and asks for the snapshot with `core.view.published`, as does the assistant's
//! "which board is beside this chat" (`assistCommands.ts`). `EO_RUST_OFF=view` returns all of it
//! to the backend.
//!
//! - **The current view** (`ipc/currentView.ts`): the last snapshot a window published, replaced
//!   whole on every publish, and forgotten when the window that published it goes (EO-192). In
//!   memory by design: it is true only while somebody is looking.
//! - **The canvas window** (`ipc/canvasWindow.ts`, EO-383): the tabs it opens with
//!   (`carried`), the tabs a "Pop in" hands back (`restoring`), and whether it is out, as the
//!   backend's shell platform reckons it: what the shell last reported, marked out the moment it
//!   is asked to open one (`platform/shell.ts`). The window itself is the shell's, asked for
//!   through the [`Machine`].
//! - **The updater** (`updater.ts`, `ipc/updateCommands.ts`): the shell has no update feed yet
//!   (an updater is the person's decision, ARCHITECTURE.md §21.9), and the backend it starts has
//!   none either (`loadAutoUpdater` answers nothing). A build that is not packaged is
//!   `unsupported`, as the backend answers it, and Settings → Updates says it runs from source
//!   and offers no button. A packaged one offers no control that would do nothing (invariant 12):
//!   it is `manual`, which leaves Settings → Updates out and never draws the corner card, and its
//!   status says plainly that updates come with the next release. It is announced once with
//!   `updates:changed`, as the backend's replaced controller is. `manual` on macOS too (EO-698).
//!   Nothing is ever staged, so `updates:install` never asks to restart and
//!   `updates:openReleasePage` never opens anything.
//!
//! Every answer goes through the contract's request schema first ([`check`]), as
//! `handleIpcRequest` does, and the pushes go out as the backend's own (`pushed`), so its
//! listeners and every window hear them.

pub mod check;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::core::actor::{Core, CoreHandle, Install, LocalAnswer, Subsystem};
use crate::core::machine::Machine;
use crate::ported::write::Pusher;
use crate::ported::{answer_void, ok, ready, refused};
use crate::router::{Answer, Request, Router};

/// The subsystem's name: `core.view.*`, and what `rustOwns` names.
pub const NAME: &str = "view";

/// The channels answered here while Rust owns `view`.
pub const CHANNELS: [&str; 6] = [
    "view:publish",
    "canvas:window",
    "canvas:open",
    "canvas:close",
    "canvas:ask",
    "canvas:state",
];

/// The updater's channels, answered here while Rust owns `view`.
pub const UPDATE_CHANNELS: [&str; 5] = [
    "updates:status",
    "updates:check",
    "updates:download",
    "updates:install",
    "updates:openReleasePage",
];

/// What the subsystem is made with. `Send`, so the shell can hand it to the core's thread.
pub struct Config {
    /// Where its pushes go: the backend, which emits them as its own.
    pub pusher: Arc<dyn Pusher>,
    /// Where the canvas window is opened, closed, and the main window raised.
    pub machine: Arc<dyn Machine>,
}

/// The windows as the shell last reported them (`state`), and the canvas as the backend
/// reckons it between reports.
#[derive(Clone, Copy, Default)]
struct Windows {
    reported_canvas: bool,
    reported_main: bool,
    /// `state.canvas` in `platform/shell.ts`: the report, or `true` since an `openCanvas`.
    canvas: bool,
}

/// The subsystem, on the actor.
pub struct View {
    deps: Config,
    published: RefCell<Option<Value>>,
    carried: RefCell<Option<Value>>,
    restoring: RefCell<Option<Value>>,
    windows: Cell<Windows>,
}

/// `view`, as [`crate::core::Config::subsystems`] takes it.
pub fn install(config: Config) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |_: &Rc<Core>| Rc::new(View::new(config)) as Rc<dyn Subsystem>),
    )
}

impl View {
    pub fn new(deps: Config) -> Self {
        Self {
            deps,
            published: RefCell::new(None),
            carried: RefCell::new(None),
            restoring: RefCell::new(None),
            windows: Cell::new(Windows::default()),
        }
    }

    fn has_canvas(&self) -> bool {
        self.windows.get().canvas
    }

    fn open_canvas(&self, path: &Value) {
        let mut windows = self.windows.get();
        windows.canvas = true;
        self.windows.set(windows);
        self.deps
            .machine
            .perform("openCanvas", json!({ "path": path }));
    }

    /// `popOutCanvas`: the canvas in its own window, with these tabs.
    pub fn pop_out(&self, tabs: Value) -> Value {
        let active = tabs["active"].clone();
        *self.carried.borrow_mut() = Some(tabs);
        // The shell's `openCanvas` always answers that it opened one.
        self.open_canvas(&active);
        *self.restoring.borrow_mut() = None;
        self.deps.pusher.push(
            "canvas:changed",
            json!({ "poppedOut": true, "restore": null }),
        );
        json!({ "opened": true })
    }

    /// `openInCanvas`: an address as a tab in the popped-out canvas.
    pub fn open_in(&self, path: &Value) -> Value {
        if !self.has_canvas() {
            return json!({ "opened": false });
        }
        let mut tabs: Vec<Value> = self
            .carried
            .borrow()
            .as_ref()
            .and_then(|carried| carried["tabs"].as_array().cloned())
            .unwrap_or_default();
        tabs.retain(|tab| tab != path);
        tabs.push(path.clone());
        *self.carried.borrow_mut() = Some(json!({ "tabs": tabs, "active": path }));
        self.open_canvas(path);
        self.deps
            .pusher
            .push("canvas:opened", json!({ "path": path }));
        json!({ "opened": true })
    }

    /// `closeCanvas`: "Pop in" with tabs to restore, "Close the canvas" without.
    pub fn close(&self, restore: Value) -> Value {
        if !self.has_canvas() {
            return json!({ "closed": false });
        }
        let popping_in = !restore.is_null();
        *self.restoring.borrow_mut() = Some(restore);
        if popping_in {
            self.deps.machine.perform("showWindow", json!({}));
        }
        self.deps.machine.perform("closeCanvas", json!({}));
        json!({ "closed": true })
    }

    /// `askFromCanvas`: the main window forward, its composer asked for.
    pub fn ask(&self) -> Value {
        if !self.has_canvas() {
            return json!({ "handed": false });
        }
        self.deps.machine.perform("showWindow", json!({}));
        self.deps.pusher.push("canvas:asked", json!({}));
        json!({ "handed": true })
    }

    /// `canvasState`: whether the canvas is out, and what its window opens with.
    pub fn state(&self) -> Value {
        let carried = self.carried.borrow();
        match (&*carried, self.has_canvas()) {
            (Some(carried), true) => {
                json!({ "poppedOut": true, "tabs": carried["tabs"], "active": carried["active"] })
            }
            (_, out) => json!({ "poppedOut": out, "tabs": [], "active": null }),
        }
    }

    /// The shell reported its windows (`state`): what `platform/shell.ts` does with a report. A
    /// window going takes what it was showing with it, and the canvas's going is said to the
    /// main window (`canvasWindowClosed`).
    pub fn reported(&self, canvas: bool, main_window: Option<bool>) {
        let was = self.windows.get();
        let now = Windows {
            reported_canvas: canvas,
            reported_main: main_window.unwrap_or(was.reported_main),
            canvas,
        };
        self.windows.set(now);
        if was.reported_canvas && !now.reported_canvas {
            *self.published.borrow_mut() = None;
            let restore = self.restoring.borrow_mut().take().unwrap_or(Value::Null);
            *self.carried.borrow_mut() = None;
            self.deps.pusher.push(
                "canvas:changed",
                json!({ "poppedOut": false, "restore": restore }),
            );
        }
        if was.reported_main && !now.reported_main {
            *self.published.borrow_mut() = None;
        }
    }
}

impl Subsystem for View {
    fn call(&self, _core: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        let answer = match method {
            // The backend's: `view:current` and the assistant's board, read here.
            "published" => self.published.borrow().clone().unwrap_or(Value::Null),
            // The router's, each with a payload the contract has already accepted.
            "publish" => {
                *self.published.borrow_mut() = Some(args);
                json!({ "published": true })
            }
            "canvasWindow" => self.pop_out(args),
            "canvasOpen" => self.open_in(&args["path"]),
            "canvasClose" => self.close(args["restore"].clone()),
            "canvasAsk" => self.ask(),
            "canvasState" => self.state(),
            // The shell's, whenever it reports its windows.
            "reported" => {
                self.reported(
                    args["canvas"].as_bool().unwrap_or(false),
                    args.get("mainWindow").and_then(Value::as_bool),
                );
                Value::Null
            }
            _ => return None,
        };
        Some(Box::pin(std::future::ready(Ok(answer))))
    }
}

/// What the updater answers on this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Updates {
    /// `platform.isPackaged`.
    pub packaged: bool,
    /// Whether this build is updated by hand (macOS, EO-698).
    pub manual: bool,
}

impl Updates {
    /// The status every `updates:*` that reports one answers with.
    pub fn status(self) -> Value {
        if self.packaged {
            // Updated by hand, whatever the platform: there is no updater to check with, so no
            // surface offers a button that would do nothing.
            return json!({
                "state": "error",
                "message": "This build does not update itself: updates come with the next release.",
                "lastCheckedAt": null,
                "manual": true,
            });
        }
        let mut status = json!({ "state": "unsupported" });
        if self.manual {
            status["manual"] = Value::Bool(true);
        }
        status
    }

    /// What the backend's deferred updater announces once its controller stands: on a packaged
    /// build, `updates:changed`, so an open Updates section asks again.
    pub fn started(self, pusher: &dyn Pusher) {
        if self.packaged {
            pusher.push("updates:changed", json!({}));
        }
    }
}

/// A checked payload, answered on the actor by `core.view.<method>`.
fn on_actor(core: &CoreHandle, request: &Request, check: Check, method: &str) -> Answer {
    match check(request.payload.as_ref()) {
        Err(issues) => ready(refused(&request.channel, issues)),
        Ok(payload) => {
            let answer = core.call(&format!("core.{NAME}.{method}"), payload);
            Box::pin(async move {
                match answer.await {
                    Ok(data) => ok(data),
                    Err(error) => {
                        eprintln!("[eo-core] the view could not answer: {error}");
                        json!({ "ok": false, "error": { "message": "Internal error" } })
                    }
                }
            })
        }
    }
}

/// A request schema, as [`check`] holds one: the payload zod hands the handler, or its issues.
type Check = fn(Option<&Value>) -> Result<Value, Vec<String>>;

fn void(payload: Option<&Value>) -> Result<Value, Vec<String>> {
    crate::ported::check_void(payload).map(|()| Value::Null)
}

/// The channels this subsystem answers, on the router, reaching the core through `core`.
pub fn register(router: Router, core: &CoreHandle, updates: Updates) -> Router {
    let routes: [(&str, Check, &str); 6] = [
        ("view:publish", check::view_snapshot, "publish"),
        ("canvas:window", check::canvas_tabs, "canvasWindow"),
        ("canvas:open", check::canvas_open, "canvasOpen"),
        ("canvas:close", check::canvas_close, "canvasClose"),
        ("canvas:ask", void, "canvasAsk"),
        ("canvas:state", void, "canvasState"),
    ];
    let mut router = router;
    for (channel, check, method) in routes {
        let core = core.clone();
        router = router.with(channel, move |request: Request| -> Answer {
            on_actor(&core, &request, check, method)
        });
    }
    let status = updates.status();
    for channel in ["updates:status", "updates:check", "updates:download"] {
        let status = status.clone();
        router = router.with(channel, move |request: Request| -> Answer {
            answer_void(&request, || Ok(status.clone()))
        });
    }
    router
        .with("updates:install", |request: Request| -> Answer {
            answer_void(&request, || Ok(json!({ "requested": false })))
        })
        .with("updates:openReleasePage", |request: Request| -> Answer {
            answer_void(&request, || Ok(json!({ "opened": false })))
        })
}

#[cfg(test)]
mod tests;
