//! `sideCalls/sideCall.ts` (EO-477): one short question to a model — the backend's small one, or
//! the system agent's for the purposes `SIDE_CALL_MODELS` says need judgement (EO-578) — and its
//! schema-shaped answer.
//!
//! What memory selection, extraction and consolidation ask, and nothing like a run: no item is
//! required, nothing appears on the board, no thread is kept, and the backend is given no tools,
//! servers, skills or repository — only an empty directory and the backend's lockdown. Each call
//! writes one `side_calls` row however it ended, and never throws.
//!
//! Concurrency (invariant 10): a call inside a run uses that run's slot and takes none; a call on
//! its own waits for a global slot ([`SideCallSlots`]) and holds it, unless pipeline work is
//! waiting for it (`giveWay`, EO-577). The backend's process runs in the provider host's process
//! tree, as a turn's does, so quitting EO ends it.
//!
//! Held to the TypeScript by `apps/shell/tests/ported/side_calls.rs` (`ported-side-calls.json`); the timers
//! (the deadline, the wind-down past an output cap, the grace a stopped call is read on for) by
//! this file's tests.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::{Map, Value, json};

use super::seams::LocalFuture;
use super::side_call_slots::{AbortController, AbortSignal, Release, SideCallSlots};
use super::usage_tally::UsageTally;
use crate::core::memory::answers::{AnswerSchema, issues_text};
use crate::core::providers::client::TurnOptions;
use crate::core::store::Outcome;
use crate::core::timers::Timers;

/// `SIDE_CALL_ABORT_GRACE_MS`: how long a stopped call's stream is read on for what it spent.
pub const SIDE_CALL_ABORT_GRACE_MS: u64 = 2_000;
/// `SIDE_CALL_WIND_DOWN_MS`: how long a call cut off at its cap may wind down.
pub const SIDE_CALL_WIND_DOWN_MS: u64 = 5_000;
/// `SIDE_CALL_GAVE_WAY`.
pub const SIDE_CALL_GAVE_WAY: &str =
    "Pipeline work was waiting for the global slot, so the call gave way to it and was not made.";

/// The sentences a backend says when it has no sign-in to run with.
static SIGNED_OUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)not (?:logged|signed) in|please run /?login|invalid (?:x-)?api[ -]?key|authentication[_ ]?(?:failed|error)|unauthori[sz]ed|\b401\b")
        .unwrap_or_else(|_| unreachable!("a fixed pattern"))
});
/// Claude's way of saying the answer never fitted the schema.
static STRUCTURED_OUTPUT_GAVE_UP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)structured_output").unwrap_or_else(|_| unreachable!("a fixed pattern"))
});
/// The sentences a backend says when it cannot run the model it was named.
static MODEL_UNAVAILABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)issue with the selected model|model[^.\n]{0,80}\b(?:not found|not_found|does not exist|doesn't exist|may not exist|is not supported|not supported|unsupported|not available|unavailable)\b|\b(?:unknown|invalid|unsupported) model\b|model_not_found|not_found_error[^\n]{0,80}\bmodel\b|catalogue does not name")
        .unwrap_or_else(|_| unreachable!("a fixed pattern"))
});

/// `SIDE_CALL_MODELS[purpose]`: `small`, `system_agent` or `agent`.
pub fn model_of(purpose: &str) -> &'static str {
    match purpose {
        "memory_consolidate" => "system_agent",
        "learning_review" | "prompt_suggestion" => "agent",
        _ => "small",
    }
}

/// `SideCallRequest<T>`.
#[derive(Clone)]
pub struct SideCallRequest {
    pub purpose: String,
    /// Which backend answers: the dispatched agent's, or the system agent's for consolidation.
    pub backend: String,
    pub schema: AnswerSchema,
    pub system: String,
    pub input: String,
    /// `SideCallModelChoice` (`{ model, reasoningEffort }`), for a purpose on the system agent's.
    pub model: Option<Value>,
    pub item_id: Option<String>,
    pub project_id: Option<String>,
    pub timeout_ms: u64,
    /// The run whose dispatch or settle this happens inside: its slot, its item and day.
    pub inside_run_id: Option<String>,
    pub signal: Option<AbortSignal>,
    pub max_output_tokens: Option<f64>,
    pub give_way: Option<Rc<dyn Fn() -> bool>>,
    pub on_slot_held: Option<Rc<dyn Fn(i64)>>,
}

impl SideCallRequest {
    /// A request with nothing optional set.
    pub fn new(
        purpose: &str,
        backend: &str,
        schema: AnswerSchema,
        system: &str,
        input: &str,
        timeout_ms: u64,
    ) -> Self {
        Self {
            purpose: purpose.to_owned(),
            backend: backend.to_owned(),
            schema,
            system: system.to_owned(),
            input: input.to_owned(),
            model: None,
            item_id: None,
            project_id: None,
            timeout_ms,
            inside_run_id: None,
            signal: None,
            max_output_tokens: None,
            give_way: None,
            on_slot_held: None,
        }
    }
}

/// One side call's stream: the backend's events, or what it threw.
pub trait SideCallStream {
    /// The next event; `None` once the stream is over.
    fn next(&self) -> LocalFuture<Option<Result<Value, String>>>;
    /// `iterator.return()`: let go of a stream not read to its end.
    fn finish(&self) -> LocalFuture<()>;
}

/// `AgentProvider.sideCall`: the adapter a backend's side calls run on.
pub trait SideCallProvider {
    fn side_call(&self, opts: TurnOptions) -> Rc<dyn SideCallStream>;
}

/// What `SideCallerOptions` asks of the runtime (`sideCallsFor`).
pub trait SideCallRuntime {
    /// The adapter, or `None` for a backend with no side calls of its own.
    fn provider(&self, backend: &str) -> Option<Rc<dyn SideCallProvider>>;
    /// The backend's small model; `None` leaves the backend's own default.
    fn small_model(&self, backend: &str, signal: AbortSignal) -> LocalFuture<Option<String>>;
    /// The model agents run on when they name none; `None` where there is no such seam.
    fn default_model(
        &self,
        backend: &str,
        signal: AbortSignal,
    ) -> Option<LocalFuture<Option<String>>>;
    /// Whether the backend has a sign-in to run with; `None` where it is not asked.
    fn signed_in(&self, backend: &str, signal: AbortSignal) -> Option<LocalFuture<bool>>;
    /// Why the sign-in cannot reach where side calls run (EO-509), or `None`.
    fn sign_in_unreachable(&self, backend: &str) -> Option<String>;
}

/// A reading of the database that may fail as the TypeScript's would throw.
pub type Read<T> = Rc<dyn Fn() -> Outcome<T>>;
/// A reading about one item, run or day.
pub type ReadOf<A, T> = Rc<dyn Fn(A) -> Outcome<T>>;
/// A reading about one item or run, by its id.
pub type ReadById<T> = Rc<dyn Fn(&str) -> Outcome<T>>;
/// An empty directory made for one call, and what removes it.
pub type WorkDirectory = Result<(String, Box<dyn FnOnce()>), String>;

/// The database and the rest of the process, as a call reads and writes them.
pub struct SideCallerOptions {
    pub runtime: Rc<dyn SideCallRuntime>,
    /// `{ perItemBudgetCents, dailyBudgetCents }`, read on every call.
    pub guards: Read<(Option<f64>, Option<f64>)>,
    /// `sumCostCentsSince(db, startOfDay(now))`.
    pub spent_today: ReadOf<i64, f64>,
    /// `sumCostCentsForItem(db, itemId)`.
    pub spent_on_item: ReadById<f64>,
    /// `getRun(db, runId)?.itemId`.
    pub run_item: ReadById<Option<String>>,
    /// `recordSideCall(db, row)`.
    pub record: Rc<dyn Fn(Value) -> LocalFuture<Result<(), String>>>,
    /// `planUsage.record(event)` (EO-896).
    pub quota: Rc<dyn Fn(&Value)>,
    pub slots: Option<SideCallSlots>,
    pub now: Rc<dyn Fn() -> i64>,
    pub timers: Arc<dyn Timers>,
    /// An empty directory made for the call, and its removal.
    pub work_directory: Rc<dyn Fn() -> WorkDirectory>,
    pub wind_down_ms: u64,
    pub abort_grace_ms: u64,
}

/// Why a call was stopped.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stopped {
    Timeout,
    OutputCap,
    Shutdown,
    Caller,
}

struct Stop {
    by: Cell<Option<Stopped>>,
    controller: AbortController,
}

impl Stop {
    fn stop(&self, why: Stopped) {
        if self.by.get().is_none() {
            self.by.set(Some(why));
        }
        self.controller.abort();
    }
}

/// `createSideCaller(options)`.
pub struct SideCaller {
    options: SideCallerOptions,
    live: RefCell<Vec<(u64, Rc<Stop>)>>,
    next: Cell<u64>,
    shutting_down: Cell<bool>,
}

/// What a call came to before its row: the answer, or a failure's reason and sentence.
type Ended = Result<Value, (&'static str, String)>;

/// Gives back what a call took, however it ended (the TypeScript's `finally`).
struct Cleanup {
    tasks: Vec<tokio::task::AbortHandle>,
    caller: Option<(AbortSignal, u64)>,
    release: Option<Release>,
    directory: Option<Box<dyn FnOnce()>>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
        if let Some((signal, listener)) = self.caller.take() {
            signal.remove(listener);
        }
        if let Some(release) = self.release.take() {
            release.release();
        }
        if let Some(remove) = self.directory.take() {
            remove();
        }
    }
}

/// The figures the row is written from, as the call goes.
struct Spent {
    usage: RefCell<UsageTally>,
    model: RefCell<Option<String>>,
    reported: RefCell<Option<String>>,
}

impl SideCaller {
    pub fn new(options: SideCallerOptions) -> Rc<Self> {
        Rc::new(Self {
            options,
            live: RefCell::new(Vec::new()),
            next: Cell::new(0),
            shutting_down: Cell::new(false),
        })
    }

    /// `abortAll()`: every call in flight stopped, waiting ones included — EO is shutting down.
    pub fn abort_all(&self) {
        self.shutting_down.set(true);
        let live: Vec<Rc<Stop>> = self
            .live
            .borrow()
            .iter()
            .map(|(_, stop)| Rc::clone(stop))
            .collect();
        for stop in live {
            stop.stop(Stopped::Shutdown);
        }
    }

    /// `inFlight()`.
    pub fn in_flight(&self) -> usize {
        self.live.borrow().len()
    }

    /// What the call may spend now (`budgetNow`): `Err` with why it may spend nothing.
    fn budget_now(&self, item_id: Option<&str>) -> Outcome<Result<Option<f64>, String>> {
        let (per_item, daily) = (self.options.guards)()?;
        let mut cents = None;
        if let Some(daily) = daily {
            let spent = (self.options.spent_today)((self.options.now)())?;
            if spent >= daily {
                return Ok(Err(format!(
                    "The daily budget of {}¢ is spent ({}¢ today), so the call was not made.",
                    number(daily),
                    number(spent)
                )));
            }
            cents = Some(daily - spent);
        }
        if let (Some(per_item), Some(item_id)) = (per_item, item_id) {
            let spent = (self.options.spent_on_item)(item_id)?;
            if spent >= per_item {
                return Ok(Err(format!(
                    "The item's budget of {}¢ is spent ({}¢ so far), so the call was not made.",
                    number(per_item),
                    number(spent)
                )));
            }
            let left = per_item - spent;
            cents = Some(cents.map_or(left, |cents: f64| cents.min(left)));
        }
        Ok(Ok(cents))
    }

    /// `sideCall(request)`: never throws; every ending writes its one row.
    pub async fn side_call(self: &Rc<Self>, request: SideCallRequest) -> Value {
        let started_at = (self.options.now)();
        let spent = Spent {
            usage: RefCell::new(UsageTally::new(None)),
            model: RefCell::new(None),
            reported: RefCell::new(None),
        };
        let item_id = RefCell::new(request.item_id.clone());
        let slot_at: Cell<Option<i64>> = Cell::new(None);
        let mut cleanup = Cleanup {
            tasks: Vec::new(),
            caller: None,
            release: None,
            directory: None,
        };
        let ended = self
            .attempt(&request, &spent, &item_id, &slot_at, &mut cleanup)
            .await;
        let result = match ended {
            Ok(value) => json!({ "ok": true, "value": value }),
            Err((reason, message)) => json!({ "ok": false, "reason": reason, "message": message }),
        };
        let item_id = item_id.borrow().clone();
        self.finish(&request, &spent, item_id.as_deref(), started_at, &result)
            .await;
        // The TypeScript's `finally`, after the row: the timers, the caller's listener, the call
        // out of the live set, the slot given back and how long it was held told, the directory.
        drop(cleanup);
        if let Some(at) = slot_at.get()
            && let Some(told) = &request.on_slot_held
        {
            told(((self.options.now)() - at).max(0));
        }
        result
    }

    /// The one row (`recordSideCall`), never allowed to turn an answer into a throw.
    async fn finish(
        &self,
        request: &SideCallRequest,
        spent: &Spent,
        item_id: Option<&str>,
        started_at: i64,
        result: &Value,
    ) {
        let (totals, cost_microcents) = {
            let usage = spent.usage.borrow();
            (usage.totals(), usage.cost_microcents())
        };
        let model = spent
            .reported
            .borrow()
            .clone()
            .or_else(|| spent.model.borrow().clone());
        let ok = result["ok"] == json!(true);
        let row = json!({
            "purpose": request.purpose,
            "projectId": request.project_id,
            "itemId": item_id,
            "runId": request.inside_run_id,
            "backend": request.backend,
            "model": model,
            "totals": {
                "tokensIn": js(totals.tokens_in),
                "tokensOut": js(totals.tokens_out),
                "cacheReadTokens": totals.cache_read_tokens.map_or(Value::Null, js),
                "cacheWriteTokens": totals.cache_write_tokens.map_or(Value::Null, js),
            },
            "fork": null,
            "costMicrocents": js(cost_microcents),
            "startedAt": started_at,
            "durationMs": ((self.options.now)() - started_at).max(0),
            "outcome": if ok { "succeeded" } else { "failed" },
            "reason": if ok { Value::Null } else { result["reason"].clone() },
        });
        if let Err(error) = (self.options.record)(row).await {
            eprintln!(
                "[eo] a {} side call could not be recorded: {error}",
                request.purpose
            );
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one call, from its first line to its answer, as the TypeScript's"
    )]
    async fn attempt(
        self: &Rc<Self>,
        request: &SideCallRequest,
        spent: &Spent,
        item_id: &RefCell<Option<String>>,
        slot_at: &Cell<Option<i64>>,
        cleanup: &mut Cleanup,
    ) -> Ended {
        let fail = |reason: &'static str, message: String| -> Ended { Err((reason, message)) };
        if self.shutting_down.get() {
            return fail(
                "error",
                "EO is shutting down, so the call was not made.".into(),
            );
        }
        if model_of(&request.purpose) == "agent" {
            return fail(
                "error",
                format!(
                    "A {} is a turn on the run's own agent, not a side call, so the call was not made.",
                    request.purpose
                ),
            );
        }

        let stop = Rc::new(Stop {
            by: Cell::new(None),
            controller: AbortController::new(),
        });
        let stop_id = self.next.get() + 1;
        self.next.set(stop_id);
        self.live.borrow_mut().push((stop_id, Rc::clone(&stop)));
        struct Live(Rc<SideCaller>, u64);
        impl Drop for Live {
            fn drop(&mut self) {
                self.0.live.borrow_mut().retain(|(id, _)| *id != self.1);
            }
        }
        let _live = Live(Rc::clone(self), stop_id);
        {
            let stop = Rc::clone(&stop);
            let timers = Arc::clone(&self.options.timers);
            let timeout = request.timeout_ms;
            let timer = tokio::task::spawn_local(async move {
                timers.sleep(timeout).await;
                stop.stop(Stopped::Timeout);
            });
            cleanup.tasks.push(timer.abort_handle());
        }
        if let Some(signal) = &request.signal {
            if signal.aborted() {
                stop.stop(Stopped::Caller);
            } else {
                let stop = Rc::clone(&stop);
                let listener = signal.on_abort(move || stop.stop(Stopped::Caller));
                cleanup.caller = Some((signal.clone(), listener));
            }
        }
        let signal = stop.controller.signal();
        let stopped = |stop: &Stop| -> Ended {
            match stop.by.get() {
                Some(Stopped::Timeout) => Err((
                    "timeout",
                    format!(
                        "The call took longer than its {} ms and was stopped.",
                        request.timeout_ms
                    ),
                )),
                Some(Stopped::Shutdown) => Err((
                    "error",
                    "EO shut down while the call was in flight, so it was stopped.".into(),
                )),
                _ => Err(("error", "The call was cancelled by its caller.".into())),
            }
        };
        let cut_off_at_cap = || -> Ended {
            Err((
                "timeout",
                format!(
                    "The answer ran past its cap of {} output tokens and was cut off.",
                    number(request.max_output_tokens.unwrap_or(0.0))
                ),
            ))
        };
        let thrown = |error: crate::core::store::Thrown| -> Ended {
            if signal.aborted() {
                stopped(&stop)
            } else {
                Err(("error", error.0))
            }
        };

        if item_id.borrow().is_none()
            && let Some(run_id) = &request.inside_run_id
        {
            match (self.options.run_item)(run_id) {
                Ok(found) => *item_id.borrow_mut() = found,
                Err(error) => return thrown(error),
            }
        }

        // The budgets first, before anything is spawned or waited for.
        match self.budget_now(item_id.borrow().as_deref()) {
            Ok(Err(refused)) => return fail("budget", refused),
            Ok(Ok(_)) => {}
            Err(error) => return thrown(error),
        }

        let Some(provider) = self.options.runtime.provider(&request.backend) else {
            return fail(
                "error",
                format!("The \"{}\" backend makes no side calls.", request.backend),
            );
        };

        if let Some(unreachable) = self.options.runtime.sign_in_unreachable(&request.backend) {
            return fail("sign_in_unreachable", unreachable);
        }

        if let Some(asked) = self
            .options
            .runtime
            .signed_in(&request.backend, signal.clone())
        {
            match abortable(&signal, asked).await {
                None => return stopped(&stop),
                Some(false) => {
                    return fail(
                        "signed_out",
                        format!(
                            "The {} backend is not signed in, so the call was not made. Sign it in from Agents → Runtimes.",
                            request.backend
                        ),
                    );
                }
                Some(true) => {}
            }
        }

        // Which model: the small one, with no effort, or the system agent's with its effort.
        let mut reasoning_effort: Option<String> = None;
        if model_of(&request.purpose) == "system_agent" {
            let Some(choice) = &request.model else {
                return fail(
                    "error",
                    format!(
                        "A {} call runs on the system agent's model, and none was given, so the call was not made.",
                        request.purpose
                    ),
                );
            };
            reasoning_effort = choice["reasoningEffort"].as_str().map(str::to_owned);
            if let Some(named) = choice["model"].as_str() {
                *spent.model.borrow_mut() = Some(named.to_owned());
            } else if let Some(asked) = self
                .options
                .runtime
                .default_model(&request.backend, signal.clone())
            {
                match abortable(&signal, asked).await {
                    None => return stopped(&stop),
                    Some(fallback) => *spent.model.borrow_mut() = fallback,
                }
            }
        } else {
            let asked = self
                .options
                .runtime
                .small_model(&request.backend, signal.clone());
            match abortable(&signal, asked).await {
                None => return stopped(&stop),
                Some(chosen) => *spent.model.borrow_mut() = chosen,
            }
        }

        // A call on its own waits for a global slot and holds it; one inside a run is already in
        // that run's (invariant 10).
        if request.inside_run_id.is_none() {
            if request.give_way.as_ref().is_some_and(|give_way| give_way()) {
                return fail("error", SIDE_CALL_GAVE_WAY.into());
            }
            if let Some(slots) = &self.options.slots {
                match slots.acquire(&signal).await {
                    None => return stopped(&stop),
                    Some(release) => cleanup.release = Some(release),
                }
            }
            slot_at.set(Some((self.options.now)()));
        }

        // And the budgets again, now the call is about to be made.
        let budget = match self.budget_now(item_id.borrow().as_deref()) {
            Ok(Err(refused)) => return fail("budget", refused),
            Ok(Ok(cents)) => cents,
            Err(error) => return thrown(error),
        };

        let directory = match (self.options.work_directory)() {
            Ok((path, remove)) => {
                cleanup.directory = Some(remove);
                path
            }
            Err(error) => {
                return if signal.aborted() {
                    stopped(&stop)
                } else {
                    fail("error", error)
                };
            }
        };
        let wind_down = AbortController::new();
        let capped = Rc::new(Cell::new(false));
        let cap = request.max_output_tokens;
        let mut data = Map::new();
        data.insert("model".into(), json!(*spent.model.borrow()));
        if let Some(effort) = &reasoning_effort {
            data.insert("reasoningEffort".into(), json!(effort));
        }
        data.insert("system".into(), json!(request.system));
        data.insert("input".into(), json!(request.input));
        data.insert("outputSchema".into(), request.schema.json.clone());
        data.insert("cwd".into(), json!(directory));
        if let Some(cents) = budget {
            data.insert("budgetCents".into(), js(cents));
        }
        let opts = TurnOptions {
            data,
            signal: Some(signal.clone()),
            wind_down: cap.map(|_| wind_down.signal()),
            ..TurnOptions::default()
        };
        let stream = provider.side_call(opts);

        let mut written: f64 = 0.0;
        let mut answer: Option<Value> = None;
        let mut failure: Option<(String, bool)> = None;
        let mut refused = false;
        let past_cap = |written: f64, spent: &Spent| -> bool {
            cap.is_some_and(|cap| written.max(spent.usage.borrow().totals().tokens_out) > cap)
        };
        let mut aborted_by_stop = false;
        loop {
            let next = {
                let next = stream.next();
                let aborted = signal.aborted_future();
                tokio::select! {
                    biased;
                    () = aborted => None,
                    next = next => Some(next),
                }
            };
            let event = match next {
                None => {
                    aborted_by_stop = true;
                    break;
                }
                Some(None) => break,
                Some(Some(Err(error))) => {
                    if capped.get() {
                        return cut_off_at_cap();
                    }
                    if signal.aborted() {
                        return stopped(&stop);
                    }
                    if failure.is_none() {
                        failure = Some((error, false));
                    }
                    break;
                }
                Some(Some(Ok(event))) => event,
            };
            self.take_spend(&event, spent);
            if signal.aborted() {
                continue;
            }
            if capped.get() {
                continue;
            }
            if event["type"] == "output_delta" {
                written += event["text"].as_str().map_or(0, str::len) as f64;
            }
            if past_cap(written, spent) {
                capped.set(true);
                wind_down.abort();
                let stop = Rc::clone(&stop);
                let timers = Arc::clone(&self.options.timers);
                let wind_down_ms = self.options.wind_down_ms;
                let timer = tokio::task::spawn_local(async move {
                    timers.sleep(wind_down_ms).await;
                    stop.stop(Stopped::OutputCap);
                });
                cleanup.tasks.push(timer.abort_handle());
                continue;
            }
            match event["type"].as_str() {
                Some("quota") if event["status"] == "rejected" => refused = true,
                Some("result") if answer.is_none() => answer = Some(event["data"].clone()),
                Some("error") if event["fatal"] != json!(false) && failure.is_none() => {
                    failure = Some((
                        event["message"].as_str().unwrap_or_default().to_owned(),
                        event["budget"] == json!(true),
                    ));
                }
                _ => {}
            }
        }
        if aborted_by_stop {
            // Stopped: what it spent is read on until the stream ends or the grace is up, from
            // the stop and not from each event (`untilAborted`).
            let late = self.options.timers.sleep(self.options.abort_grace_ms);
            tokio::pin!(late);
            loop {
                let next = stream.next();
                tokio::select! {
                    biased;
                    () = &mut late => {
                        let stream = Rc::clone(&stream);
                        tokio::task::spawn_local(async move { stream.finish().await });
                        break;
                    }
                    next = next => match next {
                        Some(Ok(event)) if event["type"] == "usage" => self.take_spend(&event, spent),
                        Some(Ok(_)) => {}
                        Some(Err(_)) | None => break,
                    },
                }
            }
        }
        if capped.get() {
            return cut_off_at_cap();
        }
        if signal.aborted() {
            return stopped(&stop);
        }

        if let (Some(answer), None) = (&answer, &failure) {
            return match (request.schema.parse)(answer) {
                Ok(value) => Ok(value),
                Err(issues) => {
                    if let Some(text) = answer.as_str()
                        && SIGNED_OUT.is_match(text)
                    {
                        return fail(
                            "signed_out",
                            format!("The {} backend said: {text}", request.backend),
                        );
                    }
                    fail(
                        "schema",
                        format!(
                            "The answer did not match the shape asked for: {}",
                            issues_text(&issues)
                        ),
                    )
                }
            };
        }
        if let Some((message, budget)) = failure {
            if budget {
                return fail(
                    "budget",
                    "The call was stopped at what the budget had left.".into(),
                );
            }
            if refused {
                return fail(
                    "quota",
                    format!(
                        "The {} backend's plan refused the call: {message}",
                        request.backend
                    ),
                );
            }
            if SIGNED_OUT.is_match(&message) {
                return fail(
                    "signed_out",
                    format!(
                        "The {} backend is not signed in: {message}",
                        request.backend
                    ),
                );
            }
            if STRUCTURED_OUTPUT_GAVE_UP.is_match(&message) {
                return fail(
                    "schema",
                    format!("The backend could not answer in the shape asked for: {message}"),
                );
            }
            if MODEL_UNAVAILABLE.is_match(&message) {
                let named = spent
                    .reported
                    .borrow()
                    .clone()
                    .or_else(|| spent.model.borrow().clone());
                let named = named.map_or_else(
                    || "it chose by default".to_owned(),
                    |named| format!("\"{named}\""),
                );
                return fail(
                    "error",
                    format!(
                        "The {} backend cannot run the model {named}: {message}",
                        request.backend
                    ),
                );
            }
            return fail("error", message);
        }
        if refused {
            return fail(
                "quota",
                format!("The {} backend's plan refused the call.", request.backend),
            );
        }
        fail(
            "error",
            "The backend ended the call without an answer.".into(),
        )
    }

    /// What an event says the call spent, whatever became of it: its usage and the model that
    /// answered, and a plan reading, which is the account's (EO-896).
    fn take_spend(&self, event: &Value, spent: &Spent) {
        match event["type"].as_str() {
            Some("usage") => {
                spent.usage.borrow_mut().record(event);
                if let Some(model) = event["model"].as_str().filter(|model| !model.is_empty()) {
                    *spent.reported.borrow_mut() = Some(model.to_owned());
                }
            }
            Some("thread_started") => {
                if let Some(model) = event["model"].as_str().filter(|model| !model.is_empty())
                    && spent.reported.borrow().is_none()
                {
                    *spent.reported.borrow_mut() = Some(model.to_owned());
                }
            }
            Some("quota") => (self.options.quota)(event),
            _ => {}
        }
    }
}

/// `abortable(signal, work)`: the work, or `None` when the signal aborts first.
async fn abortable<T>(signal: &AbortSignal, work: LocalFuture<T>) -> Option<T> {
    if signal.aborted() {
        return None;
    }
    let aborted = signal.aborted_future();
    tokio::select! {
        biased;
        () = aborted => None,
        value = work => Some(value),
    }
}

/// A number as JavaScript hands it over.
fn js(value: f64) -> Value {
    crate::ported::js::number(value)
}

/// A number as JavaScript writes it in a sentence.
fn number(value: f64) -> String {
    eo_js::number_to_string(value)
}

/// `emptyDirectory()`: `mkdtemp(tmpdir()/eo-side-call-XXXXXX)`, removed after.
pub fn empty_directory() -> WorkDirectory {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let base = std::env::temp_dir();
    for _ in 0..16 {
        let mut seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos() as u64)
            ^ (u64::from(std::process::id()) << 32)
            ^ NEXT.fetch_add(0x9e37_79b9, Ordering::Relaxed);
        let suffix: String = (0..6)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                LETTERS[(seed >> 33) as usize % LETTERS.len()] as char
            })
            .collect();
        let path = base.join(format!("eo-side-call-{suffix}"));
        match std::fs::create_dir(&path) {
            Ok(()) => {
                let text = path.to_string_lossy().into_owned();
                return Ok((
                    text,
                    Box::new(move || {
                        if let Err(error) = std::fs::remove_dir_all(&path)
                            && error.kind() != std::io::ErrorKind::NotFound
                        {
                            eprintln!("[eo] could not remove a side call's directory: {error}");
                        }
                    }),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("could not make a side call's directory".into())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use serde_json::{Value, json};
    use tokio::sync::mpsc;

    use super::*;
    use crate::core::memory::answers;
    use crate::core::timers::TokioTimers;

    /// A stream the test feeds, one event at a time; ended when the sender is dropped.
    struct Fed {
        events: Rc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>>,
        finished: Rc<RefCell<bool>>,
    }

    impl SideCallStream for Fed {
        fn next(&self) -> LocalFuture<Option<Result<Value, String>>> {
            let events = Rc::clone(&self.events);
            Box::pin(async move {
                let mut events = events.lock().await;
                events.recv().await.map(Ok)
            })
        }
        fn finish(&self) -> LocalFuture<()> {
            *self.finished.borrow_mut() = true;
            Box::pin(std::future::ready(()))
        }
    }

    struct Fake {
        stream: RefCell<Option<Rc<Fed>>>,
        wound_down: Rc<RefCell<Option<AbortSignal>>>,
    }

    impl SideCallProvider for Fake {
        fn side_call(&self, opts: TurnOptions) -> Rc<dyn SideCallStream> {
            *self.wound_down.borrow_mut() = opts.wind_down.clone();
            self.stream.borrow_mut().take().expect("one call")
        }
    }

    struct Runtime(Rc<Fake>);

    impl SideCallRuntime for Runtime {
        fn provider(&self, _: &str) -> Option<Rc<dyn SideCallProvider>> {
            Some(Rc::clone(&self.0) as Rc<dyn SideCallProvider>)
        }
        fn small_model(&self, _: &str, _: AbortSignal) -> LocalFuture<Option<String>> {
            Box::pin(std::future::ready(None))
        }
        fn default_model(&self, _: &str, _: AbortSignal) -> Option<LocalFuture<Option<String>>> {
            None
        }
        fn signed_in(&self, _: &str, _: AbortSignal) -> Option<LocalFuture<bool>> {
            None
        }
        fn sign_in_unreachable(&self, _: &str) -> Option<String> {
            None
        }
    }

    struct Harness {
        caller: Rc<SideCaller>,
        send: mpsc::UnboundedSender<Value>,
        finished: Rc<RefCell<bool>>,
        rows: Rc<RefCell<Vec<Value>>>,
        wound_down: Rc<RefCell<Option<AbortSignal>>>,
    }

    fn harness() -> Harness {
        let (send, receive) = mpsc::unbounded_channel();
        let finished = Rc::new(RefCell::new(false));
        let wound_down = Rc::new(RefCell::new(None));
        let fake = Rc::new(Fake {
            stream: RefCell::new(Some(Rc::new(Fed {
                events: Rc::new(tokio::sync::Mutex::new(receive)),
                finished: Rc::clone(&finished),
            }))),
            wound_down: Rc::clone(&wound_down),
        });
        let rows = Rc::new(RefCell::new(Vec::new()));
        let recorded = Rc::clone(&rows);
        let caller = SideCaller::new(SideCallerOptions {
            runtime: Rc::new(Runtime(fake)),
            guards: Rc::new(|| Ok((None, None))),
            spent_today: Rc::new(|_| Ok(0.0)),
            spent_on_item: Rc::new(|_| Ok(0.0)),
            run_item: Rc::new(|_| Ok(None)),
            record: Rc::new(move |row| {
                recorded.borrow_mut().push(row);
                Box::pin(std::future::ready(Ok(())))
            }),
            quota: Rc::new(|_| {}),
            slots: None,
            now: Rc::new(|| 1_000),
            timers: Arc::new(TokioTimers),
            work_directory: Rc::new(|| {
                Ok(("/nowhere".to_owned(), Box::new(|| {}) as Box<dyn FnOnce()>))
            }),
            wind_down_ms: SIDE_CALL_WIND_DOWN_MS,
            abort_grace_ms: SIDE_CALL_ABORT_GRACE_MS,
        });
        Harness {
            caller,
            send,
            finished,
            rows,
            wound_down,
        }
    }

    fn request(timeout_ms: u64) -> SideCallRequest {
        let mut request = SideCallRequest::new(
            "memory_extract",
            "claude",
            answers::extraction(),
            "system",
            "input",
            timeout_ms,
        );
        request.inside_run_id = Some("run-1".into());
        request
    }

    fn run<F: std::future::Future>(work: F) -> F::Output {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .expect("runtime");
        tokio::task::LocalSet::new().block_on(&runtime, work)
    }

    #[test]
    fn a_call_past_its_deadline_is_stopped_and_its_late_spend_still_counted() {
        run(async {
            let harness = harness();
            let call = tokio::task::spawn_local({
                let caller = Rc::clone(&harness.caller);
                async move { caller.side_call(request(100)).await }
            });
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            // Read on through the grace: a usage the backend reports as it stops is counted.
            harness
                .send
                .send(json!({ "type": "usage", "scope": "turn", "tokensIn": 7, "tokensOut": 3 }))
                .ok();
            let result = call.await.expect("the call");
            assert_eq!(result["reason"], "timeout");
            assert_eq!(
                result["message"],
                "The call took longer than its 100 ms and was stopped."
            );
            let rows = harness.rows.borrow();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["totals"]["tokensIn"], json!(7));
            assert_eq!(rows[0]["outcome"], "failed");
            // The grace ran out with the stream still open: it was let go of.
            assert!(*harness.finished.borrow());
        });
    }

    #[test]
    fn a_call_at_shutdown_is_stopped_and_none_is_made_after() {
        run(async {
            let harness = harness();
            let call = tokio::task::spawn_local({
                let caller = Rc::clone(&harness.caller);
                async move { caller.side_call(request(60_000)).await }
            });
            tokio::task::yield_now().await;
            assert_eq!(harness.caller.in_flight(), 1);
            harness.caller.abort_all();
            drop(harness.send);
            let result = call.await.expect("the call");
            assert_eq!(
                result["message"],
                "EO shut down while the call was in flight, so it was stopped."
            );
            assert_eq!(harness.caller.in_flight(), 0);
            let after = harness.caller.side_call(request(60_000)).await;
            assert_eq!(
                after["message"],
                "EO is shutting down, so the call was not made."
            );
            assert_eq!(harness.rows.borrow().len(), 2);
        });
    }

    #[test]
    fn a_call_its_caller_stops_says_so() {
        run(async {
            let harness = harness();
            let stop = AbortController::new();
            let mut asked = request(60_000);
            asked.signal = Some(stop.signal());
            let call = tokio::task::spawn_local({
                let caller = Rc::clone(&harness.caller);
                async move { caller.side_call(asked).await }
            });
            tokio::task::yield_now().await;
            stop.abort();
            drop(harness.send);
            let result = call.await.expect("the call");
            assert_eq!(result["message"], "The call was cancelled by its caller.");
        });
    }

    #[test]
    fn an_answer_past_its_cap_is_wound_down_then_stopped() {
        run(async {
            let harness = harness();
            let mut asked = request(60_000);
            asked.max_output_tokens = Some(4.0);
            let call = tokio::task::spawn_local({
                let caller = Rc::clone(&harness.caller);
                async move { caller.side_call(asked).await }
            });
            harness
                .send
                .send(json!({ "type": "output_delta", "stream": "text", "text": "far too long" }))
                .ok();
            tokio::task::yield_now().await;
            tokio::task::yield_now().await;
            let wound = harness
                .wound_down
                .borrow()
                .clone()
                .expect("a wind-down signal");
            assert!(wound.aborted(), "asked to wind down at the cap");
            // It never ends on its own: stopped once the wind-down is up.
            tokio::time::sleep(std::time::Duration::from_millis(SIDE_CALL_WIND_DOWN_MS + 1)).await;
            harness
                .send
                .send(json!({ "type": "usage", "scope": "turn", "tokensIn": 9, "tokensOut": 40 }))
                .ok();
            let result = call.await.expect("the call");
            assert_eq!(
                result["message"],
                "The answer ran past its cap of 4 output tokens and was cut off."
            );
            assert_eq!(harness.rows.borrow()[0]["totals"]["tokensOut"], json!(40));
        });
    }
}
