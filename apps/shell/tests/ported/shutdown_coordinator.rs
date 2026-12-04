//! The core's quit (rust/W8.md D1, `eo_core::core::quit`) against what the TypeScript does
//! (`ported-shutdown-coordinator.json`, recorded by
//! apps/desktop/src/main/shell/ported.shutdownCoordinator.test.ts).
//!
//! Each **script** drives a [`Coordinator`] inside a `LocalSet`, as the core runs it: close
//! requests with a close event or without one, the dialog answered or failing, the engine going
//! idle and its shutdown finishing, the active runs changing, and *Restart and update* pressed
//! ([`quit::install_update`] on the coordinator's own request). After every step the tasks it woke
//! are let run, and the calls the coordinator made on its seams, in order, what the step returned,
//! the coordinator's state and whether a restart into the update is still asked for must be the
//! TypeScript's. The quit is [`quit::quit_or_install`] and *Keep EO open* withdraws the request,
//! as `startMain` wires them.
//!
//! Beside them: the question, what each answer to it means, and what each quit does by what is
//! staged and whether a restart was asked for.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use eo_shell::core::quit::{
    self, Choice, Coordinator, InstallRequest, Seams, StagedUpdate, choice_of,
};
use eo_shell::core::supervisor::seams::LocalFuture;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::common;

/// The coordinator's seams, scripted: every call logged, every wait held until the script lets
/// it go.
struct Scripted {
    log: RefCell<Vec<String>>,
    runs: Cell<usize>,
    dialogs: RefCell<VecDeque<oneshot::Sender<Result<Choice, String>>>>,
    idle: RefCell<Vec<oneshot::Sender<()>>>,
    shutdowns: RefCell<Vec<oneshot::Sender<()>>>,
    /// Whether the updater has a download staged; `None` when there is no updater.
    staged: Option<bool>,
    request: InstallRequest,
}

impl Scripted {
    fn said(&self, what: &str) {
        self.log.borrow_mut().push(what.to_owned());
    }

    fn held(waiting: &RefCell<Vec<oneshot::Sender<()>>>) -> LocalFuture<()> {
        let (let_go, held) = oneshot::channel();
        waiting.borrow_mut().push(let_go);
        Box::pin(async move {
            let _ = held.await;
        })
    }
}

/// The updater as the script has it.
struct Updater<'a>(&'a Scripted);

impl StagedUpdate for Updater<'_> {
    fn is_staged(&self) -> bool {
        self.0.staged == Some(true)
    }

    fn install_staged(&self) {
        self.0.said("installStaged");
    }
}

fn controller(scripted: &Scripted) -> Option<Updater<'_>> {
    scripted.staged.map(|_| Updater(scripted))
}

impl Seams for Scripted {
    fn active_run_count(&self) -> usize {
        self.said("activeRunCount");
        self.runs.get()
    }

    fn begin_close(&self, cancel_running: bool) {
        self.said(if cancel_running {
            "beginClose cancelRunning"
        } else {
            "beginClose"
        });
    }

    fn wait_for_idle(&self) -> LocalFuture<()> {
        self.said("waitForIdle");
        Self::held(&self.idle)
    }

    fn shutdown(&self) -> LocalFuture<()> {
        self.said("shutdown");
        Self::held(&self.shutdowns)
    }

    fn show_active_runs_dialog(&self) -> LocalFuture<Result<Choice, String>> {
        self.said("showActiveRunsDialog");
        let (answer, answered) = oneshot::channel();
        self.dialogs.borrow_mut().push_back(answer);
        Box::pin(async move {
            answered
                .await
                .unwrap_or_else(|_| Err("never answered".into()))
        })
    }

    fn persist_pause(&self) {
        self.said("persistPause");
    }

    fn stop_background_services(&self) {
        self.said("stopBackgroundServices");
    }

    fn quit(&self) {
        let updater = controller(self);
        quit::quit_or_install(
            updater.as_ref().map(|updater| updater as &dyn StagedUpdate),
            &self.request,
            || self.said("quit"),
        );
    }

    fn on_stay_open(&self) {
        self.said("onStayOpen");
        self.request.withdraw();
    }
}

/// Every task the last step woke has run.
async fn flush() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

async fn replay(case: &Value) {
    let name = case["name"].as_str().expect("name");
    let scripted = Rc::new(Scripted {
        log: RefCell::new(Vec::new()),
        runs: Cell::new(case["runs"].as_u64().expect("runs") as usize),
        dialogs: RefCell::new(VecDeque::new()),
        idle: RefCell::new(Vec::new()),
        shutdowns: RefCell::new(Vec::new()),
        staged: case["staged"].as_bool(),
        request: InstallRequest::default(),
    });
    let coordinator = Coordinator::new(Rc::clone(&scripted) as Rc<dyn Seams>);
    for (index, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
        let op = &step["op"];
        let returned = match op["do"].as_str().expect("do") {
            "requestClose" => {
                let prevent = || scripted.said("preventDefault");
                let event: Option<&dyn Fn()> = if op["event"] == json!(true) {
                    Some(&prevent)
                } else {
                    None
                };
                json!(coordinator.request_close(event))
            }
            "runs" => {
                scripted
                    .runs
                    .set(op["count"].as_u64().expect("count") as usize);
                Value::Null
            }
            "dialog" => {
                let answer = op["answer"].as_str().expect("answer");
                let waiting = scripted
                    .dialogs
                    .borrow_mut()
                    .pop_front()
                    .unwrap_or_else(|| panic!("{name}: no dialog is waiting"));
                let _ = waiting.send(match answer {
                    "throws" => Err("the dialog could not be shown".into()),
                    named => Ok(Choice::named(named).expect("a choice")),
                });
                Value::Null
            }
            "idle" => {
                for let_go in scripted.idle.borrow_mut().drain(..) {
                    let _ = let_go.send(());
                }
                Value::Null
            }
            "shutdown" => {
                for let_go in scripted.shutdowns.borrow_mut().drain(..) {
                    let _ = let_go.send(());
                }
                Value::Null
            }
            "install" => {
                let updater = controller(&scripted);
                quit::install_update(
                    updater.as_ref().map(|updater| updater as &dyn StagedUpdate),
                    &scripted.request,
                    || coordinator.request_close(None),
                )
            }
            other => panic!("{name}: no step {other}"),
        };
        flush().await;
        let log = std::mem::take(&mut *scripted.log.borrow_mut());
        let at = format!("{name}, step {index} ({op})");
        assert_eq!(returned, step["returned"], "{at}: returned");
        assert_eq!(json!(log), step["log"], "{at}: the calls made");
        assert_eq!(
            coordinator.state().name(),
            step["state"].as_str().expect("state"),
            "{at}: the state"
        );
        assert_eq!(
            json!(scripted.request.is_requested()),
            step["installRequested"],
            "{at}: the install request"
        );
    }
}

#[test]
fn every_close_makes_the_calls_the_typescripts_coordinator_makes() {
    let recorded = common::fixture("ported-shutdown-coordinator.json");
    let cases = recorded["coordinator"].as_array().expect("coordinator");
    assert!(cases.len() >= 10, "{} cases", cases.len());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let local = tokio::task::LocalSet::new();
    local.block_on(&runtime, async {
        for case in cases {
            replay(case).await;
        }
    });
}

#[test]
fn the_question_its_answers_and_each_quit_are_the_typescripts() {
    let recorded = common::fixture("ported-shutdown-coordinator.json");
    assert_eq!(quit::question(), recorded["question"]);
    for case in recorded["choices"].as_array().expect("choices") {
        assert_eq!(
            choice_of(case["chosen"].as_i64()).name(),
            case["choice"].as_str().expect("choice"),
            "{case}"
        );
    }
    for case in recorded["quits"].as_array().expect("quits") {
        let did = RefCell::new(Vec::<String>::new());
        struct Staged<'a>(bool, &'a RefCell<Vec<String>>);
        impl StagedUpdate for Staged<'_> {
            fn is_staged(&self) -> bool {
                self.0
            }
            fn install_staged(&self) {
                self.1.borrow_mut().push("installStaged".into());
            }
        }
        let staged = case["staged"].as_bool().map(|staged| Staged(staged, &did));
        let request = InstallRequest::default();
        if case["requested"] == json!(true) {
            request.request();
        }
        quit::quit_or_install(
            staged.as_ref().map(|staged| staged as &dyn StagedUpdate),
            &request,
            || did.borrow_mut().push("quit".into()),
        );
        assert_eq!(json!(did.into_inner()), case["did"], "{case}");
    }
}
