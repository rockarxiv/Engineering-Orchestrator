//! The assistant's and a module's scenario chat's channels that stop a turn or remove a chat
//! (rust/eo-core/src/core/channels/conversations.rs, rust/W7D.md S13b), and the trial discard the backend's
//! own handlers ask of the core, against what the TypeScript does, recorded by
//! `apps/desktop/src/main/shell/ported.assistChannels.test.ts`.
//!
//! As `core_channels.rs` replays S13a's: each case's rows loaded into a migrated database, each
//! call answered by the Rust handlers with the clock where the recording stopped it, the running
//! supervisor and the doors (the rooms' `assist.*` and `scenario.*`, the pack's `items.*`)
//! answered from the call's own tables — every question the Rust asks must be the one the
//! TypeScript asked, in order, with the same arguments — and the answer, the announcements, the
//! pushes and every table after must be the TypeScript's. A door asked to announce (`assist.view`
//! with `announce`) pushes as the backend's does; a door the recording has throwing
//! (`{ "$threw": … }`) throws.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::channels::{self, Channels};
use eo_shell::core::store::{Announce, Fired, Recorder, Store, Thrown};
use eo_shell::core::supervisor::seams::{LocalFuture, Pack};
use eo_shell::core::supervisor::side_call_slots::AbortSignal;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, Table, minted, strings};

/// The supervisor these channels reach: they stop runs and nudge the scheduler, nothing else.
#[derive(Default)]
struct Supervisor(Table);

impl LiveSupervisor for Supervisor {
    fn cancel_run(&self, run_id: &str, cancellation: Option<&str>) {
        let mut args = vec![json!(run_id)];
        args.extend(cancellation.map(|cancellation| json!(cancellation)));
        self.0.ask("cancelRun", args, false);
    }
    fn pause(&self, _: bool) {
        panic!("an assistant channel paused the supervisor")
    }
    fn resume(&self) {
        panic!("an assistant channel resumed the supervisor")
    }
    fn is_paused(&self) -> bool {
        panic!("an assistant channel asked whether the supervisor is paused")
    }
    fn active_run_count(&self) -> f64 {
        panic!("an assistant channel counted the active runs")
    }
    fn finishing_run_count(&self) -> f64 {
        panic!("an assistant channel counted the finishing runs")
    }
    fn item_lock_held(&self, _: &str) -> bool {
        panic!("an assistant channel asked the item lock")
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        panic!("an assistant channel asked why an item waits")
    }
    fn notify_state_change(&self, promptly: Option<bool>) {
        let args = promptly
            .map(|promptly| vec![json!({ "promptly": promptly })])
            .unwrap_or_default();
        self.0.ask("notifyStateChange", args, false);
    }
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        panic!("an assistant channel asked the consolidator")
    }
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        panic!("an assistant channel asked the consolidator")
    }
}

/// The doors, answered from the call's own table, each question named `kind.method`.
struct Doors {
    table: Table,
    pushed: Arc<Pushed>,
}

impl Pack for Doors {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        _: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        assert!(
            matches!(kind, "assist" | "scenario" | "items"),
            "an assistant channel asked the pack's {kind}.{method}"
        );
        let function = format!("{kind}.{method}");
        let announce = (function == "assist.view")
            .then(|| args.get("announce").cloned())
            .flatten();
        let answer = self.table.ask(&function, vec![args], true);
        let outcome = match answer.get("$threw") {
            Some(threw) => Err(threw.as_str().unwrap_or_default().to_owned()),
            None => {
                if let Some(announce) = announce {
                    self.pushed.push("items:changed", announce);
                }
                Ok(answer)
            }
        };
        Box::pin(std::future::ready(outcome))
    }
}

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
fn the_assistants_core_channels_answer_write_push_and_ask_as_the_typescript_handlers_do() {
    let recording = common::fixture("ported-assist-channels.json");
    let named: BTreeSet<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for channel in &named {
        assert!(
            channels::CHANNELS.contains(channel),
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
                Arc::clone(&pushed) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let recorder = Rc::new(Recorder::default());
        let store = Store::new(
            Arc::clone(&writer),
            Rc::clone(&recorder) as Rc<dyn Announce>,
        );
        let supervisor = Rc::new(Supervisor::default());
        let doors = Rc::new(Doors {
            table: Table::default(),
            pushed: Arc::clone(&pushed),
        });
        let handlers = Channels::new(store, Rc::clone(&supervisor) as Rc<dyn LiveSupervisor>)
            .with_pack(Rc::clone(&doors) as Rc<dyn Pack>);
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
            doors.table.load(
                &call["pack"]
                    .as_array()
                    .map(|asked| Value::Array(asked.clone()))
                    .unwrap_or_default(),
            );
            let result = if channel == "discardTrial" {
                let trial = call["payload"]["trialPipelineId"]
                    .as_str()
                    .expect("a trial")
                    .to_owned();
                match runtime.block_on(handlers.discard_trial(trial)) {
                    Ok(answer) => answer,
                    Err(Thrown(error)) => json!({ "threw": error }),
                }
            } else {
                runtime.block_on(
                    handlers
                        .answer_later(channel, call.get("payload"))
                        .unwrap_or_else(|| panic!("{channel} is not answered here")),
                )
            };
            let fired = recorder.take();
            ours.push(json!({
                "result": result,
                "supervisor": supervisor.0.asked.borrow().clone(),
                "pack": doors.table.asked.borrow().clone(),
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
    let mut ported: Vec<&str> = named.iter().copied().collect();
    ported.push("discardTrial");
    ported.sort_unstable();
    assert_eq!(
        seen.iter().map(String::as_str).collect::<Vec<_>>(),
        ported,
        "every channel this slice ports is recorded, and the discard"
    );
    assert!(calls_made > 50, "a recording of {calls_made} calls");
}
