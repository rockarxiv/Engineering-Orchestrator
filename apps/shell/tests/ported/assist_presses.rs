//! The assistant's presses (rust/eo-core/src/core/channels/assist_presses.rs and what it reaches
//! in `core::trials`, rust/W8.md C8b) against what the TypeScript does, recorded by
//! `apps/desktop/src/main/shell/ported.assistPresses.test.ts`.
//!
//! Each case's rows loaded into a migrated database, the core's view installed on this thread as
//! the host installs it where no backend is spawned, and each press answered by it with the clock
//! where the recording stopped it, the running supervisor answered from the call's own table.
//! The answer, the questions asked of the supervisor (with what it answered), the pushes and
//! every table after must be the TypeScript's.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::assist_presses;
use eo_shell::core::channels::assist_view::{self, AssistView};
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::roles::conversation_view::NoDrafts;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, Table, minted, strings};

/// The supervisor the presses reach: a warm backend started, a suggested reply passed on or not,
/// and the scheduler nudged, each answered from the call's table.
#[derive(Default)]
struct Supervisor(Table);

impl LiveSupervisor for Supervisor {
    fn cancel_run(&self, _: &str, _: Option<&str>) {
        panic!("the assistant's presses cancelled a run")
    }
    fn pause(&self, _: bool) {
        panic!("the assistant's presses paused the supervisor")
    }
    fn resume(&self) {
        panic!("the assistant's presses resumed the supervisor")
    }
    fn is_paused(&self) -> bool {
        panic!("the assistant's presses asked whether the supervisor is paused")
    }
    fn active_run_count(&self) -> f64 {
        panic!("the assistant's presses counted the active runs")
    }
    fn finishing_run_count(&self) -> f64 {
        panic!("the assistant's presses counted the finishing runs")
    }
    fn item_lock_held(&self, _: &str) -> bool {
        panic!("the assistant's presses asked the item lock")
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        panic!("the assistant's presses asked why an item waits")
    }
    fn notify_state_change(&self, promptly: Option<bool>) {
        let args = promptly
            .map(|promptly| vec![json!({ "promptly": promptly })])
            .unwrap_or_default();
        self.0.ask("notifyStateChange", args, false);
    }
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        panic!("the assistant's presses asked the consolidator")
    }
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        panic!("the assistant's presses asked the consolidator")
    }
    fn prewarm_conversation(
        &self,
        item_id: &str,
        agent_id: &str,
    ) -> LocalFuture<Result<bool, String>> {
        let warming = self.0.ask(
            "prewarmConversation",
            vec![json!(item_id), json!(agent_id)],
            true,
        );
        Box::pin(std::future::ready(Ok(warming == Value::Bool(true))))
    }
    fn suggested_reply_made(&self, conversation_id: &str, run_id: &str) -> bool {
        self.0.ask(
            "suggestedReplyMade",
            vec![json!(conversation_id), json!(run_id)],
            true,
        ) == Value::Bool(true)
    }
    fn attachments(&self) -> Option<Rc<eo_shell::core::supervisor::run_attachments::RunFileStore>> {
        None
    }
}

fn recorded(call: &Value) -> Value {
    json!({
        "result": call["result"],
        "supervisor": call["supervisor"],
        "pushes": call["pushes"],
    })
}

#[test]
fn the_assistants_presses_answer_write_push_and_ask_as_the_typescript_does() {
    let recording = common::fixture("ported-assist-presses.json");
    for channel in recording["channels"].as_array().expect("channels") {
        let channel = channel.as_str().unwrap_or_default();
        assert!(
            assist_presses::CHANNELS.contains(&channel),
            "{channel} is recorded and not answered by the presses"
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
            let result = runtime.block_on(view.answer(channel, call.get("payload")));
            ours.push(json!({
                "result": result,
                "supervisor": supervisor.0.asked.borrow().clone(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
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
        "every press this slice ports is recorded"
    );
    assert!(calls_made > 30, "a recording of {calls_made} calls");
}
