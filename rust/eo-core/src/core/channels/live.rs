//! What the core's channel handlers ask of the running supervisor (rust/W7D.md, "Seams in live
//! runs"): the part of `EngineHandle` (`ipc/domainCommands.ts`) that is the supervisor's memory
//! rather than the database — its pause, its runs in flight, its item lock, its fold of the
//! pack's gates, and its memory consolidator.
//!
//! The spine (S5) implements [`LiveSupervisor`] for the supervisor it installs when the core owns
//! `core`. Until then [`Unwired`] stands in, and panics with the method's name, so a scenario that
//! reaches one fails loudly. The replay answers it from the table each recorded call carries
//! (`apps/shell/tests/ported/core_channels.rs`).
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
    /// the tick forward. The live supervisor makes it through the core's bus, so it is observed
    /// as the `stateChanged` effect the TypeScript's handler made, whichever channel made it
    /// (`Bus::state_changed`, rust/W7D.md, F1).
    fn notify_state_change(&self, promptly: Option<bool>);
    /// `engine.consolidateMemoryNow(scope)` (EO-589): the consolidator's answer, as the contract's
    /// `MemoryConsolidateNowResultSchema` reads it.
    fn consolidate_memory_now(&self, scope: &Value) -> Value;
    /// `engine.memoryConsolidationPending(scope)` (EO-589): `"queued"`, `"running"` or `null`.
    fn memory_consolidation_pending(&self, scope: &Value) -> Value;
    /// `engine.itemLock.acquire(itemId)` (EO-132): the claim, as the release that gives it back
    /// (idempotent, and only ever the claim it was handed), or `None` while somebody else has the
    /// item. What the repository index channels hold while the indexer works (F1b).
    fn claim_item(&self, _item_id: &str) -> Option<Release> {
        unwired("itemLock.acquire")
    }
    /// `setTimeout(resolve, ms)`: a wait on the supervisor's timers, as a channel that polls
    /// (Rebuild waiting for the run it stopped to let go) waits.
    fn sleep(&self, _ms: u64) -> crate::core::supervisor::seams::LocalFuture<()> {
        unwired("setTimeout")
    }
    /// `engine.offerWork(deviceId, capacity, blockedRuntimes)` (EO-324): what the record leases
    /// the asking device, as `{ dispatch, lease }` pairs, the record's scheduler being this
    /// supervisor's (`record:work`, F1b).
    fn offer_work(
        &self,
        _device_id: &str,
        _capacity: i64,
        _blocked_runtimes: &[String],
    ) -> crate::core::supervisor::seams::LocalFuture<crate::core::store::Outcome<Vec<Value>>> {
        unwired("offerWork")
    }
    /// `engine.resumeItem(itemId)`: a reply carrying the item's parked run on (`comments:post`,
    /// W8 C3). The future ends when the resume has, with what it threw where it did.
    fn resume_item(
        &self,
        _item_id: &str,
    ) -> crate::core::supervisor::seams::LocalFuture<crate::core::store::Outcome<()>> {
        unwired("resumeItem")
    }
    /// `engine.steerRun(runId, message)` (EO-176): the message said into the running turn, as
    /// `steered`, `queued`, `unsupported`, `turn-over` or `no-live-run` (`comments:post`, C3).
    fn steer_run(
        &self,
        _run_id: &str,
        _message: Value,
    ) -> crate::core::supervisor::seams::LocalFuture<Value> {
        unwired("steerRun")
    }
    /// Work a channel sets going and does not wait for (`void promise`): a resume, a steer that
    /// lands after the person was answered. It runs beside the supervisor's own (C3).
    fn spawn(&self, _work: crate::core::supervisor::seams::LocalFuture<()>) {
        unwired("spawn")
    }
    /// `engine.prewarmConversation(itemId, agentId)` (`assist:prewarm`, W8 C8b): whether a warm
    /// backend was asked for the turn a person is typing; a throw where the supervisor threw.
    fn prewarm_conversation(
        &self,
        _item_id: &str,
        _agent_id: &str,
    ) -> crate::core::supervisor::seams::LocalFuture<Result<bool, String>> {
        unwired("prewarmConversation")
    }
    /// `engine.suggestedReplyMade(conversationId, runId)` (`assist:suggestionUsed`, EO-895, C8b):
    /// whether EO passed a suggested reply on to this chat after that run.
    fn suggested_reply_made(&self, _conversation_id: &str, _run_id: &str) -> bool {
        unwired("suggestedReplyMade")
    }
    /// The machine's attachment store (`AttachmentStorage` on `<userData>/attachments`), where a
    /// comment's files are kept; `None` on an installation with nowhere to keep one (C3).
    fn attachments(
        &self,
    ) -> Option<std::rc::Rc<crate::core::supervisor::run_attachments::RunFileStore>> {
        unwired("attachmentStorage")
    }
}

/// What [`LiveSupervisor::claim_item`] hands back: the claim's release.
pub type Release = std::rc::Rc<dyn Fn()>;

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
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        unwired("memoryConsolidationPending")
    }
}

/// What a channel hands to something other than the supervisor that answers later or elsewhere:
/// a module entry check, which runs a module (`withModuleEntryChecks`, EO-736, on the core's
/// module launcher, `core::jobs`), and the organisation's record (`notifyVersionMoveAsked`, the
/// device record's queue, S12). The replay answers them from tables; `Unwired` panics.
pub trait Doors {
    /// `moduleEntryRefusal(db, arrival)`: the verdict of the module rules `checks` an item
    /// entering as `item` (from `from_step_id`) meets at `door`, or `None` to let it in.
    fn module_verdict(
        &self,
        door: &str,
        item: &Value,
        from_step_id: &Value,
        checks: &Value,
    ) -> crate::core::store::Outcome<Option<String>>;
    /// `notifyVersionMoveAsked(db, { itemId, version, commentId, note })`: a version move on an
    /// item the record holds, asked of the record rather than written here.
    fn version_move_asked(&self, item_id: &str, version: &Value, comment_id: &str, note: &str);
    /// `remote.memoryConsolidations(scope)` (EO-482): a moved project's consolidations, which
    /// its organisation's record keeps (the device record, S12).
    fn record_memory_consolidations(
        &self,
        scope: &Value,
    ) -> crate::core::supervisor::seams::LocalFuture<crate::core::store::Outcome<Value>>;
}

impl Doors for Unwired {
    fn module_verdict(
        &self,
        _: &str,
        _: &Value,
        _: &Value,
        _: &Value,
    ) -> crate::core::store::Outcome<Option<String>> {
        unwired("moduleEntryRefusal")
    }
    fn version_move_asked(&self, _: &str, _: &Value, _: &str, _: &str) {
        unwired("notifyVersionMoveAsked")
    }
    fn record_memory_consolidations(
        &self,
        _: &Value,
    ) -> crate::core::supervisor::seams::LocalFuture<crate::core::store::Outcome<Value>> {
        unwired("remote.memoryConsolidations")
    }
}
