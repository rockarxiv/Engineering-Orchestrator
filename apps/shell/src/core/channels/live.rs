//! What the core's channel handlers ask of the running supervisor (rust/W7D.md, "Seams in live
//! runs"): the part of `EngineHandle` (`ipc/domainCommands.ts`) that is the supervisor's memory
//! rather than the database — its pause, its runs in flight, its item lock, its fold of the
//! pack's gates, and its memory consolidator.
//!
//! The spine (S5) implements [`LiveSupervisor`] for the supervisor it installs when the core owns
//! `core`. Until then [`Unwired`] stands in, and panics with the method's name, so a scenario that
//! reaches one fails loudly. The replay answers it from the table each recorded call carries
//! (`tests/ported/core_channels.rs`).
//!
//! Each method is named in its doc as the TypeScript calls it, which is also the name its table
//! entries carry.

use serde_json::Value;

/// The running supervisor, as the channel handlers reach it.
pub trait LiveSupervisor {
    /// `engine.cancelRun(runId, cancellation?)`: stops a run, saying on whose behalf (EO-175).
    /// `None` is a person asking for the stop and nothing else (`runs:cancel`); `superseded` is a
    /// cancellation that is part of something larger, which says its own sentence.
    fn cancel_run(&self, run_id: &str, cancellation: Option<&str>);
    /// `engine.pause({ cancelRunning })`.
    fn pause(&self, cancel_running: bool);
    /// `engine.resume()`.
    fn resume(&self);
    /// `engine.isPaused()`.
    fn is_paused(&self) -> bool;
    /// `engine.activeRunCount()`, as the JavaScript number it is (the contract holds it to a
    /// non-negative integer).
    fn active_run_count(&self) -> f64;
    /// `engine.finishingRunCount()`: the active runs a pause is waiting out.
    fn finishing_run_count(&self) -> f64;
    /// `engine.itemLock.isHeld(itemId)`: whether a dispatch has claimed the item (EO-132), which
    /// the runs table cannot say while a dispatch is still preparing.
    fn item_lock_held(&self, item_id: &str) -> bool;
    /// `engine.dispatchBlockerFor(itemId)`: why the next tick would not pick the item up, with the
    /// pack's gates folded in (KAN-161); an `ItemBlocker`, or `null`.
    fn dispatch_blocker_for(&self, item_id: &str) -> Value;
    /// `engine.notifyStateChange(options?)`: the scheduler asked to look again; `promptly` brings
    /// the tick forward.
    fn notify_state_change(&self, promptly: Option<bool>);
    /// `engine.consolidateMemoryNow(scope)` (EO-589): the consolidator's answer, as the contract's
    /// `MemoryConsolidateNowResultSchema` reads it.
    fn consolidate_memory_now(&self, scope: &Value) -> Value;
}

/// No supervisor yet: every method panics with its name (rust/W7D.md).
pub struct Unwired;

fn unwired(name: &str) -> ! {
    panic!("{name} reached the live supervisor, which is not wired yet (rust/W7D.md, S5)")
}

impl LiveSupervisor for Unwired {
    fn cancel_run(&self, _: &str, _: Option<&str>) {
        unwired("cancelRun")
    }
    fn pause(&self, _: bool) {
        unwired("pause")
    }
    fn resume(&self) {
        unwired("resume")
    }
    fn is_paused(&self) -> bool {
        unwired("isPaused")
    }
    fn active_run_count(&self) -> f64 {
        unwired("activeRunCount")
    }
    fn finishing_run_count(&self) -> f64 {
        unwired("finishingRunCount")
    }
    fn item_lock_held(&self, _: &str) -> bool {
        unwired("itemLock.isHeld")
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        unwired("dispatchBlockerFor")
    }
    fn notify_state_change(&self, _: Option<bool>) {
        unwired("notifyStateChange")
    }
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        unwired("consolidateMemoryNow")
    }
}
