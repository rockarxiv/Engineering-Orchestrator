//! `createModuleTestRunner` (`modules/moduleTestRunner.ts`, EO-352): one queue of test runs for
//! the core, one run at a time across every module, keeping each module's stored result about
//! what is saved now.
//!
//! A run asked for while the same module's is queued and not yet started joins it; one asked for
//! while it runs queues behind it, since the run in progress may be about code that has changed.
//! `schedule` skips what the stored result is already about, unless forced. The queue is worked
//! by one task on the core's thread, which holds the core busy while it works (`Core::busy`), so
//! the harness does not take a run in progress for a quiet core.
//!
//! Two departures. The core has no `dispose`: EO's quit ends the host's process as it ends every
//! other, so "EO is shutting down." is never answered here. And Node's runner, which the
//! assistant's Approve-and-publish (`assist:approveAndPublish`) and the scenario chat still use,
//! is a second queue beside this one until they move: a module's runs from both may overlap.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::core::actor::Core;
use crate::core::jobs::run_module::Launcher;
use crate::core::jobs::run_module_tests::run_module_tests;
use crate::core::repo::module_writes::{module_row, module_tests, store_module_test_result};
use crate::core::roles::module_reads::module_test_fingerprint;
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::supervisor::seams::LocalFuture;
use crate::core::timers::Timers;

/// One module's run waiting its turn, and who waits on its answer.
struct Queued {
    module_id: String,
    waiting: Vec<oneshot::Sender<Value>>,
}

/// The core's module test runner.
pub struct ModuleTests {
    store: Rc<Store>,
    launcher: Option<Launcher>,
    timers: Arc<dyn Timers>,
    core: Option<Weak<Core>>,
    queue: RefCell<VecDeque<Queued>>,
    working: std::cell::Cell<bool>,
    me: Weak<ModuleTests>,
}

fn problem(problem: &str) -> Value {
    json!({ "run": null, "problem": problem })
}

impl ModuleTests {
    /// A runner on `launcher`, or one that answers every run with the module host's absence.
    pub fn new(
        store: Rc<Store>,
        launcher: Option<Launcher>,
        timers: Arc<dyn Timers>,
        core: Option<Weak<Core>>,
    ) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            store,
            launcher,
            timers,
            core,
            queue: RefCell::new(VecDeque::new()),
            working: std::cell::Cell::new(false),
            me: me.clone(),
        })
    }

    /// `run(moduleId)`: the module's tests run in the queue, and their answer.
    pub fn run(&self, module_id: &str) -> LocalFuture<Value> {
        let (answer, answered) = oneshot::channel();
        self.enqueue(module_id, Some(answer));
        Box::pin(async move {
            answered
                .await
                .unwrap_or_else(|_| problem("The test run ended without an answer."))
        })
    }

    /// `schedule(moduleId, { force })`: a run in the background where what is saved is not what
    /// the stored result is about, or always where forced.
    pub fn schedule(&self, module_id: &str, force: bool) -> Outcome<()> {
        if self.launcher.is_none() {
            return Ok(());
        }
        let due = self.store.read(|connection| {
            let Some(module) = module_row(connection, module_id)? else {
                return Ok(false);
            };
            if !module["archivedAt"].is_null() {
                return Ok(false);
            }
            if force {
                return Ok(true);
            }
            let stored = crate::core::store::sql::first(
                connection,
                "SELECT fingerprint FROM module_test_results WHERE module_test_results.module_id = ?1",
                &[crate::core::store::sql::bound(module_id)],
            )?;
            let current = module_test_fingerprint(&module, &module_tests(connection, module_id)?);
            Ok(stored.is_none_or(|stored| crate::core::store::sql::text(&stored[0]) != Some(current)))
        })?;
        if due {
            self.enqueue(module_id, None);
        }
        Ok(())
    }

    /// `enqueue(moduleId)`: joins the module's run that has not started, or queues one.
    fn enqueue(&self, module_id: &str, answer: Option<oneshot::Sender<Value>>) {
        {
            let mut queue = self.queue.borrow_mut();
            match queue
                .iter_mut()
                .find(|queued| queued.module_id == module_id)
            {
                Some(queued) => queued.waiting.extend(answer),
                None => queue.push_back(Queued {
                    module_id: module_id.to_owned(),
                    waiting: answer.into_iter().collect(),
                }),
            }
        }
        if self.working.replace(true) {
            return;
        }
        let Some(me) = self.me.upgrade() else {
            return;
        };
        let busy = self
            .core
            .as_ref()
            .and_then(Weak::upgrade)
            .map(|core| core.busy());
        tokio::task::spawn_local(async move {
            let _busy = busy;
            loop {
                let next = me.queue.borrow_mut().pop_front();
                let Some(next) = next else { break };
                let answer = match me.execute(&next.module_id).await {
                    Ok(answer) => answer,
                    Err(Thrown(message)) => problem(&message),
                };
                for waiting in next.waiting {
                    let _ = waiting.send(answer.clone());
                }
            }
            me.working.set(false);
        });
    }

    /// `execute(moduleId)`: the run, stored against what it was taken from.
    async fn execute(&self, module_id: &str) -> Outcome<Value> {
        let Some(launcher) = &self.launcher else {
            return Ok(problem("The module host is not available in this build."));
        };
        let found = self.store.read(|connection| {
            let Some(module) = module_row(connection, module_id)? else {
                return Ok(None);
            };
            let tests = module_tests(connection, module_id)?;
            Ok(Some((module, tests)))
        })?;
        let Some((module, tests)) = found else {
            return Ok(problem("That module no longer exists."));
        };
        let fingerprint = module_test_fingerprint(&module, &tests);
        let store = Rc::clone(&self.store);
        let run = run_module_tests(
            launcher,
            &module,
            &tests,
            None,
            Arc::clone(&self.timers),
            Rc::new(move || store.now()),
        )
        .await;
        let stored = self.store.write(|connection| {
            if module_row(connection, module_id)?.is_none() {
                return Ok(false);
            }
            store_module_test_result(connection, module_id, &fingerprint, &run)?;
            Ok(true)
        })?;
        if !stored {
            return Ok(problem("That module no longer exists."));
        }
        // `onStored`: the configuration screen's lists read the stored result.
        self.store.push("config:changed", json!({}));
        Ok(json!({ "run": run, "fingerprint": fingerprint, "problem": null }))
    }
}
