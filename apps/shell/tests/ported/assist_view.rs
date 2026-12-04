//! The assistant's view (rust/eo-core/src/core/roles/conversation_view.rs and
//! rust/eo-core/src/core/channels/assist_view.rs, rust/W8.md C8a) against what the TypeScript
//! does, recorded by `apps/desktop/src/main/shell/ported.assistView.test.ts`.
//!
//! Each case's rows loaded into a migrated database, the core's view installed on this thread as
//! the host installs it where no backend is spawned, and each call answered with the clock where
//! the recording stopped it: C8a's own channels by the view, S13b's (`assist:send`, `assist:stop`,
//! `assist:clear`, `assist:remove`, `scenario:send`, `scenario:clear`) by the core's channels,
//! whose doors the view now answers, and `itemsChanged` as a writer's push. Every push is heard by
//! the watcher before it is recorded, as `watchAssistDeltas` hears it before the recorder's
//! bridge. The answer, the questions asked of the supervisor, the pushes and every table after
//! must be the TypeScript's.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::assist_view::{self, AssistView};
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::channels::{self, Channels};
use eo_shell::core::roles::conversation_view::NoDrafts;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::core::supervisor::seams::{LocalFuture, Pack};
use eo_shell::core::supervisor::side_call_slots::AbortSignal;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, Table, minted, strings};

/// The supervisor the view's channels reach: they stop runs and nudge the scheduler, and have no
/// attachment store (the recording sends no files).
#[derive(Default)]
struct Supervisor(Table);

impl LiveSupervisor for Supervisor {
    fn cancel_run(&self, run_id: &str, cancellation: Option<&str>) {
        let mut args = vec![json!(run_id)];
        args.extend(cancellation.map(|cancellation| json!(cancellation)));
        self.0.ask("cancelRun", args, false);
    }
    fn pause(&self, _: bool) {
        panic!("the assistant's view paused the supervisor")
    }
    fn resume(&self) {
        panic!("the assistant's view resumed the supervisor")
    }
    fn is_paused(&self) -> bool {
        panic!("the assistant's view asked whether the supervisor is paused")
    }
    fn active_run_count(&self) -> f64 {
        panic!("the assistant's view counted the active runs")
    }
    fn finishing_run_count(&self) -> f64 {
        panic!("the assistant's view counted the finishing runs")
    }
    fn item_lock_held(&self, _: &str) -> bool {
        panic!("the assistant's view asked the item lock")
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        panic!("the assistant's view asked why an item waits")
    }
    fn notify_state_change(&self, promptly: Option<bool>) {
        let args = promptly
            .map(|promptly| vec![json!({ "promptly": promptly })])
            .unwrap_or_default();
        self.0.ask("notifyStateChange", args, false);
    }
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        panic!("the assistant's view asked the consolidator")
    }
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        panic!("the assistant's view asked the consolidator")
    }
    fn attachments(&self) -> Option<Rc<eo_shell::core::supervisor::run_attachments::RunFileStore>> {
        None
    }
}

/// The pack a removed chat asks about its checkouts: none held. A room's door asked of it fails
/// the replay, since the view answers those.
struct NoCheckouts;

impl Pack for NoCheckouts {
    fn call(
        &self,
        kind: &str,
        method: &str,
        _: Value,
        _: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        let answer = match (kind, method) {
            ("items", "heldWorktrees") => json!([]),
            ("items", "releaseReferenceCheckouts") => Value::Null,
            _ => panic!("the assistant's view asked the pack's {kind}.{method}"),
        };
        Box::pin(std::future::ready(Ok(answer)))
    }
}

/// The pushes, each heard by the watcher first, as `watchAssistDeltas` hears it.
struct Watched(Arc<Pushed>);

impl Pusher for Watched {
    fn push(&self, channel: &str, payload: Value) {
        assert_eq!(
            assist_view::heard_here(channel, &payload),
            None,
            "the watcher could not answer {channel} where it was pushed"
        );
        self.0.push(channel, payload);
    }
    fn effect(&self, effect: Value) {
        self.0.effect(effect);
    }
    fn ask(&self, question: &str, args: Value) -> eo_shell::ported::write::Asked {
        self.0.ask(question, args)
    }
    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        self.0.forward(request)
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
fn the_assistants_view_answers_writes_pushes_and_asks_as_the_typescript_does() {
    let recording = common::fixture("ported-assist-view.json");
    for channel in recording["channels"].as_array().expect("channels") {
        let channel = channel.as_str().unwrap_or_default();
        assert!(
            assist_view::CHANNELS.contains(&channel),
            "{channel} is recorded and not answered by the view"
        );
    }
    for channel in recording["doors"].as_array().expect("doors") {
        let channel = channel.as_str().unwrap_or_default();
        assert!(
            channels::CHANNELS.contains(&channel),
            "{channel} is recorded and not answered by the core"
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
                Arc::new(Watched(Arc::clone(&pushed))) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let store = || {
            Store::new(
                Arc::clone(&writer),
                Rc::new(Recorder::default()) as Rc<dyn Announce>,
            )
        };
        let supervisor = Rc::new(Supervisor::default());
        let handlers = Channels::new(store(), Rc::clone(&supervisor) as Rc<dyn LiveSupervisor>)
            .with_pack(Rc::new(NoCheckouts) as Rc<dyn Pack>);
        let view = Rc::new(AssistView::new(
            std::rc::Weak::new(),
            Arc::new(|| true),
            Rc::new(store()),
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
            supervisor.0.load(&json!([]));
            let result = if channel == "itemsChanged" {
                writer.push("items:changed", call["payload"].clone());
                Value::Null
            } else if assist_view::CHANNELS.contains(&channel) {
                runtime.block_on(view.answer(channel, call.get("payload")))
            } else {
                runtime.block_on(
                    handlers
                        .answer_later(channel, call.get("payload"))
                        .unwrap_or_else(|| panic!("{channel} is not answered here")),
                )
            };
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
        .chain(recording["doors"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    expected.push("itemsChanged".into());
    expected.sort_unstable();
    assert_eq!(
        seen.into_iter().collect::<Vec<_>>(),
        expected,
        "every channel this slice ports is recorded"
    );
    assert!(calls_made > 40, "a recording of {calls_made} calls");
}
