//! The core's channel handlers (rust/eo-core/src/core/channels, rust/W7D.md S13a) against what the TypeScript
//! handlers do, recorded channel by channel by
//! `apps/desktop/src/main/shell/ported.coreChannels.test.ts`.
//!
//! Each case's rows are loaded into a database built from the backend's own migrations; each call
//! is answered through the Rust handlers with the clock stopped where the recording stopped it,
//! the running supervisor answered from the call's own table (every question the Rust asks must
//! be the one the TypeScript asked, in order, with the same arguments); and must answer what the
//! TypeScript answered, announce what it announced (on the buses, and as the link's effects),
//! push what it pushed, and leave every table as the TypeScript left it, byte for byte. Ids either
//! side minted are renamed by order of first appearance, inside strings too.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::live::{LiveSupervisor, Release};
use eo_shell::core::channels::{self, Channels};
use eo_shell::core::store::{Announce, Fired, Outcome, Recorder, Store};
use eo_shell::core::supervisor::seams::{LocalFuture, Pack};
use eo_shell::core::supervisor::side_call_slots::AbortSignal;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};

use super::common;

/// The supervisor, answered from a call's table, and every question asked of it kept.
#[derive(Default)]
pub(super) struct Table {
    answers: Rc<RefCell<VecDeque<Value>>>,
    pub(super) asked: Rc<RefCell<Vec<Value>>>,
    /// The case's clock, which a poll's wait moves on as the recording's faked timers did.
    clock: RefCell<Option<Arc<ManualClock>>>,
}

impl Table {
    pub(super) fn load(&self, recorded: &Value) {
        *self.answers.borrow_mut() = recorded.as_array().cloned().unwrap_or_default().into();
        self.asked.borrow_mut().clear();
    }

    /// One question: kept as the recording keeps it, and answered with what the TypeScript's
    /// supervisor answered the same question.
    pub(super) fn ask(&self, function: &str, args: Vec<Value>, returns: bool) -> Value {
        ask_of(&self.answers, &self.asked, function, args, returns)
    }
}

/// [`Table::ask`] over the table's halves, as a release handed out of it asks after the fact.
fn ask_of(
    answers: &RefCell<VecDeque<Value>>,
    asked_of: &RefCell<Vec<Value>>,
    function: &str,
    args: Vec<Value>,
    returns: bool,
) -> Value {
    let next = answers.borrow_mut().pop_front();
    let answer = match &next {
        Some(entry) if entry["fn"] == function => entry.get("returned").cloned(),
        _ => None,
    };
    let mut asked = Map::new();
    asked.insert("fn".into(), Value::String(function.to_owned()));
    asked.insert("args".into(), Value::Array(args));
    if returns {
        asked.insert(
            "returned".into(),
            answer.clone().unwrap_or(Value::String(format!(
                "<{function} asked where the TypeScript asked {}>",
                next.as_ref()
                    .map_or("nothing".into(), |entry| entry["fn"].to_string())
            ))),
        );
    }
    asked_of.borrow_mut().push(Value::Object(asked));
    answer.unwrap_or(Value::Null)
}

impl LiveSupervisor for Table {
    fn cancel_run(&self, run_id: &str, cancellation: Option<&str>) {
        let mut args = vec![json!(run_id)];
        args.extend(cancellation.map(|cancellation| json!(cancellation)));
        self.ask("cancelRun", args, false);
    }
    fn pause(&self, cancel_running: bool) {
        self.ask(
            "pause",
            vec![json!({ "cancelRunning": cancel_running })],
            false,
        );
    }
    fn resume(&self) {
        self.ask("resume", Vec::new(), false);
    }
    fn is_paused(&self) -> bool {
        self.ask("isPaused", Vec::new(), true) == Value::Bool(true)
    }
    fn active_run_count(&self) -> f64 {
        self.ask("activeRunCount", Vec::new(), true)
            .as_f64()
            .unwrap_or(f64::NAN)
    }
    fn finishing_run_count(&self) -> f64 {
        self.ask("finishingRunCount", Vec::new(), true)
            .as_f64()
            .unwrap_or(f64::NAN)
    }
    fn item_lock_held(&self, item_id: &str) -> bool {
        self.ask("itemLock.isHeld", vec![json!(item_id)], true) == Value::Bool(true)
    }
    fn dispatch_blocker_for(&self, item_id: &str) -> Value {
        self.ask("dispatchBlockerFor", vec![json!(item_id)], true)
    }
    fn notify_state_change(&self, promptly: Option<bool>) {
        let args = promptly
            .map(|promptly| vec![json!({ "promptly": promptly })])
            .unwrap_or_default();
        self.ask("notifyStateChange", args, false);
    }
    fn consolidate_memory_now(&self, scope: &Value) -> Value {
        self.ask("consolidateMemoryNow", vec![scope.clone()], true)
    }
    fn memory_consolidation_pending(&self, scope: &Value) -> Value {
        self.ask("memoryConsolidationPending", vec![scope.clone()], true)
    }
    fn claim_item(&self, item_id: &str) -> Option<Release> {
        if self.ask("itemLock.acquire", vec![json!(item_id)], true) != Value::Bool(true) {
            return None;
        }
        let (answers, asked) = (Rc::clone(&self.answers), Rc::clone(&self.asked));
        let item_id = item_id.to_owned();
        Some(Rc::new(move || {
            ask_of(
                &answers,
                &asked,
                "itemLock.release",
                vec![json!(item_id)],
                false,
            );
        }))
    }
    fn sleep(&self, ms: u64) -> LocalFuture<()> {
        if let Some(clock) = self.clock.borrow().as_ref() {
            clock.advance(ms as i64);
        }
        Box::pin(std::future::ready(()))
    }
    fn offer_work(
        &self,
        device_id: &str,
        capacity: i64,
        blocked_runtimes: &[String],
    ) -> LocalFuture<Outcome<Vec<Value>>> {
        let offers = self.ask(
            "offerWork",
            vec![json!(device_id), json!(capacity), json!(blocked_runtimes)],
            true,
        );
        Box::pin(std::future::ready(Ok(offers
            .as_array()
            .cloned()
            .unwrap_or_default())))
    }
}

/// The pack and Jira a delete asks (`call pack.items.<method>`), answered from the call's own
/// table: every question must be the TypeScript's, in order, with the same argument object.
#[derive(Default)]
struct PackTable(Table);

impl Pack for PackTable {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        _: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        assert!(
            ["items", "repositoryIndex", "suggestions", "modules"].contains(&kind),
            "a core channel asked the pack's {kind}.{method}"
        );
        let answer = self.0.ask(method, vec![args], true);
        Box::pin(std::future::ready(Ok(answer)))
    }
}

#[derive(Default)]
pub(super) struct Pushed(pub(super) std::sync::Mutex<Vec<Value>>);

impl Pusher for Pushed {
    fn push(&self, channel: &str, payload: Value) {
        if let Ok(mut pushes) = self.0.lock() {
            pushes.push(json!({ "channel": channel, "payload": payload }));
        }
    }

    fn effect(&self, effect: Value) {
        panic!("a core channel announced {effect} as a ported write would, rather than on the bus")
    }

    fn ask(&self, question: &str, _: Value) -> eo_shell::ported::write::Asked {
        panic!("a core channel asked the backend {question}")
    }

    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        panic!(
            "a core channel handed {} back to the backend",
            request.channel
        )
    }
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Every UUID inside a string, where it sits.
fn uuids_in(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at + 36 <= text.len() {
        if text.is_char_boundary(at)
            && text.is_char_boundary(at + 36)
            && is_uuid(&text[at..at + 36])
        {
            found.push((at, at + 36));
            at += 36;
        } else {
            at += 1;
        }
    }
    found
}

pub(super) fn strings(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            into.insert(text.clone());
            for (start, end) in uuids_in(text) {
                into.insert(text[start..end].to_owned());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| strings(item, into)),
        _ => {}
    }
}

/// Ids neither the rows nor the payloads held, renamed by first appearance, an object's keys
/// walked in sorted order.
pub(super) fn minted(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
    match value {
        Value::String(text) if known.contains(text) => value.clone(),
        Value::String(text) => {
            let mut out = String::new();
            let mut last = 0;
            for (start, end) in uuids_in(text) {
                let id = &text[start..end];
                out.push_str(&text[last..start]);
                if known.contains(id) {
                    out.push_str(id);
                } else {
                    let index = names.iter().position(|seen| seen == id).unwrap_or_else(|| {
                        names.push(id.to_owned());
                        names.len() - 1
                    });
                    out.push_str(&format!("<minted {index}>"));
                }
                last = end;
            }
            out.push_str(&text[last..]);
            Value::String(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| minted(item, known, names))
                .collect(),
        ),
        Value::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for key in keys {
                out.insert(key.clone(), minted(&fields[key], known, names));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// What the recording holds one call to.
fn recorded(call: &Value) -> Value {
    json!({
        "result": call["result"],
        "supervisor": call["supervisor"],
        "pack": call["pack"],
        "fired": call["fired"],
        "effects": call["effects"],
        "pushes": call["pushes"],
    })
}

#[test]
fn the_core_channels_answer_write_push_and_ask_as_the_typescript_handlers_do() {
    let recording = common::fixture("ported-core-channels.json");
    let named: BTreeSet<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    // S13b's channels are recorded apart (`ported-assist-channels.json`, `assist_channels.rs`).
    let elsewhere = common::fixture("ported-assist-channels.json");
    let elsewhere: BTreeSet<&str> = elsewhere["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    // `comments:post` (W8 C3) too (`ported-comments-post.json`, `comments_post.rs`).
    let ours: BTreeSet<&str> = channels::CHANNELS
        .into_iter()
        .filter(|channel| !elsewhere.contains(channel) && *channel != "comments:post")
        .collect();
    assert_eq!(
        named, ours,
        "the recording and the port name the same channels"
    );
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut seen = BTreeSet::new();
    let mut calls_made = 0;
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let connection = common::migrated();
        common::load(&connection, &case["tables"]);
        let clock = Arc::new(ManualClock::new(0));
        let pushed = Arc::new(Pushed::default());
        let writer = Arc::new(
            Writer::from_connection(
                connection,
                Arc::clone(&clock) as _,
                Arc::clone(&pushed) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let recorder = Rc::new(Recorder::default());
        let store = Store::new(
            Arc::clone(&writer),
            Rc::clone(&recorder) as Rc<dyn Announce>,
        );
        let table = Rc::new(Table::default());
        *table.clock.borrow_mut() = Some(Arc::clone(&clock));
        let pack = Rc::new(PackTable::default());
        let handlers = Channels::new(store, Rc::clone(&table) as Rc<dyn LiveSupervisor>)
            .with_pack(Rc::clone(&pack) as Rc<dyn Pack>);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            let channel = call["channel"].as_str().expect("channel");
            seen.insert(channel.to_owned());
            clock.set(call["now"].as_i64().expect("now"));
            table.load(&call["supervisor"]);
            pack.0.load(&call["pack"]);
            let result = runtime.block_on(
                handlers
                    .answer_later(channel, call.get("payload"))
                    .unwrap_or_else(|| panic!("{channel} is not answered here")),
            );
            let fired = recorder.take();
            ours.push(json!({
                "result": result,
                "supervisor": table.asked.borrow().clone(),
                "pack": pack.0.asked.borrow().clone(),
                "fired": fired.iter().map(Fired::recorded).collect::<Vec<_>>(),
                "effects": fired
                    .iter()
                    .filter_map(Fired::announcement)
                    .map(|announcement| announcement.to_effect())
                    .collect::<Vec<_>>(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
            }));
            theirs.push(recorded(call));
            calls_made += 1;
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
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
                mine,
                recorded_call,
                "{what}, call {index} ({} {})",
                case["calls"][index]["channel"],
                case["calls"][index]
                    .get("payload")
                    .map(Value::to_string)
                    .unwrap_or_default()
            );
        }
        for table in &tables {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
    }
    assert_eq!(
        seen.iter().map(String::as_str).collect::<Vec<_>>(),
        ours.iter().copied().collect::<Vec<_>>(),
        "every channel this part ports is recorded, and only those"
    );
    assert!(calls_made > 70, "a recording of {calls_made} calls");
}
