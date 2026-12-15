//! The trial's test-fix loop (rust/eo-core/src/core/trials/design.rs' `continue_trial_loop`, and
//! what it reaches in `making.rs` and `save.rs`, rust/W8.md LC-1) against what the TypeScript
//! does, recorded by `apps/desktop/src/main/shell/ported.trialLoop.test.ts`.
//!
//! Each case's rows loaded into a migrated database, and its steps taken in order: Approve design
//! pressed through the core's view, each later assistant turn's rows written as the recording
//! wrote them, and each continuation handed to the loop as the developer pack's `onRunSucceeded`
//! hands it, the clock where the recording stopped it; and before a turn's rows, the question the
//! supervisor asks while it is open (`proposed_trial_problem`, rust/W8.md LE-2). The answer, the
//! nudges the engine was asked for, the pushes and every table after must be the TypeScript's.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::assist_view::{self, AssistView};
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::repo::StoreUnported;
use eo_shell::core::roles::conversation_view::NoDrafts;
use eo_shell::core::store::{Announce, Outcome, Recorder, Store};
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::core::trials::design::{continue_trial_loop, proposed_trial_problem};
use eo_shell::core::unported::{Deps, Unported};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, minted, strings};

/// The engine the loop reaches: asked for nothing but a nudge to the scheduler, each one kept.
#[derive(Default)]
struct Supervisor(RefCell<Vec<Value>>);

impl Supervisor {
    fn nudged(&self) {
        self.0
            .borrow_mut()
            .push(json!({ "fn": "notifyStateChange", "args": [] }));
    }
}

impl LiveSupervisor for Supervisor {
    fn cancel_run(&self, _: &str, _: Option<&str>) {
        panic!("the trial loop cancelled a run")
    }
    fn pause(&self, _: bool) {
        panic!("the trial loop paused the supervisor")
    }
    fn resume(&self) {
        panic!("the trial loop resumed the supervisor")
    }
    fn is_paused(&self) -> bool {
        panic!("the trial loop asked whether the supervisor is paused")
    }
    fn active_run_count(&self) -> f64 {
        panic!("the trial loop counted the active runs")
    }
    fn finishing_run_count(&self) -> f64 {
        panic!("the trial loop counted the finishing runs")
    }
    fn item_lock_held(&self, _: &str) -> bool {
        panic!("the trial loop asked the item lock")
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        panic!("the trial loop asked why an item waits")
    }
    fn notify_state_change(&self, promptly: Option<bool>) {
        assert_eq!(promptly, None, "the trial loop nudged promptly");
        self.nudged();
    }
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        panic!("the trial loop asked the consolidator")
    }
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        panic!("the trial loop asked the consolidator")
    }
    fn prewarm_conversation(&self, _: &str, _: &str) -> LocalFuture<Result<bool, String>> {
        panic!("the trial loop warmed a backend")
    }
    fn suggested_reply_made(&self, _: &str, _: &str) -> bool {
        panic!("the trial loop asked after a suggested reply")
    }
    fn attachments(&self) -> Option<Rc<eo_shell::core::supervisor::run_attachments::RunFileStore>> {
        None
    }
}

/// `trialLoopDeps(db).engine`, as the pack's completion reaches it: the nudge, and nothing else.
struct Engine<'a>(&'a Supervisor);

impl Unported for Engine<'_> {
    fn call(&self, function: &str, _: Vec<Value>) -> Outcome<Value> {
        assert_eq!(
            function, "engine.notifyStateChange",
            "the trial loop asked the backend"
        );
        self.0.nudged();
        Ok(Value::Null)
    }
}

/// A trial copy's slug ends in the last eight of its own id (`forkModuleForTrial`): checked here,
/// and named by the id so the copy's minted name stands for both.
fn slugs_by_id(after: &Value) -> Value {
    let mut after = after.clone();
    for module in after["modules"].as_array_mut().into_iter().flatten() {
        let id = module["id"].as_str().unwrap_or_default().to_owned();
        let Some(slug) = module["slug"].as_str() else {
            continue;
        };
        if let Some((name, tail)) = slug.rsplit_once("-trial-") {
            assert!(
                id.ends_with(tail),
                "the trial copy {slug} is not named by its id {id}"
            );
            module["slug"] = json!(format!("{name}-trial-{id}"));
        }
    }
    after
}

#[test]
fn the_trial_loop_answers_writes_pushes_and_asks_as_the_typescript_does() {
    let recording = common::fixture("ported-trial-loop.json");
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut loops = 0;
    let mut problems = 0;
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
        let store = Rc::new(Store::new(
            Arc::clone(&writer),
            Rc::new(Recorder::default()) as Rc<dyn Announce>,
        ));
        let supervisor = Rc::new(Supervisor::default());
        let view = Rc::new(AssistView::new(
            std::rc::Weak::new(),
            Arc::new(|| true),
            Rc::clone(&store),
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
        for step in case["steps"].as_array().expect("steps") {
            match step["do"].as_str().expect("a step") {
                "turn" => {
                    strings(&step["rows"], &mut known);
                    writer
                        .write(|transaction| {
                            common::append(transaction, &step["rows"]);
                            Ok(())
                        })
                        .expect("the turn's rows");
                    continue;
                }
                "sql" => {
                    writer
                        .write(|transaction| {
                            for statement in step["statements"].as_array().expect("statements") {
                                transaction.execute_batch(statement.as_str().expect("sql"))?;
                            }
                            Ok(())
                        })
                        .expect("the statements");
                    continue;
                }
                _ => {}
            }
            clock.set(step["now"].as_i64().expect("now"));
            supervisor.0.borrow_mut().clear();
            let result = if step["do"] == "problem" {
                // `proposedTrialProblem` while the turn is open (rust/W8.md LE-2): its run written
                // as running, asked, and taken away again, as the recording did.
                strings(&step["rows"], &mut known);
                strings(&step["value"], &mut known);
                writer
                    .write(|transaction| {
                        common::append(transaction, &step["rows"]);
                        Ok(())
                    })
                    .expect("the open run");
                let engine = Engine(&supervisor);
                let unported = StoreUnported::new(&store, &engine);
                let deps = Deps::new(&store, &unported);
                let conversation = deps
                    .get_item(step["conversationId"].as_str().expect("a conversation"))
                    .expect("the conversation")
                    .expect("a conversation");
                let problem = proposed_trial_problem(
                    deps,
                    &conversation,
                    step["runId"].as_str().expect("a run"),
                    &step["value"],
                )
                .unwrap_or_else(|thrown| panic!("{what}: the problem threw {}", thrown.0));
                writer
                    .write(|transaction| {
                        transaction.execute(
                            "DELETE FROM runs WHERE id = ?1",
                            [step["runId"].as_str().expect("a run")],
                        )?;
                        Ok(())
                    })
                    .expect("the open run taken away");
                problems += 1;
                problem.map_or(Value::Null, Value::String)
            } else if step["do"] == "press" {
                strings(&step["payload"], &mut known);
                let channel = step["channel"].as_str().expect("channel");
                runtime.block_on(view.answer(channel, Some(&step["payload"])))
            } else {
                strings(&step["cards"], &mut known);
                let engine = Engine(&supervisor);
                let unported = StoreUnported::new(&store, &engine);
                let deps = Deps::new(&store, &unported);
                let conversation = deps
                    .get_item(step["conversationId"].as_str().expect("a conversation"))
                    .expect("the conversation")
                    .expect("a conversation");
                continue_trial_loop(
                    deps,
                    &conversation,
                    step["cards"].as_array().expect("cards"),
                )
                .unwrap_or_else(|thrown| panic!("{what}: the loop threw {}", thrown.0));
                loops += 1;
                Value::Null
            };
            ours.push(json!({
                "result": result,
                "engine": supervisor.0.borrow().clone(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
            }));
            theirs.push(json!({
                "result": step["result"],
                "engine": step["engine"],
                "pushes": step["pushes"],
            }));
        }
        assist_view::set_installed(None);
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
        let mut our_names = Vec::new();
        let mut their_names = Vec::new();
        let ours = minted(
            &json!({ "steps": ours, "after": slugs_by_id(&after) }),
            &known,
            &mut our_names,
        );
        let theirs = minted(
            &json!({ "steps": theirs, "after": slugs_by_id(&case["after"]) }),
            &known,
            &mut their_names,
        );
        for (index, (mine, recorded)) in ours["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .zip(theirs["steps"].as_array().expect("steps"))
            .enumerate()
        {
            assert_eq!(mine, recorded, "{what}, step {index}");
        }
        for table in &tables {
            assert_eq!(
                ours["after"][table], theirs["after"][table],
                "{what}: the rows of {table}"
            );
        }
    }
    assert!(loops >= 6, "a recording of {loops} continuations");
    assert!(problems >= 5, "a recording of {problems} open turns asked");
}
