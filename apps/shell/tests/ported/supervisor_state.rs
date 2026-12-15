//! W7d's supervisor state and timer helpers (rust/eo-core/src/core/supervisor, rust/W7D.md S2) against what the
//! TypeScript does, recorded by `apps/desktop/src/main/shell/ported.supervisorState.test.ts`.
//!
//! A **script** drives one of the in-memory objects step by step on the core's virtual time
//! ([`VirtualTime`]), inside a `LocalSet` as the core runs: `advance(ms)` moves the time timer by
//! timer, firing each one due and letting what it woke run before looking for the next, as
//! Vitest's `advanceTimersByTime` does. After every step the woken tasks are let run, and what the
//! object said while the step ran (runs, pushes, deltas, grants, suggestions) must be what the
//! TypeScript's said, in the same order, and each step must return what it returned.
//!
//! A **case** loads rows into a migrated database and a directory tree under a fresh root, then
//! calls one function after another as `tests/ported/trials.rs` does: each must return or throw
//! what the TypeScript did, ask the same questions of what is not ported yet, announce and push
//! the same, and leave the same tree; the rows it writes must be the TypeScript's at the end.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use eo_shell::core::store::{Fired, Outcome, Thrown};
use eo_shell::core::supervisor::builtins::{BuiltinContext, ReleaseRequest, WorkspaceKind};
use eo_shell::core::supervisor::change_announcers::ChangeAnnouncers;
use eo_shell::core::supervisor::coalesce::{CoalesceLatestPerKey, CoalescePerKey};
use eo_shell::core::supervisor::folder_kind::FolderKind;
use eo_shell::core::supervisor::item_lock::{ItemHold, ItemLock, ItemLockOutcome};
use eo_shell::core::supervisor::live_drafts::LiveDrafts;
use eo_shell::core::supervisor::none_kind::NoneKind;
use eo_shell::core::supervisor::plan_usage_store::PlanUsageStore;
use eo_shell::core::supervisor::scratch_kind::ScratchKind;
use eo_shell::core::supervisor::side_call_slots::{
    AbortController, AbortSignal, Release, SideCallSlots, SideCallSlotsOptions,
};
use eo_shell::core::supervisor::suggested_replies::{
    Asked, LocalFuture, Reading, SuggestedReplies, TurnStream,
};
use eo_shell::core::supervisor::test_workspace_kinds::{
    FakeVerifier, FakeWorkspaceKindOptions, fake_workspace_kind, installed_kinds, kinds_preparing,
    prepared_in, preparing_at,
};
use eo_shell::core::supervisor::usage_tally::{
    ThreadRunUsage, ThreadUsage, UsageTally, session_total_before,
};
use eo_shell::core::supervisor::{
    core_builtins, item_lock, runtime_blocks, watches, watches::ChecksInFlight,
};
use eo_shell::core::unported::{Deps, Table, is_undefined};
use eo_shell::core::{Clock, ManualClock, Timers, VirtualTime};
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;

use super::common;
use super::memory::{answered, minted, questions, store_for, strings};

const NOW: i64 = 1_750_000_000_000;

fn arg(args: &[Value], index: usize) -> &Value {
    args.get(index).unwrap_or(&Value::Null)
}

fn text(args: &[Value], index: usize) -> String {
    match arg(args, index) {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn number(args: &[Value], index: usize) -> f64 {
    arg(args, index).as_f64().unwrap_or(f64::NAN)
}

fn undefined() -> Value {
    eo_js::undefined_value()
}

fn optional(found: Option<Value>) -> Value {
    found.unwrap_or_else(undefined)
}

/// A `Set` as the recording writes one, as strings.
fn set_strings(value: &Value) -> Vec<String> {
    value
        .get("$set")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|each| each.as_str().map(str::to_owned))
        .collect()
}

/// Lets every task the step woke run, as flushing microtasks does.
async fn settle() {
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
}

/// `vi.advanceTimersByTimeAsync(ms)`: every timer due by then, in order, each one's work done
/// before the next is looked for.
async fn advance(time: &VirtualTime, ms: i64) {
    let target = time.now_ms() + ms;
    while let Some(due) = time.next_due() {
        if due > target {
            break;
        }
        time.advance_to(due);
        time.fire_due();
        settle().await;
    }
    time.advance_to(target);
    settle().await;
}

type Events = Rc<RefCell<Vec<Value>>>;

fn push(events: &Events, event: Value) {
    events.borrow_mut().push(event);
}

// ── The objects a script drives ─────────────────────────────────────

/// A turn's stream the script controls (the recorder's `FakeStream`).
#[derive(Default)]
struct FakeState {
    queue: VecDeque<Option<Result<Value, String>>>,
    waiting: Option<oneshot::Sender<Option<Result<Value, String>>>>,
    finished: bool,
}

#[derive(Clone, Default)]
struct FakeStream(Rc<RefCell<FakeState>>);

impl FakeStream {
    fn push(&self, entry: Option<Result<Value, String>>) {
        let waiting = self.0.borrow_mut().waiting.take();
        match waiting {
            Some(waiting) => {
                let _ = waiting.send(entry);
            }
            None => self.0.borrow_mut().queue.push_back(entry),
        }
    }
}

impl TurnStream for FakeStream {
    fn next(&mut self) -> LocalFuture<Option<Result<Value, String>>> {
        let mut state = self.0.borrow_mut();
        if state.finished {
            return Box::pin(async { None });
        }
        if let Some(entry) = state.queue.pop_front() {
            return Box::pin(async move { entry });
        }
        let (tell, told) = oneshot::channel();
        state.waiting = Some(tell);
        Box::pin(async move { told.await.unwrap_or(None) })
    }

    fn finish(&mut self) -> LocalFuture<()> {
        let waiting = {
            let mut state = self.0.borrow_mut();
            state.finished = true;
            state.waiting.take()
        };
        if let Some(waiting) = waiting {
            let _ = waiting.send(None);
        }
        Box::pin(async {})
    }
}

struct Turn {
    stream: FakeStream,
    signal: Option<AbortSignal>,
    asked: Option<Asked>,
}

enum Object {
    UsageTally(Box<UsageTally>),
    PlanUsage {
        store: PlanUsageStore,
        clock: Arc<ManualClock>,
        listener: Cell<u64>,
    },
    ItemLock {
        lock: ItemLock,
        holds: RefCell<Vec<ItemHold>>,
    },
    Coalesce(CoalescePerKey),
    CoalesceLatest(CoalesceLatestPerKey<Value>),
    ChangeAnnouncers(ChangeAnnouncers),
    LiveDrafts {
        drafts: LiveDrafts,
        listener: Rc<dyn Fn(Value)>,
    },
    SideCallSlots {
        slots: SideCallSlots,
        limit: Rc<Cell<f64>>,
        busy: Rc<Cell<f64>>,
        controllers: RefCell<HashMap<String, AbortController>>,
        granted: Rc<RefCell<HashMap<u64, Release>>>,
        acquisitions: Cell<u64>,
    },
    SuggestedReplies {
        replies: SuggestedReplies,
        signals: RefCell<HashMap<String, AbortController>>,
        turns: RefCell<Vec<Turn>>,
        readings: RefCell<HashMap<usize, Reading>>,
    },
}

fn make(object: &str, options: &Value, time: &Arc<VirtualTime>, events: &Events) -> Object {
    let timers: Arc<dyn Timers> = Arc::clone(time) as Arc<dyn Timers>;
    let window = |key: &str| options.get(key).and_then(Value::as_u64);
    match object {
        "usageTally" => Object::UsageTally(Box::new(UsageTally::new(
            options
                .get("earlierOnThread")
                .filter(|earlier| earlier.is_object())
                .map(ThreadUsage::of),
        ))),
        "planUsage" => {
            let clock = Arc::new(ManualClock::new(NOW));
            let store = PlanUsageStore::new(Arc::clone(&clock) as Arc<dyn Clock>);
            let heard = Rc::clone(events);
            let listener = store.on_change(Rc::new(move |provider, taken_at| {
                push(&heard, json!({ "changed": [provider, taken_at] }));
            }));
            Object::PlanUsage {
                store,
                clock,
                listener: Cell::new(listener),
            }
        }
        "itemLock" => Object::ItemLock {
            lock: ItemLock::new(),
            holds: RefCell::new(Vec::new()),
        },
        "coalesce" => {
            let ms = window("windowMs").unwrap_or_default();
            let heard = Rc::clone(events);
            if options.get("latest") == Some(&Value::Bool(true)) {
                Object::CoalesceLatest(CoalesceLatestPerKey::new(ms, timers, move |key, value| {
                    push(&heard, json!({ "ran": [key, value] }));
                }))
            } else {
                Object::Coalesce(CoalescePerKey::new(ms, timers, move |key| {
                    push(&heard, json!({ "ran": [key] }));
                }))
            }
        }
        "changeAnnouncers" => {
            let heard = Rc::clone(events);
            let changed = Rc::clone(events);
            let domain: Option<Rc<dyn Fn()>> = (options.get("domainChange")
                == Some(&Value::Bool(true)))
            .then(|| Rc::new(move || push(&changed, json!({ "domainChange": true }))) as _);
            Object::ChangeAnnouncers(ChangeAnnouncers::new(
                Rc::new(move |channel, payload| {
                    push(
                        &heard,
                        json!({ "push": { "channel": channel, "payload": payload } }),
                    );
                }),
                domain,
                window("windowMs").unwrap_or(
                    eo_shell::core::supervisor::change_announcers::CHANGE_PUSH_WINDOW_MS,
                ),
                timers,
            ))
        }
        "liveDrafts" => {
            let drafts = LiveDrafts::new(window("coalesceMs"), timers);
            let heard = Rc::clone(events);
            let listener: Rc<dyn Fn(Value)> =
                Rc::new(move |delta| push(&heard, json!({ "delta": delta })));
            drafts.on_delta(Some(Rc::clone(&listener)));
            Object::LiveDrafts { drafts, listener }
        }
        "sideCallSlots" => {
            let limit = Rc::new(Cell::new(options["limit"].as_f64().unwrap_or_default()));
            let busy = Rc::new(Cell::new(options["busy"].as_f64().unwrap_or_default()));
            let heard = Rc::clone(events);
            let (read_limit, read_busy) = (Rc::clone(&limit), Rc::clone(&busy));
            let slots = SideCallSlots::new(
                SideCallSlotsOptions {
                    limit: Box::new(move || read_limit.get()),
                    busy: Box::new(move || read_busy.get()),
                    poll_ms: window("pollMs"),
                    on_release: Some(Box::new(move || push(&heard, json!({ "onRelease": true })))),
                },
                timers,
            );
            Object::SideCallSlots {
                slots,
                limit,
                busy,
                controllers: RefCell::new(HashMap::new()),
                granted: Rc::new(RefCell::new(HashMap::new())),
                acquisitions: Cell::new(0),
            }
        }
        "suggestedReplies" => {
            let heard = Rc::clone(events);
            Object::SuggestedReplies {
                replies: SuggestedReplies::new(
                    move |reply| push(&heard, json!({ "suggestion": reply })),
                    window("waitMs"),
                    timers,
                ),
                signals: RefCell::new(HashMap::new()),
                turns: RefCell::new(Vec::new()),
                readings: RefCell::new(HashMap::new()),
            }
        }
        other => panic!("no object {other}"),
    }
}

fn lock_op(
    lock: &ItemLock,
    holds: &RefCell<Vec<ItemHold>>,
    op: &str,
    args: &[Value],
) -> Outcome<Value> {
    Ok(match op {
        "acquire" => match lock.acquire(&text(args, 0)) {
            None => Value::Null,
            Some(hold) => {
                holds.borrow_mut().push(hold);
                json!(holds.borrow().len() - 1)
            }
        },
        "release" => {
            let index =
                usize::try_from(arg(args, 0).as_u64().unwrap_or_default()).unwrap_or_default();
            holds.borrow()[index].release();
            undefined()
        }
        "isHeld" => json!(lock.is_held(&text(args, 0))),
        "refusal" => json!(item_lock::blocked_by_active_run_refusal_of(
            &text(args, 0),
            args.get(1).unwrap_or(&undefined()),
        )?),
        other => panic!("no lock op {other}"),
    })
}

fn index(args: &[Value], at: usize) -> usize {
    usize::try_from(arg(args, at).as_u64().unwrap_or_default()).unwrap_or_default()
}

async fn step(object: &mut Object, op: &str, args: &[Value], events: &Events) -> Outcome<Value> {
    match object {
        Object::UsageTally(tally) => Ok(match op {
            "record" => json!(tally.record(arg(args, 0))),
            "totals" => tally.totals().to_json(),
            "costMicrocents" => eo_js::number_value(tally.cost_microcents()),
            "commit" => {
                tally.commit();
                undefined()
            }
            "sessionTotal" => tally
                .session_total()
                .map_or(Value::Null, ThreadUsage::to_json),
            "sessionTotalBefore" => {
                let history: Vec<ThreadRunUsage> = arg(args, 0)
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .map(ThreadRunUsage::of)
                    .collect();
                session_total_before(&history).map_or(Value::Null, ThreadUsage::to_json)
            }
            other => panic!("no tally op {other}"),
        }),
        Object::PlanUsage {
            store,
            clock,
            listener,
        } => Ok(match op {
            "setNow" => {
                clock.set(arg(args, 0).as_i64().unwrap_or_default());
                undefined()
            }
            "record" => {
                store.record(arg(args, 0));
                undefined()
            }
            "recordRead" => {
                store.record_read(
                    &text(args, 0),
                    arg(args, 1),
                    args.get(2).and_then(Value::as_u64),
                );
                undefined()
            }
            "mark" => json!(store.mark()),
            "limitLifted" => {
                store.limit_lifted(&text(args, 0));
                undefined()
            }
            "allowed" => json!(store.allowed(&text(args, 0), number(args, 1))),
            "view" => store.view(),
            "unsubscribe" => {
                let done = store.unsubscribe(listener.get());
                listener.set(u64::MAX);
                json!(done)
            }
            other => panic!("no plan usage op {other}"),
        }),
        Object::ItemLock { lock, holds } => {
            if op != "run" {
                return lock_op(lock, holds, op, args);
            }
            let body = arg(args, 1).clone();
            let ran = lock
                .run(&text(args, 0), || async {
                    for inner in body["steps"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                    {
                        let inner_args = inner["args"].as_array().cloned().unwrap_or_default();
                        let returned = lock_op(
                            lock,
                            holds,
                            inner["op"].as_str().unwrap_or_default(),
                            &inner_args,
                        )?;
                        let returned = if is_undefined(&returned) {
                            Value::Null
                        } else {
                            returned
                        };
                        push(
                            events,
                            json!({ "inside": inner["op"], "returned": returned }),
                        );
                    }
                    if let Some(Value::String(thrown)) = body.get("throws") {
                        return Err(Thrown(thrown.clone()));
                    }
                    Ok(body.get("returns").cloned())
                })
                .await?;
            Ok(match ran {
                ItemLockOutcome::NotClaimed => json!({ "claimed": false }),
                ItemLockOutcome::Claimed(None) => json!({ "claimed": true }),
                ItemLockOutcome::Claimed(Some(value)) => json!({ "claimed": true, "value": value }),
            })
        }
        Object::Coalesce(call) => {
            assert_eq!(op, "call");
            call.call(&text(args, 0));
            Ok(undefined())
        }
        Object::CoalesceLatest(call) => {
            assert_eq!(op, "call");
            call.call(&text(args, 0), arg(args, 1).clone());
            Ok(undefined())
        }
        Object::ChangeAnnouncers(announcers) => {
            match op {
                "announceItem" => announcers.announce_item(&text(args, 0)),
                "announceRun" => {
                    announcers.announce_run(&text(args, 0), &text(args, 1), &text(args, 2))
                }
                other => panic!("no announcer op {other}"),
            }
            Ok(undefined())
        }
        Object::LiveDrafts { drafts, listener } => Ok(match op {
            "append" => {
                drafts.append(
                    &text(args, 0),
                    &text(args, 1),
                    &text(args, 2),
                    &text(args, 3),
                );
                undefined()
            }
            "settle" => {
                let stream = arg(args, 2).as_str().map(str::to_owned);
                drafts.settle(&text(args, 0), number(args, 1), stream.as_deref());
                undefined()
            }
            "endTurn" => {
                drafts.end_turn(&text(args, 0));
                undefined()
            }
            "snapshot" => drafts.snapshot(&text(args, 0), number(args, 1)),
            "lastId" => json!(drafts.last_id(&text(args, 0))),
            "clear" => {
                drafts.clear(&text(args, 0));
                undefined()
            }
            "listen" => {
                drafts.on_delta((arg(args, 0) == &Value::Bool(true)).then(|| Rc::clone(listener)));
                undefined()
            }
            other => panic!("no drafts op {other}"),
        }),
        Object::SideCallSlots {
            slots,
            limit,
            busy,
            controllers,
            granted,
            acquisitions,
        } => Ok(match op {
            "setLimit" => {
                limit.set(number(args, 0));
                undefined()
            }
            "setBusy" => {
                busy.set(number(args, 0));
                undefined()
            }
            "abort" => {
                if let Some(controller) = controllers.borrow().get(&text(args, 0)) {
                    controller.abort();
                }
                undefined()
            }
            "acquire" => {
                let signal = controllers
                    .borrow_mut()
                    .entry(text(args, 0))
                    .or_default()
                    .signal();
                let at = acquisitions.get();
                acquisitions.set(at + 1);
                let waiting = slots.acquire(&signal);
                let (heard, kept) = (Rc::clone(events), Rc::clone(granted));
                tokio::task::spawn_local(async move {
                    match waiting.await {
                        None => push(&heard, json!({ "refused": at })),
                        Some(release) => {
                            kept.borrow_mut().insert(at, release);
                            push(&heard, json!({ "granted": at }));
                        }
                    }
                });
                json!(at)
            }
            "release" => {
                let release = granted
                    .borrow()
                    .get(&arg(args, 0).as_u64().unwrap_or_default())
                    .cloned();
                release.expect("a slot granted").release();
                undefined()
            }
            "reserved" => json!(slots.reserved()),
            "held" => json!(slots.held()),
            "waiting" => json!(slots.waiting()),
            "poke" => {
                slots.poke();
                undefined()
            }
            other => panic!("no slots op {other}"),
        }),
        Object::SuggestedReplies {
            replies,
            signals,
            turns,
            readings,
        } => Ok(match op {
            "signal" => {
                signals
                    .borrow_mut()
                    .insert(text(args, 0), AbortController::new());
                undefined()
            }
            "abortSignal" => {
                let controller = signals.borrow().get(&text(args, 0)).cloned();
                controller.expect("a signal").abort();
                undefined()
            }
            "open" => {
                let own = arg(args, 3)
                    .as_str()
                    .and_then(|name| signals.borrow().get(name).map(AbortController::signal));
                let opened = replies.open(
                    &text(args, 0),
                    &text(args, 1),
                    arg(args, 2) == &Value::Bool(true),
                    own.as_ref(),
                );
                let shown = match (&opened.signal, &own) {
                    (Some(_), _) => "new",
                    (None, Some(_)) => "own",
                    (None, None) => "none",
                };
                let mut turns = turns.borrow_mut();
                turns.push(Turn {
                    stream: FakeStream::default(),
                    signal: opened.signal.or(own),
                    asked: opened.asked,
                });
                json!({ "stream": turns.len() - 1, "signal": shown })
            }
            "reading" => {
                let at = index(args, 0);
                let (stream, asked) = {
                    let turns = turns.borrow();
                    (turns[at].stream.clone(), turns[at].asked.clone())
                };
                readings
                    .borrow_mut()
                    .insert(at, replies.reading(Box::new(stream), asked));
                undefined()
            }
            "emit" => {
                turns.borrow()[index(args, 0)]
                    .stream
                    .push(Some(Ok(arg(args, 1).clone())));
                undefined()
            }
            "end" => {
                turns.borrow()[index(args, 0)].stream.push(None);
                undefined()
            }
            "fail" => {
                turns.borrow()[index(args, 0)]
                    .stream
                    .push(Some(Err(text(args, 1))));
                undefined()
            }
            "next" => {
                let mut reading = readings
                    .borrow_mut()
                    .remove(&index(args, 0))
                    .expect("a reading");
                let next = reading.next().await;
                readings.borrow_mut().insert(index(args, 0), reading);
                match next {
                    None => json!({ "done": true }),
                    Some(Ok(value)) => json!({ "done": false, "value": value }),
                    Some(Err(message)) => return Err(Thrown(message)),
                }
            }
            "afterResult" => {
                readings
                    .borrow_mut()
                    .get_mut(&index(args, 0))
                    .expect("a reading")
                    .after_result();
                undefined()
            }
            "letGo" => {
                let mut reading = readings
                    .borrow_mut()
                    .remove(&index(args, 0))
                    .expect("a reading");
                reading.let_go().await;
                readings.borrow_mut().insert(index(args, 0), reading);
                json!({ "done": true })
            }
            "drop" => {
                replies.drop_chat(&text(args, 0));
                undefined()
            }
            "made" => json!(replies.made(&text(args, 0), &text(args, 1))),
            "aborted" => json!(
                turns.borrow()[index(args, 0)]
                    .signal
                    .as_ref()
                    .is_some_and(AbortSignal::aborted)
            ),
            "finished" => json!(turns.borrow()[index(args, 0)].stream.0.borrow().finished),
            other => panic!("no suggested replies op {other}"),
        }),
    }
}

fn replay_script(script: &Value) -> usize {
    let what = script["what"].as_str().unwrap_or_default().to_owned();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let local = tokio::task::LocalSet::new();
    let steps = script["steps"].as_array().cloned().unwrap_or_default();
    local.block_on(&runtime, async {
        let time = Arc::new(VirtualTime::new(NOW));
        let events: Events = Rc::new(RefCell::new(Vec::new()));
        let mut object = make(
            script["object"].as_str().unwrap_or_default(),
            &script["options"],
            &time,
            &events,
        );
        for (at, recorded) in steps.iter().enumerate() {
            let op = recorded["op"].as_str().unwrap_or_default();
            let args = recorded["args"].as_array().cloned().unwrap_or_default();
            let answer = if op == "advance" {
                advance(&time, arg(&args, 0).as_i64().unwrap_or_default()).await;
                Ok(undefined())
            } else {
                step(&mut object, op, &args, &events).await
            };
            settle().await;
            let mut mine = Map::new();
            answered(&mut mine, answer);
            mine.insert(
                "events".into(),
                Value::Array(events.borrow_mut().drain(..).collect()),
            );
            let mut theirs = Map::new();
            for key in ["returned", "undefined", "threw", "events"] {
                if let Some(value) = recorded.get(key) {
                    theirs.insert(key.into(), value.clone());
                }
            }
            assert_eq!(
                Value::Object(mine),
                Value::Object(theirs),
                "{what}, step {at} ({op} {args:?})"
            );
        }
    });
    steps.len()
}

#[test]
fn the_supervisor_state_objects_do_what_the_typescript_objects_do() {
    let recorded = common::fixture("ported-supervisor-state.json");
    let mut operations = BTreeSet::new();
    let mut steps = 0;
    for script in recorded["scripts"].as_array().expect("scripts") {
        let object = script["object"].as_str().unwrap_or_default();
        for each in script["steps"].as_array().expect("steps") {
            operations.insert(format!(
                "{object}.{}",
                each["op"].as_str().unwrap_or_default()
            ));
        }
        steps += replay_script(script);
    }
    let listed: BTreeSet<String> = recorded["operations"]
        .as_array()
        .expect("operations")
        .iter()
        .filter_map(|op| op.as_str().map(str::to_owned))
        .collect();
    assert_eq!(operations, listed);
    assert!(steps > 250, "a recording of {steps} steps");
}

// ── The cases: rows, a directory tree, and the functions over them ──

/// A fresh root for one case's tree, removed when the case is done.
struct Root(PathBuf);

impl Root {
    fn new(n: usize) -> Self {
        let path = std::env::temp_dir().join(format!("eo-ported-s2-rs-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a root");
        Self(path.canonicalize().expect("a real root"))
    }

    fn text(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every string with `from` in it, with `to` in its place.
fn replaced(value: &Value, from: &str, to: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(from, to)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|each| replaced(each, from, to)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, each)| (key.clone(), replaced(each, from, to)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A scratch directory `mkdtemp` named, its six random characters written `XXXXXX`.
fn unrandomised(value: &Value) -> Value {
    let pattern =
        regex::Regex::new(r#"(<root>/scratch/[^/"]+-)[A-Za-z0-9]{6}(["/])"#).expect("a pattern");
    let text = serde_json::to_string(value).expect("json");
    serde_json::from_str(&pattern.replace_all(&text, "${1}XXXXXX${2}")).expect("json")
}

/// What is under the root, as the recorder lists it.
fn tree(root: &Path) -> Value {
    fn walk(root: &Path, directory: &Path, found: &mut Vec<Value>) {
        let mut names: Vec<String> = std::fs::read_dir(directory)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        for name in names {
            let path = directory.join(&name);
            let shown = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            if std::fs::symlink_metadata(&path).is_ok_and(|stats| stats.is_dir()) {
                found.push(json!(format!("{shown}/")));
                walk(root, &path, found);
            } else {
                found.push(json!({
                    "path": shown,
                    "content": std::fs::read_to_string(&path).unwrap_or_default(),
                }));
            }
        }
    }
    let mut found = Vec::new();
    walk(root, root, &mut found);
    let pattern = regex::Regex::new(r#"^("?(?:\{"path":")?scratch/[^/"]+-)[A-Za-z0-9]{6}(["/])"#)
        .expect("a pattern");
    let mut shown: Vec<String> = found
        .iter()
        .map(|entry| {
            let text = serde_json::to_string(entry).expect("json");
            pattern.replace(&text, "${1}XXXXXX${2}").into_owned()
        })
        .collect();
    shown.sort();
    Value::Array(
        shown
            .iter()
            .map(|text| serde_json::from_str(text).expect("json"))
            .collect(),
    )
}

/// The case's files: a path ending `/` is a directory; a file may say when it was last written.
fn arrange(root: &Path, files: &Value) {
    for file in files.as_array().map(Vec::as_slice).unwrap_or_default() {
        let relative = file["path"].as_str().unwrap_or_default();
        let path = root.join(relative.trim_end_matches('/'));
        if relative.ends_with('/') {
            std::fs::create_dir_all(&path).expect("a directory");
            continue;
        }
        std::fs::write(&path, file["content"].as_str().unwrap_or_default()).expect("a file");
        // Every file a fixed time, as the recorder gives it.
        {
            let mtime = file["mtime"]
                .as_u64()
                .unwrap_or_else(|| u64::try_from(NOW - 1000).unwrap_or_default());
            let at = SystemTime::UNIX_EPOCH + Duration::from_millis(mtime);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|opened| opened.set_modified(at))
                .expect("a time");
        }
    }
}

/// The stand-in a call's options describe (the recorder's `fakeOptions`).
fn fake_kind(spec: &Value) -> eo_shell::core::supervisor::test_workspace_kinds::FakeWorkspaceKind {
    let answering = |checks: Value| -> FakeVerifier { Box::new(move |_, _, _| Ok(checks.clone())) };
    let mut options = FakeWorkspaceKindOptions {
        slug: spec["slug"].as_str().map(str::to_owned),
        cwd: spec["cwd"].as_str().map(str::to_owned),
        ..FakeWorkspaceKindOptions::default()
    };
    if let Some(checks) = spec.get("verifying") {
        options.verifying = Some(answering(checks.clone()));
    }
    if let Some(verifiers) = spec.get("verifiers").and_then(Value::as_object) {
        options.verifiers = Some(
            verifiers
                .iter()
                .map(|(action, checks)| (action.clone(), answering(checks.clone())))
                .collect(),
        );
    }
    fake_workspace_kind(options)
}

struct Kinds {
    none: NoneKind,
    scratch: ScratchKind,
    folder: FolderKind,
}

fn kind_call(
    kind: &dyn WorkspaceKind,
    deps: Deps<'_>,
    method: &str,
    args: &[Value],
) -> Outcome<Value> {
    let a = |index: usize| arg(args, index);
    match method {
        "prepare" => kind.prepare(deps, a(0)),
        "attach" => kind.attach(deps),
        "verifierActions" => Ok(json!(kind.verifier_actions())),
        "describes" => Ok(kind
            .describes(&text(args, 0), a(1))?
            .map_or_else(undefined, |words| json!(words))),
        "verify" => Ok(optional(kind.verify(deps, &text(args, 0), a(1), a(2))?)),
        "release" => {
            let request = a(0);
            let has_active_run = |key: &str| -> Outcome<bool> {
                Ok(deps.ask("hasActiveRun", vec![json!(key)])? == Value::Bool(true))
            };
            let released = match request["what"].as_str() {
                Some("collected") => ReleaseRequest::Collected {
                    item: &request["item"],
                    workspace: &request["workspace"],
                },
                Some("settled") => ReleaseRequest::Settled {
                    item: &request["item"],
                    step: &request["step"],
                },
                _ => ReleaseRequest::Stale {
                    has_active_run: &has_active_run,
                },
            };
            kind.release(deps, &released)
        }
        "artifacts" => kind.artifacts(deps, a(0), a(1)),
        "capacityKeyOf" => kind.capacity_key_of(deps, a(0)),
        other => panic!("no kind method {other}"),
    }
}

/// One recorded call, made through the Rust.
fn call(
    deps: Deps<'_>,
    kinds: &Kinds,
    checks: &ChecksInFlight,
    function: &str,
    args: &[Value],
) -> Outcome<Value> {
    let a = |index: usize| arg(args, index);
    let t = |index: usize| text(args, index);
    let items = |index: usize| a(index).as_array().cloned().unwrap_or_default();
    let step_for = |item: &Value| deps.find("stepFor", vec![item.clone()]);
    if let Some((kind, method)) = function.split_once('.') {
        return match kind {
            "none" => kind_call(&kinds.none, deps, method, args),
            "scratch" => kind_call(&kinds.scratch, deps, method, args),
            "folder" => kind_call(&kinds.folder, deps, method, args),
            "fake" => kind_call(&fake_kind(a(0)), deps, method, &args[1..]),
            other => panic!("no kind {other}"),
        };
    }
    Ok(match function {
        "watchArrival" => watches::watch_arrival(deps, a(0))?,
        "currentWatch" => optional(watches::current_watch(deps, a(0), &t(1))?),
        "waitingLine" => json!(watches::waiting_line(&t(0))),
        "recordQuietCheck" => watches::record_quiet_check(deps, a(0))?,
        "hasQuietCheck" => json!(watches::has_quiet_check(deps, &t(0), &t(1))?),
        "watchingUntil" => watches::watching_until(deps, &items(0), &step_for, number(args, 2))?,
        "watchHold" => {
            watches::watch_hold(a(0) == &Value::Bool(true), a(1).as_f64(), number(args, 2))
        }
        "watchesHeld" => watches::watches_held(&items(0), &step_for, a(2))?,
        "watchRoundTrips" => json!(watches::watch_round_trips(deps, &t(0))?),
        "ownerMention" => watches::owner_mention(deps, a(0))?,
        "markCheckInFlight" => {
            checks.mark(&t(0), a(1) == &Value::Bool(true));
            undefined()
        }
        "itemWatchView" => watches::item_watch_view(
            deps,
            checks,
            a(0),
            Some(a(1)).filter(|step| !step.is_null()),
        )?,
        "currentWatchViews" => watches::current_watch_views(deps, checks, &items(0), &step_for)?,
        "heldByBlockedRuntimes" => json!(runtime_blocks::held_by_blocked_runtimes(
            deps,
            a(0),
            &set_strings(a(1))
        )?),
        "withoutBlockedRuntimes" => {
            runtime_blocks::without_blocked_runtimes(a(0), &set_strings(a(1)), &items(2))
        }
        "runtimeOf" => json!(runtime_blocks::runtime_of(a(0))?),
        "runtimeLabel" => runtime_blocks::runtime_label(&t(0))?,
        "runtimeHoldNote" => json!(runtime_blocks::runtime_hold_note(a(0))?),
        "signInStopError" => json!(runtime_blocks::sign_in_stop_error(&t(0))?),
        "isSignInStop" => json!(runtime_blocks::is_sign_in_stop(a(0))?),
        "runtimeSignInStopNote" => json!(runtime_blocks::runtime_sign_in_stop_note(a(0), &t(1))?),
        "toldOfRuntimeHold" => json!(runtime_blocks::told_of_runtime_hold(&t(0), a(1))?),
        "runtimeSignInMessage" => runtime_blocks::runtime_sign_in_message(a(0))?,
        "runtimeLimitHoldPrefix" => json!(runtime_blocks::runtime_limit_hold_prefix(a(0))?),
        "runtimeLimitHoldNote" => json!(runtime_blocks::runtime_limit_hold_note(
            a(0),
            a(1),
            number(args, 2)
        )?),
        "runtimeLimitStopNote" => json!(runtime_blocks::runtime_limit_stop_note(a(0), &t(1))?),
        "runtimeLimitMessage" => runtime_blocks::runtime_limit_message(a(0))?,
        "waitUntil" => {
            let context = a(0);
            let ensure_run = || -> Outcome<()> { deps.ask("ensureRun", Vec::new()).map(|_| ()) };
            let wants_run = context["ensureRun"] == Value::Bool(true);
            #[expect(clippy::cast_precision_loss, reason = "a wall time in milliseconds")]
            let now = deps.now() as f64;
            core_builtins::wait_until(
                &BuiltinContext {
                    deps,
                    item: &context["item"],
                    run_id: context["runId"].as_str().unwrap_or_default(),
                    inputs: context.get("inputs"),
                    report: None,
                    signal: None,
                    ensure_run: wants_run.then_some(&ensure_run as &dyn Fn() -> Outcome<()>),
                },
                now,
            )?
        }
        "installedKinds" => {
            let kinds: Vec<Rc<dyn WorkspaceKind>> = items(0)
                .iter()
                .map(|spec| Rc::new(fake_kind(spec)) as Rc<dyn WorkspaceKind>)
                .collect();
            json!(
                installed_kinds(kinds)
                    .iter()
                    .map(|(slug, kind)| json!([slug, kind.slug()]))
                    .collect::<Vec<_>>()
            )
        }
        "kindsPreparing" => {
            let mut prepared = Vec::new();
            for (slug, kind) in kinds_preparing(&t(0)) {
                prepared.push(json!([slug, kind.prepare(deps, a(1))?]));
            }
            json!(prepared)
        }
        "preparedIn" => prepared_in(a(0), &t(1)),
        "preparingAt" => preparing_at(t(0))(a(1), "implement")?,
        other => panic!("the supervisor's state has no function {other}"),
    })
}

/// Every function `call` makes, which must be every function the recording names.
fn functions() -> BTreeSet<String> {
    let mut all: BTreeSet<String> = [
        "watchArrival",
        "currentWatch",
        "waitingLine",
        "recordQuietCheck",
        "hasQuietCheck",
        "watchingUntil",
        "watchHold",
        "watchesHeld",
        "watchRoundTrips",
        "ownerMention",
        "markCheckInFlight",
        "itemWatchView",
        "currentWatchViews",
        "heldByBlockedRuntimes",
        "withoutBlockedRuntimes",
        "runtimeOf",
        "runtimeLabel",
        "runtimeHoldNote",
        "signInStopError",
        "isSignInStop",
        "runtimeSignInStopNote",
        "toldOfRuntimeHold",
        "runtimeSignInMessage",
        "runtimeLimitHoldPrefix",
        "runtimeLimitHoldNote",
        "runtimeLimitStopNote",
        "runtimeLimitMessage",
        "waitUntil",
        "installedKinds",
        "kindsPreparing",
        "preparedIn",
        "preparingAt",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for kind in ["none", "scratch", "folder", "fake"] {
        for method in [
            "prepare",
            "attach",
            "verifierActions",
            "describes",
            "verify",
            "release",
            "artifacts",
            "capacityKeyOf",
        ] {
            all.insert(format!("{kind}.{method}"));
        }
    }
    all
}

/// The pushes the TypeScript listened for.
const HEARD: [&str; 3] = ["items:changed", "runs:changed", "messages:changed"];

#[test]
fn the_supervisor_state_functions_do_what_the_typescript_functions_do() {
    replay(None);
}

#[test]
fn the_supervisor_state_functions_do_it_with_the_repo_answered_from_the_store() {
    let parity = super::repo_parity::Parity::new("ported-supervisor-state.json");
    replay(Some(&parity));
    parity.finish();
}

/// The recording's functions replayed, their questions answered from its tables, or with
/// `parity` by the repo's ports from the rows (`repo_parity.rs`).
fn replay(parity: Option<&super::repo_parity::Parity>) {
    let recorded = common::fixture("ported-supervisor-state.json");
    let names: BTreeSet<String> = recorded["functions"]
        .as_array()
        .expect("functions")
        .iter()
        .filter_map(|name| name.as_str().map(str::to_owned))
        .collect();
    assert_eq!(
        names,
        functions(),
        "the recording and the replay name the same functions"
    );
    let written: Vec<String> = recorded["written"]
        .as_array()
        .expect("written")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut calls_made = 0;
    let mut called = BTreeSet::new();
    for (n, case) in recorded["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .enumerate()
    {
        // The second pass's own roots, so the two passes may run at once.
        let root = Root::new(if parity.is_some() { 1000 + n } else { n });
        let here = root.text();
        let what = case["what"].as_str().unwrap_or_default();
        let rooted = replaced(case, "<root>", &here);
        arrange(&root.0, &rooted["files"]);
        let (store, writer, clock, pushed, recorder) = store_for(&rooted["tables"]);
        let case_parity = parity.map(|parity| parity.case(&rooted));
        let kinds = Kinds {
            none: NoneKind::new(format!("{here}/no-disk")),
            scratch: ScratchKind::new(format!("{here}/scratch")),
            folder: FolderKind,
        };
        let checks = ChecksInFlight::default();
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for (recorded_call, rooted_call) in case["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(rooted["calls"].as_array().expect("calls"))
        {
            strings(&recorded_call["args"], &mut known);
            let function = recorded_call["fn"].as_str().expect("fn");
            called.insert(function.to_owned());
            clock.set(recorded_call["now"].as_i64().expect("now"));
            let args = rooted_call["args"].as_array().cloned().unwrap_or_default();
            let table = Table::new(
                rooted_call["asked"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            );
            let checked = case_parity
                .as_ref()
                .map(|case_parity| case_parity.checked(&store, &table));
            let unported: &dyn eo_shell::core::unported::Unported = match &checked {
                Some(checked) => checked,
                None => &table,
            };
            let answer = call(
                Deps::new(&store, unported),
                &kinds,
                &checks,
                function,
                &args,
            );
            let mut mine = Map::new();
            answered(&mut mine, answer);
            let mine_out = unrandomised(&replaced(&Value::Object(mine), &here, "<root>"));
            let mut mine = mine_out.as_object().cloned().unwrap_or_default();
            mine.insert(
                "asked".into(),
                replaced(&Value::Array(table.asked()), &here, "<root>"),
            );
            mine.insert(
                "fired".into(),
                Value::Array(recorder.take().iter().map(Fired::recorded).collect()),
            );
            let pushes: Vec<Value> = pushed
                .0
                .lock()
                .expect("pushes")
                .drain(..)
                .filter(|one| HEARD.iter().any(|channel| one["channel"] == *channel))
                .collect();
            mine.insert("pushes".into(), Value::Array(pushes));
            mine.insert("tree".into(), tree(&root.0));
            ours.push(Value::Object(mine));
            let mut recorded_out = Map::new();
            for key in ["returned", "undefined", "threw", "fired", "pushes", "tree"] {
                if let Some(value) = recorded_call.get(key) {
                    recorded_out.insert(key.into(), value.clone());
                }
            }
            recorded_out.insert("asked".into(), questions(&recorded_call["asked"]));
            theirs.push(Value::Object(recorded_out));
            calls_made += 1;
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &written)))
            .expect("the rows after");
        let after = replaced(&after, &here, "<root>");
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let ours = minted(
            &json!({ "calls": ours, "after": after }),
            &known,
            &mut our_names,
        );
        let theirs = minted(
            &json!({ "calls": theirs, "after": case["after"] }),
            &known,
            &mut their_names,
        );
        for (index, (mine, recorded_call)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            assert_eq!(
                mine, recorded_call,
                "{what}, call {index} ({})",
                case["calls"][index]["fn"]
            );
        }
        for table in &written {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
    }
    assert_eq!(called, functions());
    assert!(calls_made > 100, "a recording of {calls_made} calls");
}

/// A sweep of the root's own tree: a scratch directory this process made and gave back.
#[test]
fn a_scratch_directory_is_made_under_its_root_and_named_for_its_item() {
    let root =
        Root(std::env::temp_dir().join(format!("eo-ported-s2-rs-{}-made", std::process::id())));
    let made = eo_shell::core::supervisor::scratch_kind::make_temp_directory(&format!(
        "{}/SHOP-1-",
        root.text()
    ));
    assert!(made.is_err(), "the root is not there yet");
    std::fs::create_dir_all(&root.0).expect("a root");
    let made = eo_shell::core::supervisor::scratch_kind::make_temp_directory(&format!(
        "{}/SHOP-1-",
        root.text()
    ))
    .expect("a directory");
    let name = made.rsplit('/').next().unwrap_or_default();
    assert_eq!(name.len(), "SHOP-1-".len() + 6);
    assert!(name[7..].chars().all(|c| c.is_ascii_alphanumeric()));
    assert!(Path::new(&made).is_dir());
}
