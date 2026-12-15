//! The assistant's cards (rust/eo-core/src/core/channels/assist_cards.rs, rust/W8.md LD-1),
//! `assist:card` and `assist:applyCard`, against what the TypeScript does, recorded by
//! `apps/desktop/src/main/shell/ported.assistCards.test.ts`.
//!
//! Each case's rows loaded into a migrated database and the core's view installed on this thread
//! as the host installs it where no backend is spawned, with doors that answer each channel a
//! card dispatches with what the recording's answered, and each file read with what the
//! recording's attachment store held. The answer, the channels dispatched (in order, with their
//! payloads), the files read, the supervisor's nudges, the pushes and every table after must be
//! the TypeScript's.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::assist_cards::{self, CardDoors};
use eo_shell::core::channels::assist_view::{self, AssistView};
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::roles::conversation_view::NoDrafts;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, Table, minted, strings};

/// The supervisor a card reaches: the scheduler nudged once something is filed, and nothing else.
#[derive(Default)]
struct Supervisor(Table);

impl LiveSupervisor for Supervisor {
    fn cancel_run(&self, _: &str, _: Option<&str>) {
        panic!("an assistant card cancelled a run")
    }
    fn pause(&self, _: bool) {
        panic!("an assistant card paused the supervisor")
    }
    fn resume(&self) {
        panic!("an assistant card resumed the supervisor")
    }
    fn is_paused(&self) -> bool {
        panic!("an assistant card asked whether the supervisor is paused")
    }
    fn active_run_count(&self) -> f64 {
        panic!("an assistant card counted the active runs")
    }
    fn finishing_run_count(&self) -> f64 {
        panic!("an assistant card counted the finishing runs")
    }
    fn item_lock_held(&self, _: &str) -> bool {
        panic!("an assistant card asked the item lock")
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        panic!("an assistant card asked why an item waits")
    }
    fn notify_state_change(&self, promptly: Option<bool>) {
        let args = promptly
            .map(|promptly| vec![json!({ "promptly": promptly })])
            .unwrap_or_default();
        self.0.ask("notifyStateChange", args, false);
    }
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        panic!("an assistant card asked the consolidator")
    }
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        panic!("an assistant card asked the consolidator")
    }
}

/// The card's two doors, answered from one call's recording, and what was asked of them.
#[derive(Default)]
struct Doors {
    answers: RefCell<VecDeque<Value>>,
    files: RefCell<VecDeque<Value>>,
    dispatched: RefCell<Vec<Value>>,
    read: RefCell<Vec<Value>>,
}

impl Doors {
    fn load(&self, call: &Value) {
        *self.answers.borrow_mut() = call["dispatches"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into();
        *self.files.borrow_mut() = call["reads"].as_array().cloned().unwrap_or_default().into();
        self.dispatched.borrow_mut().clear();
        self.read.borrow_mut().clear();
    }
}

/// The doors as the view holds them, shared with the test that reads what was asked.
struct Shared(Rc<Doors>);

impl CardDoors for Shared {
    fn dispatch(&self, channel: &str, payload: Value) -> LocalFuture<Value> {
        self.0
            .dispatched
            .borrow_mut()
            .push(json!({ "channel": channel, "payload": payload }));
        let next = self.0.answers.borrow_mut().pop_front();
        let answer = match next {
            Some(recorded) if recorded["channel"] == channel => recorded["answer"].clone(),
            other => json!({
                "ok": false,
                "error": { "message": format!("<{channel} dispatched where the TypeScript dispatched {}>",
                    other.map_or("nothing".into(), |entry| entry["channel"].to_string())) },
            }),
        };
        Box::pin(std::future::ready(answer))
    }

    fn read_attachment(&self, path: &str) -> LocalFuture<Option<Vec<u8>>> {
        let next = self.0.files.borrow_mut().pop_front();
        let text = next
            .filter(|recorded| recorded["path"] == path)
            .and_then(|recorded| recorded["text"].as_str().map(str::to_owned));
        self.0
            .read
            .borrow_mut()
            .push(json!({ "path": path, "text": text }));
        Box::pin(std::future::ready(text.map(String::into_bytes)))
    }
}

fn recorded(call: &Value) -> Value {
    let dispatched: Vec<Value> = call["dispatches"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| json!({ "channel": entry["channel"], "payload": entry["payload"] }))
        .collect();
    json!({
        "result": call["result"],
        "supervisor": call["supervisor"],
        "pushes": call["pushes"],
        "dispatched": dispatched,
        "read": call["reads"],
    })
}

#[test]
fn the_assistants_cards_answer_dispatch_write_and_push_as_the_typescript_does() {
    let recording = common::fixture("ported-assist-cards.json");
    for channel in recording["channels"].as_array().expect("channels") {
        let channel = channel.as_str().unwrap_or_default();
        assert!(
            assist_cards::CHANNELS.contains(&channel),
            "{channel} is recorded and not answered by the cards"
        );
    }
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
        connection
            .execute_batch("PRAGMA foreign_keys = ON;")
            .expect("foreign keys");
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
        let store = Store::new(
            Arc::clone(&writer),
            Rc::new(Recorder::default()) as Rc<dyn Announce>,
        );
        let supervisor = Rc::new(Supervisor::default());
        let view = Rc::new(AssistView::new(
            std::rc::Weak::new(),
            Arc::new(|| true),
            Rc::new(store),
            Rc::clone(&supervisor) as Rc<dyn LiveSupervisor>,
            Rc::new(NoDrafts),
        ));
        let doors = Rc::new(Doors::default());
        view.set_card_doors(Rc::new(Shared(Rc::clone(&doors))));
        assist_view::set_installed(Some(Rc::clone(&view)));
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
            supervisor.0.load(&call["supervisor"]);
            doors.load(call);
            let result = runtime.block_on(view.answer(channel, call.get("payload")));
            ours.push(json!({
                "result": result,
                "supervisor": supervisor.0.asked.borrow().clone(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
                "dispatched": doors.dispatched.borrow().clone(),
                "read": doors.read.borrow().clone(),
            }));
            theirs.push(recorded(call));
            calls_made += 1;
        }
        assist_view::set_installed(None);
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
    let mut expected: Vec<String> = recording["channels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    expected.sort_unstable();
    assert_eq!(
        seen.into_iter().collect::<Vec<_>>(),
        expected,
        "every card channel is recorded"
    );
    assert!(calls_made > 100, "a recording of {calls_made} calls");
}
