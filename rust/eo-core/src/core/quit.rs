//! Quit (rust/W8.md, D1): every way out of EO through one coordinator, where no backend is
//! spawned — today `eo-core-host --no-backend`, the harness's `rust`, until L1 has the shell stop
//! spawning Node. Wherever a backend runs, `startMain`'s shutdown coordinator answers the shell's
//! `closeRequested` as before (asking the core's supervisor each step under `core`), and nothing
//! here runs.
//!
//! - **The coordinator** ([`Coordinator`]): `shutdownCoordinator.ts`, whole. A close is prevented
//!   while EO is still deciding (the dialog), draining (*Close when finished*: no new run starts,
//!   the core waits until it is idle) or finishing (the background services stopped, then the
//!   supervisor's `shutdown`); a second request joins the first rather than turning a drain into
//!   a cancellation; *Stop agents and close* persists EO's pause before it stops anything, so a
//!   process killed during the cleanup still reopens paused; and the quit itself is the last
//!   thing done. With nothing running it closes without asking.
//! - **The question** ([`question`], [`choice_of`]): "Agents are still working", asked of the
//!   shell's machine as `askQuestion` and read back ([`Machine::ask`]), as `showErrorBox` is
//!   performed there (B1). A machine with nobody to ask, or a dialog that could not be shown on
//!   the shell's, is "Close when finished" (EO-318, `platform/shell.ts`'s fallback).
//! - **The background services** ([`BACKGROUND_SERVICES`]): `stopBackgroundServices` in
//!   `startMain`'s order, each asked of the subsystem that runs it where the core owns it. What
//!   `startMain` also stops that the core has nothing to stop for: the plan usage reads (C4b's),
//!   the trial loop's listener (the core's bus subscriptions end with the process), the kicks
//!   (calls, not loops) and the updater (the core's never checks on a timer).
//! - **The updater's install-on-quit** ([`InstallRequest`], [`quit_or_install`],
//!   [`install_update`]): EO-201 and EO-696. The quit installs a staged update only when
//!   *Restart and update* is what led to it, and *Keep EO open* withdraws that request. The core's
//!   updater stages nothing (`view`'s `updates:install` answers `installUpdate` with nothing
//!   staged), so every quit here is a plain `quit` until Tauri's updater lands.
//! - **The stop** (`core.quit.stop`): `RunningMain.stop()`, which the harness asks for where it
//!   stops a backend without a quit (a restart, a scenario's end): the background services and
//!   the supervisor's `shutdown`, with no dialog and no quit.
//!
//! `core.quit.requestClose` answers whether the close was prevented, as the backend answers the
//! shell's `closeRequested` with `decided`; the rest goes on on the actor.

use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::core::actor::{Core, Install, LocalAnswer, Subsystem};
use crate::core::machine::Machine;
use crate::core::owns::RustOwns;
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::write::Writer;

/// The subsystem's name: `core.quit.<method>`.
pub const NAME: &str = "quit";

// ── The question ───────────────────────────────────────────────────

/// `ShutdownChoice`: the three answers to "Agents are still working".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    KeepOpen,
    CloseWhenFinished,
    CancelAndClose,
}

/// `SHUTDOWN_CHOICES`: in the order of the question's buttons.
pub const CHOICES: [Choice; 3] = [
    Choice::KeepOpen,
    Choice::CloseWhenFinished,
    Choice::CancelAndClose,
];

impl Choice {
    /// As the TypeScript spells it.
    pub fn name(self) -> &'static str {
        match self {
            Self::KeepOpen => "keep-open",
            Self::CloseWhenFinished => "close-when-finished",
            Self::CancelAndClose => "cancel-and-close",
        }
    }

    /// The choice spelled `name`, if it is one.
    pub fn named(name: &str) -> Option<Self> {
        CHOICES.into_iter().find(|choice| choice.name() == name)
    }
}

/// `ACTIVE_RUNS_QUESTION`: what `askQuestion` is asked with.
pub fn question() -> Value {
    json!({
        "title": "Agents are still working",
        "message": "Agents are still working",
        "detail": "Close when finished blocks new agent starts and exits after current work completes. Stop agents and close stops current work and keeps EO paused until you resume it; each agent then carries on where it left off.",
        "buttons": ["Keep EO open", "Close when finished", "Stop agents and close"],
        "defaultIndex": 0,
    })
}

/// `shutdownChoiceOf`: the button pressed, or nobody to ask (`None`), as the choice it means.
/// Nobody to ask drains rather than keeping EO open forever for a person who is not there
/// (EO-318); a button that is not one of the three keeps EO open.
pub fn choice_of(chosen: Option<i64>) -> Choice {
    match chosen {
        None => Choice::CloseWhenFinished,
        Some(index) => usize::try_from(index)
            .ok()
            .and_then(|index| CHOICES.get(index).copied())
            .unwrap_or(Choice::KeepOpen),
    }
}

/// `askQuestion`'s answer, as `platform.askQuestion` reads it: a button's index, or `null`.
fn chosen_in(answer: &Value) -> Option<i64> {
    match answer {
        Value::Null => None,
        // A number that is not a whole index presses no button, as `choices[1.5]` is undefined.
        Value::Number(number) => Some(number.as_i64().unwrap_or(-1)),
        _ => Some(-1),
    }
}

// ── The coordinator ────────────────────────────────────────────────

/// `ShutdownState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Open,
    Choosing,
    Draining,
    Finalizing,
    ReadyToQuit,
}

impl State {
    /// As the TypeScript spells it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Choosing => "choosing",
            Self::Draining => "draining",
            Self::Finalizing => "finalizing",
            Self::ReadyToQuit => "ready-to-quit",
        }
    }
}

/// `ShutdownCoordinatorOptions` and its `ShutdownEngine`: what the coordinator asks, each called
/// at the moment the TypeScript calls it. A future's synchronous part is the call; awaiting it is
/// the `await`.
pub trait Seams {
    /// `engine.activeRunCount()`.
    fn active_run_count(&self) -> usize;
    /// `engine.beginClose({ cancelRunning })`: no new run of any agent starts, the system
    /// agent's included; `cancel_running` stops the ones going too.
    fn begin_close(&self, cancel_running: bool);
    /// `engine.waitForIdle()`.
    fn wait_for_idle(&self) -> LocalFuture<()>;
    /// `engine.shutdown()`.
    fn shutdown(&self) -> LocalFuture<()>;
    /// `showActiveRunsDialog()`: the person's choice, or why the dialog could not be shown.
    fn show_active_runs_dialog(&self) -> LocalFuture<Result<Choice, String>>;
    /// `persistPause()`: EO's pause written, so a relaunch stays paused.
    fn persist_pause(&self);
    /// `stopBackgroundServices()`.
    fn stop_background_services(&self);
    /// `quit()`: the process asked to end, or to end into a staged update.
    fn quit(&self);
    /// `onStayOpen()`: a close that was asked for ended with EO still open (EO-696).
    fn on_stay_open(&self);
}

/// `createShutdownCoordinator`: owns every path out of the process. Requests are idempotent: a
/// second close cannot turn a graceful drain into a cancellation. Lives on the actor; what it
/// awaits it awaits in tasks of its own there (`void choose()`, `void finalize()`).
pub struct Coordinator {
    state: Cell<State>,
    seams: Rc<dyn Seams>,
    me: Weak<Coordinator>,
}

impl Coordinator {
    pub fn new(seams: Rc<dyn Seams>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            state: Cell::new(State::Open),
            seams,
            me: me.clone(),
        })
    }

    /// `state()`.
    pub fn state(&self) -> State {
        self.state.get()
    }

    /// `requestClose(event?)`: the one way out of the process, whatever asked. `prevent` is the
    /// close event's `preventDefault`, when a close event came with the request. Answers whether
    /// this request is the one that started a close: false when one was already under way, which
    /// this call has only joined (EO-696).
    pub fn request_close(&self, prevent: Option<&dyn Fn()>) -> bool {
        if self.state.get() == State::ReadyToQuit {
            return false;
        }
        if let Some(prevent) = prevent {
            prevent();
        }
        if self.state.get() != State::Open {
            return false;
        }
        if self.seams.active_run_count() == 0 {
            // Closes the provider-boundary race for preflight work not counted as an active
            // agent yet. Runtime-only.
            self.seams.begin_close(false);
            tokio::task::spawn_local(self.finalize());
            return true;
        }
        self.state.set(State::Choosing);
        self.choose();
        true
    }

    /// `finalize()`: its synchronous part now, the wait for the engine's shutdown in what it
    /// answers.
    fn finalize(&self) -> LocalFuture<()> {
        if matches!(self.state.get(), State::Finalizing | State::ReadyToQuit) {
            return Box::pin(std::future::ready(()));
        }
        self.state.set(State::Finalizing);
        self.seams.stop_background_services();
        let shutdown = self.seams.shutdown();
        let me = self.me.clone();
        Box::pin(async move {
            shutdown.await;
            if let Some(me) = me.upgrade() {
                me.state.set(State::ReadyToQuit);
                me.seams.quit();
            }
        })
    }

    /// `choose()`: the dialog asked now, its answer acted on when it comes.
    fn choose(&self) {
        let asked = self.seams.show_active_runs_dialog();
        let me = self.me.clone();
        tokio::task::spawn_local(async move {
            let chosen = asked.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            let choice = match chosen {
                Ok(choice) => choice,
                Err(error) => {
                    // A failed native dialog leaves the app open: a warning that could not be
                    // shown is never turned into a destructive shutdown.
                    eprintln!("[eo] failed to show active-agent close warning: {error}");
                    me.state.set(State::Open);
                    me.seams.on_stay_open();
                    return;
                }
            };
            match choice {
                Choice::KeepOpen => {
                    me.state.set(State::Open);
                    me.seams.on_stay_open();
                }
                Choice::CloseWhenFinished => {
                    // Runtime-only: the persistent preference is untouched.
                    me.state.set(State::Draining);
                    me.seams.begin_close(false);
                    me.seams.wait_for_idle().await;
                    me.finalize().await;
                }
                Choice::CancelAndClose => {
                    // A forced close restarts differently, so the pause is persisted first: a
                    // process killed during the cleanup still reopens paused.
                    me.seams.persist_pause();
                    me.seams.begin_close(true);
                    me.finalize().await;
                }
            }
        });
    }
}

// ── The updater's install-on-quit ──────────────────────────────────

/// `InstallRequest` (EO-696): the one bit that tells a restart for an update from an ordinary
/// quit. Set by *Restart and update* just before it asks the coordinator to close, withdrawn
/// when that close does not happen.
#[derive(Debug, Default)]
pub struct InstallRequest(Cell<bool>);

impl InstallRequest {
    pub fn request(&self) {
        self.0.set(true);
    }

    pub fn withdraw(&self) {
        self.0.set(false);
    }

    pub fn is_requested(&self) -> bool {
        self.0.get()
    }
}

/// What the quit asks of the updater (`UpdateController`'s `isStaged` and `installStaged`).
pub trait StagedUpdate {
    fn is_staged(&self) -> bool;
    /// Closes every window and quits into the update, by itself.
    fn install_staged(&self);
}

/// `quitOrInstall`, called: leave, or — only when the person pressed *Restart and update* and
/// that is what led here — leave into the staged update. Every other quit leaves a download on
/// disk.
pub fn quit_or_install(
    controller: Option<&dyn StagedUpdate>,
    request: &InstallRequest,
    quit: impl FnOnce(),
) {
    match controller {
        Some(staged) if request.is_requested() && staged.is_staged() => staged.install_staged(),
        _ => quit(),
    }
}

/// `installUpdate`: *Restart and update* pressed. `requested: true` means the coordinator was
/// asked, not that EO is going: the request is marked before it is asked (a close with nothing
/// running quits without asking anybody), kept by a second press during the close the first one
/// started, and withdrawn when the press is not what leads to the quit.
pub fn install_update(
    controller: Option<&dyn StagedUpdate>,
    request: &InstallRequest,
    request_close: impl FnOnce() -> bool,
) -> Value {
    if !controller.is_some_and(StagedUpdate::is_staged) {
        return json!({ "requested": false });
    }
    let already_requested = request.is_requested();
    request.request();
    if request_close() || already_requested {
        return json!({ "requested": true });
    }
    request.withdraw();
    json!({ "requested": false })
}

// ── On the core ────────────────────────────────────────────────────

/// `stopBackgroundServices`, in `startMain`'s order, as the core's subsystems answer it: each
/// method asked where the core owns the subsystem named beside it. The loops that wait for the
/// keychain first (the outbox drain and the packs' loops, the Jira pull among them; the watch
/// intake), then the archive and message sweeps, the job scheduler, and the MCP hosts — the
/// outside clients' listener, whose open notification stream would otherwise hold the process,
/// and EO's own.
pub const BACKGROUND_SERVICES: [(&str, &str); 5] = [
    (crate::core::outbound::NAME, "core.outbound.stopSending"),
    (crate::core::jobs::NAME, "core.jobs.stopWatches"),
    (crate::core::outbound::NAME, "core.outbound.stopSweeps"),
    (crate::core::jobs::NAME, "core.jobs.stopScheduler"),
    (crate::core::mcp::NAME, "core.mcp.stop"),
];

/// What the quit is installed with.
pub struct Config {
    /// The shell's machine: where the question is asked and the quit performed.
    pub machine: Arc<dyn Machine>,
    /// Where the persisted pause is written.
    pub writer: Arc<Writer>,
    /// What the core owns this launch: whose background services there are to stop.
    pub owns: RustOwns,
}

/// `quit`, as [`crate::core::Config::subsystems`] takes it.
pub fn install(config: Config) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |core: &Rc<Core>| {
            let seams = Rc::new(CoreSeams {
                core: Rc::downgrade(core),
                config,
                install_request: InstallRequest::default(),
            });
            let coordinator = Coordinator::new(Rc::clone(&seams) as Rc<dyn Seams>);
            Rc::new(Quit { coordinator, seams }) as Rc<dyn Subsystem>
        }),
    )
}

/// The coordinator's seams on the core: the supervisor this thread installed, the shell's
/// machine, the core's subsystems.
struct CoreSeams {
    core: Weak<Core>,
    config: Config,
    install_request: InstallRequest,
}

/// No supervisor (the core does not own `core`): nothing runs, so there is nothing to wait for.
fn supervisor() -> Option<Rc<crate::core::supervisor::run_supervisor::Supervisor>> {
    crate::core::supervisor::install::installed()
}

impl Seams for CoreSeams {
    fn active_run_count(&self) -> usize {
        supervisor().map_or(0, |supervisor| supervisor.active_run_count())
    }

    fn begin_close(&self, cancel_running: bool) {
        if let Some(supervisor) = supervisor() {
            supervisor.begin_close(cancel_running);
        }
    }

    fn wait_for_idle(&self) -> LocalFuture<()> {
        let supervisor = supervisor();
        Box::pin(async move {
            if let Some(supervisor) = supervisor {
                supervisor.wait_for_idle().await;
            }
        })
    }

    fn shutdown(&self) -> LocalFuture<()> {
        let supervisor = supervisor();
        Box::pin(async move {
            if let Some(supervisor) = supervisor {
                supervisor.shutdown().await;
            }
        })
    }

    /// `platform.askQuestion`, on the shell's machine. A question it could not ask is answered
    /// as nobody being there to ask, as `platform/shell.ts`'s `ask` falls back to `null`.
    fn show_active_runs_dialog(&self) -> LocalFuture<Result<Choice, String>> {
        let asked = self.config.machine.ask("askQuestion", question());
        Box::pin(async move {
            let chosen = match asked.await {
                Ok(answer) => chosen_in(&answer),
                Err(error) => {
                    eprintln!("[eo] the shell could not askQuestion: {error}");
                    None
                }
            };
            Ok(choice_of(chosen))
        })
    }

    /// `persistEnginePause(db)`.
    fn persist_pause(&self) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let store = crate::core::supervisor::install::store_on(&core, &self.config.writer);
        if let Err(error) = crate::core::repo::settings::set_setting(
            &store,
            crate::core::channels::commands::ENGINE_PAUSED_KEY,
            &Value::Bool(true),
        ) {
            eprintln!("[eo] EO's pause could not be saved before it closed: {error}");
        }
    }

    fn stop_background_services(&self) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
        for (subsystem, method) in BACKGROUND_SERVICES {
            if self.config.owns.has(subsystem) {
                // Each stops in its synchronous part; nothing is waited for, as there.
                drop(core.call(method, json!({})));
            }
        }
    }

    /// `quitOrInstall(updates.current, installRequest, () => platform.quit())`. The core's
    /// updater stages nothing, so this is the shell's `quit`.
    fn quit(&self) {
        quit_or_install(None, &self.install_request, || {
            self.config.machine.perform("quit", json!({}));
        });
    }

    /// `installRequest.withdraw`.
    fn on_stay_open(&self) {
        self.install_request.withdraw();
    }
}

/// The subsystem: the coordinator, and the seams `stop` reuses.
struct Quit {
    coordinator: Rc<Coordinator>,
    seams: Rc<CoreSeams>,
}

impl Subsystem for Quit {
    fn call(&self, _core: &Rc<Core>, method: &str, _args: Value) -> Option<LocalAnswer> {
        Some(match method {
            // The shell's `closeRequested`, of either kind: Electron's main-window `close` and
            // `before-quit` reach the one coordinator alike.
            "requestClose" => {
                let prevented = Cell::new(false);
                self.coordinator
                    .request_close(Some(&|| prevented.set(true)));
                Box::pin(std::future::ready(Ok(
                    json!({ "prevented": prevented.get() }),
                )))
            }
            // `RunningMain.stop()`: the background services, then the engine.
            "stop" => {
                self.seams.stop_background_services();
                let shutdown = self.seams.shutdown();
                Box::pin(async move {
                    shutdown.await;
                    Ok(Value::Null)
                })
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_to_ask_drains_and_an_unknown_button_keeps_eo_open() {
        assert_eq!(choice_of(None), Choice::CloseWhenFinished);
        assert_eq!(choice_of(Some(2)), Choice::CancelAndClose);
        assert_eq!(choice_of(Some(3)), Choice::KeepOpen);
        assert_eq!(choice_of(Some(-1)), Choice::KeepOpen);
        assert_eq!(chosen_in(&json!(null)), None);
        assert_eq!(chosen_in(&json!(1)), Some(1));
        assert_eq!(choice_of(chosen_in(&json!(1.5))), Choice::KeepOpen);
        assert_eq!(choice_of(chosen_in(&json!("1"))), Choice::KeepOpen);
    }
}
