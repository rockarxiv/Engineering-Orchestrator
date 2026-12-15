//! The demo provider under the core (F2): what `providers/demo.test.ts` and the scripted and fake
//! providers' tests hold of it, read through the turns the supervisor reads — a route's thread,
//! its result or its refusal, resume and fork from where a thread got to, and nothing at all for
//! a thread no route started. No line reaches a provider host: the client below has none.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use super::{DemoProvider, DemoScripts};
use crate::core::clock::SystemClock;
use crate::core::ids::Uuidv7;
use crate::core::providers::client::{
    ForkResult, HostTurn, Launch, ProviderHostClient, Seams, TurnError, TurnOptions,
};
use crate::core::providers::seams::{LocalFuture, Unwired};
use crate::core::supervisor::side_call_slots::AbortController;

/// The backend's `demoScriptFor`, as a table: an intake context takes route 0 and its result,
/// anything else the refusal. The pauses asked are kept.
struct Scripts {
    paused: RefCell<Vec<u64>>,
}

impl DemoScripts for Scripts {
    fn script(&self, context: &str) -> LocalFuture<Result<Value, String>> {
        let answer = if context.contains("\"intake\" action") {
            json!({ "index": 0, "result": { "outcome": { "ready": true } }, "throwMessage": null })
        } else {
            json!({ "index": -1, "result": null, "throwMessage": "No coding agent is configured." })
        };
        Box::pin(std::future::ready(Ok(answer)))
    }

    fn sleep(&self, ms: u64) -> LocalFuture<()> {
        self.paused.borrow_mut().push(ms);
        Box::pin(std::future::ready(()))
    }
}

fn demo(delay_ms: Option<f64>) -> (DemoProvider, Rc<Scripts>) {
    let client = ProviderHostClient::new(
        Launch::binary("/nonexistent/eo-provider-host"),
        Seams {
            node: Rc::new(Unwired),
            fence: Rc::new(Unwired),
            ids: Arc::new(Uuidv7),
            clock: Arc::new(SystemClock),
            date_parse: Rc::new(|_: &str| None),
        },
    );
    let scripts = Rc::new(Scripts {
        paused: RefCell::new(Vec::new()),
    });
    (
        DemoProvider::new(
            client.clone(),
            Rc::clone(&scripts) as Rc<dyn DemoScripts>,
            delay_ms,
        ),
        scripts,
    )
}

/// Every event, then how the turn ended (`Ok(())` for a turn that ran out).
async fn read(turn: &HostTurn) -> (Vec<Value>, Result<(), TurnError>) {
    let mut events = Vec::new();
    loop {
        match turn.next_event().await {
            None => return (events, Ok(())),
            Some(Ok(event)) => events.push(event),
            Some(Err(error)) => return (events, Err(error)),
        }
    }
}

fn run(test: impl std::future::Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    tokio::task::LocalSet::new().block_on(&runtime, test);
}

fn intake() -> TurnOptions {
    TurnOptions::of(json!({ "context": "You are asked for the \"intake\" action." }))
}

#[test]
fn a_route_answers_on_its_own_thread_and_the_rest_are_refused() {
    run(async {
        let (demo, scripts) = demo(Some(25.0));
        let turn = demo.start(&intake()).expect("a turn");
        assert!(turn.is_local());
        let (events, ended) = read(&turn).await;
        assert_eq!(
            events,
            [
                json!({ "type": "thread_started", "threadId": "r0:fake-thread-1" }),
                json!({ "type": "result", "data": { "outcome": { "ready": true } } }),
            ]
        );
        assert_eq!(ended, Ok(()));
        assert_eq!(*scripts.paused.borrow(), [25]);

        // A second thread on the same route counts on; another route counts from one.
        let again = demo.start(&intake()).expect("a turn");
        assert_eq!(read(&again).await.0[0]["threadId"], "r0:fake-thread-2");
        let refused = demo
            .start(&TurnOptions::of(
                json!({ "context": "the \"implement\" action" }),
            ))
            .expect("a turn");
        let (events, ended) = read(&refused).await;
        assert_eq!(
            events,
            [json!({ "type": "thread_started", "threadId": "r-1:fake-thread-1" })]
        );
        assert_eq!(
            ended,
            Err(TurnError::Error {
                name: None,
                message: "No coding agent is configured.".into(),
            })
        );
    });
}

#[test]
fn a_thread_resumes_and_forks_from_where_it_got_to() {
    run(async {
        let (demo, scripts) = demo(Some(10.0));
        let turn = demo.start(&intake()).expect("a turn");
        let _ = read(&turn).await;
        // Its one pause is behind it: the result again, at once.
        let resumed = demo
            .resume(
                "r0:fake-thread-1",
                "Please correct it.",
                &TurnOptions::default(),
            )
            .expect("a turn");
        let (events, ended) = read(&resumed).await;
        assert_eq!(
            events,
            [json!({ "type": "result", "data": { "outcome": { "ready": true } } })]
        );
        assert_eq!(ended, Ok(()));
        assert_eq!(*scripts.paused.borrow(), [10]);

        match demo
            .fork("r0:fake-thread-1", "Look back.", &TurnOptions::default())
            .await
            .expect("a fork")
        {
            ForkResult::Opened {
                thread_id,
                read: opened,
                turn,
            } => {
                assert_eq!(thread_id, "r0:fake-thread-2");
                assert_eq!(opened.len(), 1);
                assert_eq!(read(&turn).await.0[0]["type"], "result");
            }
            ForkResult::Failed { message, .. } => panic!("the fork failed: {message}"),
        }

        // A thread no route started: nothing at all, and no fork.
        let unknown = demo
            .resume("r0:fake-thread-9", "Hello?", &TurnOptions::default())
            .expect("a turn");
        assert_eq!(read(&unknown).await, (Vec::new(), Ok(())));
        match demo
            .fork("fake-thread-1", "Look back.", &TurnOptions::default())
            .await
            .expect("an answer")
        {
            ForkResult::Failed {
                reason, message, ..
            } => {
                assert_eq!(reason, "thread_not_found");
                assert_eq!(
                    message,
                    "No scripted route started thread \"fake-thread-1\"."
                );
            }
            ForkResult::Opened { .. } => panic!("a thread nobody started was forked"),
        }
    });
}

#[test]
fn a_stopped_turn_ends_as_aborted_and_one_let_go_says_nothing_more() {
    run(async {
        let (demo, _) = demo(None);
        let controller = AbortController::default();
        controller.abort();
        let mut options = intake();
        options.signal = Some(controller.signal());
        let (demo_paused, _) = self::demo(Some(5.0));
        let stopped = demo_paused.start(&options).expect("a turn");
        let (events, ended) = read(&stopped).await;
        assert_eq!(events.len(), 1);
        assert_eq!(
            ended,
            Err(TurnError::Error {
                name: Some("AbortError".into()),
                message: "Aborted".into(),
            })
        );

        let turn = demo.start(&intake()).expect("a turn");
        turn.open();
        assert_eq!(turn.return_turn().await, Ok(()));
        assert_eq!(turn.next_event().await, None);
        assert!(!turn.steer("more", None).await);
    });
}
