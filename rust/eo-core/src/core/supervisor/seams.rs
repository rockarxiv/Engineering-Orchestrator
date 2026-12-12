//! What the spine (rust/W7D.md, S5) asks of what later slices own: one trait per slice, each with
//! an [`Unwired`] implementation that panics with the TypeScript function's name, so a scenario
//! that reaches one fails loudly and stays in `coreNotYet.json` ("Seams in live runs").
//!
//! - [`Pack`]: the developer pack and the registry it folds (W5 never landed), over a Rust→Node
//!   `call pack.<kind>.<method>` that carries a cancel message. The one seam with a live
//!   implementation here, [`NodePack`], since the pack stays Node's until W8.
//! - [`SideCalls`] (S10a), [`Reviews`] (S10b), [`Mentions`] (S7), [`Builtins`] (S8),
//!   [`DeviceRecord`] (S12), [`WriteBridge`] (S6), [`Assistant`] (S11) and [`Guards`] (S9).
//!
//! A seam the tick asks on every pass answers "nothing to do" where the state it reads says there
//! is nothing (no pending mention, no forced restart, no stale run), and panics only once there is
//! something its slice would have to do, so the loop runs for the scenarios that need none of it.

use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use super::side_call_slots::AbortSignal;
use crate::ported::write::Pusher;

/// A future on the core's single thread.
pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

fn unwired(name: &str, slice: &str) -> ! {
    panic!("{name} is not wired in Rust yet (rust/W7D.md, {slice})")
}

// ── The pack (W5 never landed; the seam stays until W8) ─────────────

/// The developer pack and the registry folded from the installed packs, which are Node's until
/// W8: `call pack.<kind>.<method>(args)`, answered with what the TypeScript returned or the
/// message of what it threw. `cancel` aborts the call where it is still running (the run it was
/// for was cancelled); the answer is then whatever the call said on its way out.
pub trait Pack {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        cancel: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>>;
}

/// No pack: every call panics with `pack.<kind>.<method>`.
pub struct Unwired;

impl Pack for Unwired {
    fn call(
        &self,
        kind: &str,
        method: &str,
        _: Value,
        _: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        unwired(
            &format!("pack.{kind}.{method}"),
            "the pack over call pack.*, until W8",
        )
    }
}

/// The link's `ask`, as the core host and the shell make it (`Pusher::ask`).
pub type AskFn = Arc<dyn Fn(&str, Value) -> crate::ported::write::Asked + Send + Sync>;

/// The pack in the backend: each call is the link's `ask` of `pack` with `{ call, kind, method,
/// args }`, and a cancel the same question with `{ cancel: call }` (`ipc/packAnswers.ts`).
pub struct NodePack {
    ask: AskFn,
    next: Cell<u64>,
}

impl NodePack {
    pub fn new(ask: AskFn) -> Self {
        Self {
            ask,
            next: Cell::new(1),
        }
    }

    /// The backend's `ask`, through the pusher the core's writes push through.
    pub fn of(pusher: Arc<dyn Pusher>) -> Self {
        Self::new(Arc::new(move |question: &str, args: Value| {
            pusher.ask(question, args)
        }))
    }
}

/// The question every pack call is asked as.
pub const PACK_QUESTION: &str = "pack";

impl Pack for NodePack {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        cancel: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        let call = self.next.get();
        self.next.set(call + 1);
        let asked = (self.ask)(
            PACK_QUESTION,
            json!({ "call": call, "kind": kind, "method": method, "args": args }),
        );
        if let Some(cancel) = &cancel {
            let ask = Arc::clone(&self.ask);
            let send = move || {
                // Its answer is the call's own: nothing waits on this one.
                drop((ask)(PACK_QUESTION, json!({ "cancel": call })));
            };
            if cancel.aborted() {
                send();
            } else {
                cancel.on_abort(send);
            }
        }
        Box::pin(asked)
    }
}

// ── The later slices ────────────────────────────────────────────────

/// S10a: side calls (`sideCalls/sideCall.ts`) and memory's model calls.
pub trait SideCalls {
    /// `memoryForTurn`'s `memory_select` side call, for a dispatch whose scopes hold more than
    /// the delivery can carry.
    fn select_memory(&self, input: Value) -> LocalFuture<Result<Value, String>>;
    /// `sideCaller.abortAll()` at shutdown.
    fn abort_all(&self);
    /// `extractAfterRun(runId, item, agent)`: memory extracted by a side call, where the learning
    /// review fell back.
    fn extract_after_run(&self, run_id: &str, item: &Value, agent: &Value) -> LocalFuture<()>;
    /// `sideCaller.sideCall(request)`: one side call of the supervisor's own, as the memory
    /// consolidator makes them (S10c) — the answer, or the failure, as a `SideCallResult`.
    fn side_call(&self, _request: super::side_call::SideCallRequest) -> LocalFuture<Value> {
        unwired("sideCall", "S10a")
    }
}

impl SideCalls for Unwired {
    fn select_memory(&self, _: Value) -> LocalFuture<Result<Value, String>> {
        unwired("memoryForTurn (memory_select)", "S10a")
    }
    fn abort_all(&self) {}
    fn extract_after_run(&self, _: &str, _: &Value, _: &Value) -> LocalFuture<()> {
        unwired("extractAfterRun", "S10a")
    }
}

/// S10b: the quiet chats' reviews, their held writes and the archival of agent skills. (A run's
/// own learning review on a fork of its thread is the spine's, `supervisor::review`.)
pub trait Reviews {
    /// `reviewQuietChat(item, threads, review)`: a quiet chat's review on a fork.
    fn review_quiet_chat(&self, input: Value) -> LocalFuture<Value>;
    /// `cancelCarriedOnChatReviews()`; nothing while no quiet chat is being reviewed.
    fn cancel_carried_on_chat_reviews(&self) {}
    /// `reviewQuietChats()`.
    fn review_quiet_chats(&self) {}
    /// `writeUnwrittenReviewNotes()`.
    fn write_unwritten_review_notes(&self) {}
    /// `slotsOfQuietChatReviews()`.
    fn slots_of_quiet_chat_reviews(&self) -> i64 {
        0
    }
    /// `archiveUnusedSkills(...)` after a run (EO-718), waited on as the run's completion waits.
    fn archive_after_run(&self, _project_id: &str) -> LocalFuture<()> {
        Box::pin(std::future::ready(()))
    }
    /// `noteChatTurnEnded()`: an `assist` run ended (EO-788).
    fn chat_turn_ended(&self) {}
}

impl Reviews for Unwired {
    fn review_quiet_chat(&self, _: Value) -> LocalFuture<Value> {
        unwired("reviewQuietChat", "S10b")
    }
}

/// S7: mentions, replies, reruns, resume, steering and reconcile.
pub trait Mentions {
    /// `executeRespond(pending)` / `executeRerun(pending, stepId)`.
    fn respond(&self, pending: Value) -> LocalFuture<()>;
    /// `executeInterpret(pending)`.
    fn interpret(&self, pending: Value) -> LocalFuture<()>;
    /// `resumeItem(itemId, { requestedBy })`.
    fn resume_item(&self, item_id: String, requested_by: Option<String>) -> LocalFuture<()>;
    /// `restartForcedRuns()`.
    fn restart_forced_runs(&self, intents: Value) -> LocalFuture<()>;
    /// `reconcileNow()`'s per-run half, for the runs a restart left `queued` or `running`.
    fn reconcile_stale(&self, stale: Value) -> LocalFuture<Value>;
    /// `steerRun(runId, message)`.
    fn steer_run(&self, run_id: String, message: Value) -> LocalFuture<Value>;
}

impl Mentions for Unwired {
    fn respond(&self, _: Value) -> LocalFuture<()> {
        unwired("executeRespond", "S7")
    }
    fn interpret(&self, _: Value) -> LocalFuture<()> {
        unwired("executeInterpret", "S7")
    }
    fn resume_item(&self, _: String, _: Option<String>) -> LocalFuture<()> {
        unwired("resumeItem", "S7")
    }
    fn restart_forced_runs(&self, _: Value) -> LocalFuture<()> {
        unwired("restartForcedRuns", "S7")
    }
    fn reconcile_stale(&self, _: Value) -> LocalFuture<Value> {
        unwired("reconcile", "S7")
    }
    fn steer_run(&self, _: String, _: Value) -> LocalFuture<Value> {
        unwired("steerRun", "S7")
    }
}

/// S8: steps EO runs itself (builtins and modules), mocked trial steps and watches.
pub trait Builtins {
    /// `runBuiltin(item, action, stepId, { stillEligible })`.
    fn run_builtin(&self, dispatch: Value) -> LocalFuture<()>;
    /// `runMockedStep(item, agent, action, stepId)`.
    fn run_mocked_step(&self, dispatch: Value) -> LocalFuture<()>;
    /// `currentWatchHold()`: `null` while no watch holds the board.
    fn watch_hold(&self) -> Value {
        Value::Null
    }
    /// The module host module steps run on, where this core has one: what a module's tests run
    /// on too (`moduleTests:run`, W8 C5).
    fn module_host(&self) -> Option<crate::core::jobs::module_host::ModuleHost> {
        None
    }
    /// The store and the backend a module run reads from (`moduleItemReader`), where this core
    /// has them: what the creation door's module checks read too (W8 LA-1).
    fn module_reads(
        &self,
    ) -> Option<(
        std::sync::Arc<crate::ported::store::Store>,
        std::sync::Arc<crate::ported::write::Writer>,
    )> {
        None
    }
}

impl Builtins for Unwired {
    fn run_builtin(&self, _: Value) -> LocalFuture<()> {
        unwired("runBuiltin", "S8")
    }
    fn run_mocked_step(&self, _: Value) -> LocalFuture<()> {
        unwired("runMockedStep", "S8")
    }
}

/// A future on the core's single thread that borrows what it was asked with.
pub type RecordFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// The local record's half of a device record's answer, which only the supervisor can give: its
/// pick runs the scheduler over the pack's answers for this tick.
pub type LocalOffer<'a> =
    &'a dyn Fn(Option<i64>, Value) -> crate::core::store::Outcome<Vec<(Value, Value)>>;
/// `local.renewClaims(deviceId, itemIds)` / `local.releaseLeasesOf(deviceId, stillHeld)`.
pub type LocalClaims<'a> = &'a dyn Fn(&str, &[String]) -> crate::core::store::Outcome<Value>;
/// `local.releaseLease(lease)`.
pub type LocalRelease<'a> = &'a dyn Fn(&Value) -> crate::core::store::Outcome<()>;

/// What a tick asks the record for (`OfferWorkInput`).
pub struct OfferInput {
    pub device_id: String,
    /// `null` from a process that is not a device.
    pub capacity: Option<i64>,
    /// The tick input, blocked runtimes' items held out.
    pub tick_input: Value,
    /// The runtimes this device cannot run (EO-796), carried to a record elsewhere.
    pub blocked_runtimes: Vec<String>,
}

/// S12: the device record (`record/deviceRecord.ts`): the record this desktop is talking to,
/// whichever one that is, asked per call — this process's own (the supervisor's `LocalRecord`,
/// handed in as the `local` halves) or the organisation's (`remoteRecord.ts`) — and the sync. The
/// defaults are a solo desktop's: everything local, nothing to sync.
pub trait DeviceRecord {
    /// `record.sync()`: what this device did handed over and what the record has taken; absent
    /// in solo mode.
    fn sync(&self) -> Option<LocalFuture<crate::core::store::Outcome<()>>> {
        None
    }
    /// `record.flush()` (EO-456): what this device queued handed over now, nothing else; absent
    /// in solo mode.
    fn flush(&self) -> Option<LocalFuture<crate::core::store::Outcome<()>>> {
        None
    }
    /// `onWatchWritten(watch)`: a watch on a step that keeps checking changed here (S8), queued
    /// for a record elsewhere; nothing in solo mode.
    fn watch_written(&self, _watch: &Value) {}
    /// `deviceId()`: which device this machine is on its record now (a sign-in changes it); none
    /// for the supervisor's own.
    fn device_id(&self) -> Option<String> {
        None
    }
    /// `sendMessage(input)` (EO-726, EO-727): a message about a project the organisation's record
    /// holds, sent there (to each admin) and answered as `MessageSendAnswer`; `None` where the
    /// message is this database's, which a solo desktop's always is.
    fn send_message(
        &self,
        _input: &Value,
    ) -> Option<LocalFuture<crate::core::store::Outcome<Value>>> {
        None
    }
    /// `offerWork(input)`: what the record leased this device, and what it still schedules for
    /// itself, each with its lease.
    fn offer_work<'a>(
        &'a self,
        input: OfferInput,
        local: LocalOffer<'a>,
    ) -> RecordFuture<'a, crate::core::store::Outcome<Vec<(Value, Value)>>> {
        Box::pin(async move { local(input.capacity, input.tick_input) })
    }
    /// `renewClaims(deviceId, itemIds)`: the claims still this device's, renewed with whichever
    /// record granted each.
    fn renew_claims<'a>(
        &'a self,
        device_id: &'a str,
        item_ids: &'a [String],
        local: LocalClaims<'a>,
    ) -> RecordFuture<'a, crate::core::store::Outcome<Value>> {
        Box::pin(async move { local(device_id, item_ids) })
    }
    /// `releaseLease(lease)`.
    fn release_lease<'a>(
        &'a self,
        lease: &'a Value,
        local: LocalRelease<'a>,
    ) -> RecordFuture<'a, crate::core::store::Outcome<()>> {
        Box::pin(async move { local(lease) })
    }
    /// `releaseLeasesOf(deviceId, stillHeld)`: everything this device left behind, on both sides.
    fn release_leases_of<'a>(
        &'a self,
        device_id: &'a str,
        still_held: &'a [String],
        local: LocalClaims<'a>,
    ) -> RecordFuture<'a, crate::core::store::Outcome<Value>> {
        Box::pin(async move { local(device_id, still_held) })
    }
}

impl DeviceRecord for Unwired {}

/// S6: the agent write bridge (`mcp/writeBridge.ts`), answered by `agent_writes::CoreWriteBridge`
/// on `core::mcp`'s listener.
pub trait WriteBridge {
    /// `agentWriteBridge.tokenFor(itemId)`: the address the `eo` server hands each write to, or
    /// `null` before the bridge is listening.
    fn address_for(&self, item_id: &str) -> LocalFuture<Value>;
    /// `agentWriteBridge.tokenFor(itemId, writes)`: a credential for those writes alone (EO-717),
    /// as a learning review's fork is handed one.
    fn address_for_writes(&self, item_id: &str, writes: &[&str]) -> LocalFuture<Value>;
}

impl WriteBridge for Unwired {
    fn address_for(&self, _: &str) -> LocalFuture<Value> {
        unwired("agentWriteBridge.tokenFor", "S6")
    }
    fn address_for_writes(&self, _: &str, _: &[&str]) -> LocalFuture<Value> {
        unwired("agentWriteBridge.tokenFor", "S6")
    }
}

/// S11: the assistant (prewarm, warmed providers, suggested replies, live drafts' wiring),
/// answered by `assistant::SupervisorAssistant`.
pub trait Assistant {
    /// `dropWarm(shouldDrop)`: nothing while nothing is warm.
    fn drop_warm(&self, _all: bool) {}
    /// `noteChatTurnEnded()`: S10b's quiet chats.
    fn chat_turn_ended(&self) {}
    /// `prewarmConversation(itemId, agentId)`: whether a warm backend was asked for.
    fn prewarm(&self, _item_id: String, _agent_id: String) -> LocalFuture<Result<bool, String>> {
        unwired("prewarmConversation", "S11")
    }
    /// `suggestedReplies.wrap(provider, item.id, run.id)`'s `start`/`resume`, with
    /// `suggestionSpendReported`: a run's turn is about to be opened. Answers the tag a turn that
    /// asks for a suggestion is noted under once it is open ([`Assistant::opened_turn`]).
    fn opening_turn(
        &self,
        _item: &Value,
        _agent: &Value,
        _run_id: &str,
        _turn: &mut crate::core::providers::client::TurnOptions,
    ) -> Option<super::suggested_replies::Asked> {
        None
    }
    /// The turn [`Assistant::opening_turn`] tagged, opened.
    fn opened_turn(
        &self,
        _turn: &crate::core::providers::client::HostTurn,
        _asked: super::suggested_replies::Asked,
    ) {
    }
    /// `reading.afterResult()`: the turn's `result` is in, and the rest of a turn that asked for a
    /// suggestion is read for it.
    fn after_result(&self, _turn: &crate::core::providers::client::HostTurn) {}
    /// Whether the turn was handed on to be read for its suggestion, so the run does not let go
    /// of it.
    fn handed_on(&self, _turn: &crate::core::providers::client::HostTurn) -> bool {
        false
    }
    /// `suggestedReplyMade(conversationId, runId)` (EO-895).
    fn suggested_reply_made(&self, _conversation_id: &str, _run_id: &str) -> bool {
        false
    }
    /// `dropSuggestedReply(conversationId)`.
    fn drop_suggested_reply(&self, _conversation_id: &str) {}
}

impl Assistant for Unwired {}

/// S9: the guards that end in a refusal or a hold — `refuseDispatch` with its placeholder run,
/// budgets, runtime and limit blocks, and the inactivity watchdog.
pub trait Guards {
    /// `refuseDispatch(item, agent, action, reason, initiationId, attempt, options?)`.
    fn refuse_dispatch(&self, refusal: Value);
    /// `checkBudgetGuard(itemId)`: the reason a run may not go on, or `None`.
    fn budget_stop(&self, _item_id: &str) -> Option<String> {
        None
    }
    /// `occurrenceOverBudget(db, itemId)` / `personDayOverspent`: `None` while nothing is over.
    fn over_budget(&self, _item: &Value, _agent: &Value) -> Option<Value> {
        None
    }
    /// `blockRuntime(signedOut, agent, item, cause)` / `endSignedOut`.
    fn signed_out(&self, signed_out: Value);
    /// `blockRuntimeForLimit(runtime, quota, agent, item)`.
    fn limit_reached(&self, limit: Value);
    /// `isRuntimeBlocked(runtime)`: no runtime is blocked until S9.
    fn runtime_blocked(&self, _runtime: &str) -> bool {
        false
    }
    /// `watchLiveRuns()`, every watchdog interval: the silences.
    fn watch_live_runs(&self) {}
    /// `pauseForBudget` / `parkForPersonBudget`: what a budget's refusal does before it parks the
    /// item (`over` as [`Guards::over_budget`] answered it).
    fn budget_refused(&self, _item: &Value, _over: &Value) {}
    /// `overPersonBudgetForItem` with `parkForPersonBudget`, as the record asks it before it
    /// offers an item: whether its owner's day is spent.
    fn over_person_budget(&self, _item_id: &str, _at: i64) -> crate::core::store::Outcome<bool> {
        Ok(false)
    }
    /// The preflight found the runtime signed in: a sign-in message left from before a restart,
    /// with no block standing, is resolved.
    fn signed_in_here(&self, _agent: &Value, _item: &Value) {}
    /// A run's plan usage reading (`planUsage.record(quota)`, EO-896).
    fn quota(&self, _event: &Value) {}
    /// `waitsForRuntime(agent, item)`: the runtime is blocked here, and the item told so once.
    fn waits_for_runtime(&self, _agent: &Value, _item: &Value) -> bool {
        false
    }
    /// `limitContinuation(item, agent, action, stepId, initiationId)` (EO-798): `{ continueThread:
    /// { from, threadId, message }, initiationId }`, or `None` for an ordinary dispatch.
    fn limit_continuation(
        &self,
        _item: &Value,
        _agent: &Value,
        _action: &str,
        _step_id: Option<&str>,
        _initiation_id: Option<&str>,
    ) -> Option<Value> {
        None
    }
    /// `settleRuntimeBlocks()` and `settleLimitBlocks()`, on each tick.
    fn settle_blocks(&self) {}
    /// `blockedRuntimeIds()`.
    fn blocked_runtimes(&self) -> Vec<String> {
        Vec::new()
    }
    /// `noteRuntimeHolds(held)`: each `{ item, runtime }` told once per block.
    fn note_runtime_holds(&self, _held: &[Value]) {}
    /// `start()`: the watchdog's first pass is measured from now.
    fn started(&self) {}
    /// `lastWakeAt`: the last wake the watchdog saw (EO-457), for `currentWatchHold` (S8).
    fn last_wake_at(&self) -> Option<i64> {
        None
    }
}

impl Guards for Unwired {
    fn over_person_budget(&self, _: &str, _: i64) -> crate::core::store::Outcome<bool> {
        unwired("overPersonBudgetForItem", "S9")
    }
    fn refuse_dispatch(&self, _: Value) {
        unwired("refuseDispatch", "S9")
    }
    fn signed_out(&self, _: Value) {
        unwired("endSignedOut", "S9")
    }
    fn limit_reached(&self, _: Value) {
        unwired("blockRuntimeForLimit", "S9")
    }
}

/// Every later slice's seam, as the supervisor is built with them.
#[derive(Clone)]
pub struct Seams {
    pub pack: Rc<dyn Pack>,
    pub side_calls: Rc<dyn SideCalls>,
    pub reviews: Rc<dyn Reviews>,
    pub mentions: Rc<dyn Mentions>,
    pub builtins: Rc<dyn Builtins>,
    pub record: Rc<dyn DeviceRecord>,
    pub write_bridge: Rc<dyn WriteBridge>,
    pub assistant: Rc<dyn Assistant>,
    pub guards: Rc<dyn Guards>,
}

impl Seams {
    /// Every seam unwired, the pack included.
    pub fn unwired() -> Self {
        let unwired = Rc::new(Unwired);
        Self {
            pack: unwired.clone(),
            side_calls: unwired.clone(),
            reviews: unwired.clone(),
            mentions: unwired.clone(),
            builtins: unwired.clone(),
            record: unwired.clone(),
            write_bridge: unwired.clone(),
            assistant: unwired.clone(),
            guards: unwired,
        }
    }

    /// The live core: the pack in the backend, everything else unwired. (The write bridge is the
    /// core's own, `agent_writes::CoreWriteBridge`, which `install` puts in its place.)
    pub fn with_pack(pack: Rc<dyn Pack>) -> Self {
        Self {
            pack,
            ..Self::unwired()
        }
    }
}
