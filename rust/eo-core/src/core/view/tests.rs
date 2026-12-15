//! `view`, held to what the TypeScript backend answered: `apps/shell/tests/fixtures/ported-view.json`,
//! recorded by `apps/desktop/src/main/shell/ported.view.test.ts` as one sequence of invokes and
//! the shell's `state` reports, each with the pushes it made and the Platform calls it asked for.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::*;
use crate::core::actor::{self, Config as CoreConfig};
use crate::core::clock::{Clock, ManualClock};
use crate::core::ids::Sequential;
use crate::core::owns::RustOwns;
use crate::router::Fallback;

#[derive(Default)]
struct Seen {
    pushes: Mutex<Vec<Value>>,
    calls: Mutex<Vec<Value>>,
}

fn take(list: &Mutex<Vec<Value>>) -> Vec<Value> {
    std::mem::take(
        &mut *list
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

struct Pushed(Arc<Seen>);

impl Pusher for Pushed {
    fn push(&self, channel: &str, payload: Value) {
        self.0
            .pushes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(json!({ "channel": channel, "payload": payload }));
    }
    fn effect(&self, effect: Value) {
        panic!("the view announced {effect}");
    }
    fn ask(&self, question: &str, _: Value) -> crate::ported::write::Asked {
        panic!("the view asked {question}");
    }
    fn forward(&self, request: Request) -> Answer {
        panic!("the view forwarded {}", request.channel);
    }
}

struct Performed(Arc<Seen>);

impl Machine for Performed {
    fn perform(&self, method: &str, args: Value) {
        self.0
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(json!({ "method": method, "args": args }));
    }
}

struct Ignore;

impl crate::core::bus::Relay for Ignore {
    fn effect(&self, effect: Value) {
        panic!("the view relayed {effect}");
    }
}

struct Nobody;

impl Fallback for Nobody {
    fn forward(&self, request: Request) -> Answer {
        panic!("{} reached the backend", request.channel);
    }
}

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../apps/shell/tests/fixtures/ported-view.json"
    );
    let text = std::fs::read_to_string(path).expect("the fixture is there");
    serde_json::from_str(&text).expect("the fixture is JSON")
}

#[tokio::test]
async fn answers_as_the_typescript_backend_answered() {
    let seen = Arc::new(Seen::default());
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let (handle, inbox) = actor::channel();
    let core = actor::Core::new(CoreConfig {
        owns: RustOwns::of([NAME]),
        ids: Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>)),
        clock,
        relay: Arc::new(Ignore),
        subsystems: vec![install(Config {
            pusher: Arc::new(Pushed(Arc::clone(&seen))),
            machine: Arc::new(Performed(Arc::clone(&seen))),
        })],
    });
    let router = register(
        Router::default(),
        &handle,
        Updates {
            packaged: false,
            manual: false,
        },
    );
    let local = tokio::task::LocalSet::new();
    let served = local.spawn_local(actor::serve(core, inbox));
    local
        .run_until(async {
            let recorded = fixture();
            let steps = recorded["steps"].as_array().expect("steps");
            for (index, step) in steps.iter().enumerate() {
                if let Some(state) = step.get("event") {
                    handle
                        .call("core.view.reported", state.clone())
                        .await
                        .expect("reported");
                    assert_eq!(
                        take(&seen.calls),
                        step["calls"].as_array().cloned().unwrap_or_default(),
                        "step {index}: {state}"
                    );
                } else {
                    let channel = step["invoke"].as_str().expect("a channel");
                    let request = Request {
                        window: "main".into(),
                        channel: channel.into(),
                        payload: step.get("payload").cloned(),
                    };
                    let answer = router.dispatch(request, &Nobody).await;
                    assert_eq!(
                        answer,
                        step["result"],
                        "step {index}: {channel} {:?}",
                        step.get("payload")
                    );
                    assert_eq!(
                        take(&seen.calls),
                        step["calls"].as_array().cloned().unwrap_or_default(),
                        "step {index}: {channel}"
                    );
                }
                assert_eq!(
                    take(&seen.pushes),
                    step["pushes"].as_array().cloned().unwrap_or_default(),
                    "step {index}"
                );
            }
            for channel in CHANNELS.iter().chain(UPDATE_CHANNELS.iter()) {
                assert!(router.holds(channel), "{channel}");
                assert!(
                    steps.iter().any(|step| step["invoke"] == *channel),
                    "{channel} is not in the recording"
                );
            }
        })
        .await;
    // The router's routes hold handles too: the actor stops once every one is gone.
    drop(router);
    drop(handle);
    local.run_until(served).await.ok();
}

#[test]
fn the_updater_answers_as_a_build_with_no_feed() {
    let unpackaged = Updates {
        packaged: false,
        manual: false,
    };
    assert_eq!(unpackaged.status(), json!({ "state": "unsupported" }));
    assert_eq!(
        Updates {
            packaged: false,
            manual: true
        }
        .status(),
        json!({ "state": "unsupported", "manual": true })
    );
    // A packaged build has no updater: updated by hand on every platform, so Settings leaves
    // Updates out and no control offers what cannot happen.
    for manual in [true, false] {
        assert_eq!(
            Updates {
                packaged: true,
                manual
            }
            .status(),
            json!({
                "state": "error",
                "message": "This build does not update itself: updates come with the next release.",
                "lastCheckedAt": null,
                "manual": true,
            })
        );
    }
    let seen = Arc::new(Seen::default());
    unpackaged.started(&Pushed(Arc::clone(&seen)));
    assert!(take(&seen.pushes).is_empty());
    Updates {
        packaged: true,
        manual: false,
    }
    .started(&Pushed(Arc::clone(&seen)));
    assert_eq!(
        take(&seen.pushes),
        [json!({ "channel": "updates:changed", "payload": {} })]
    );
}

#[tokio::test]
async fn the_snapshot_is_the_backend_s_to_read_and_goes_with_its_window() {
    let seen = Arc::new(Seen::default());
    let view = View::new(Config {
        pusher: Arc::new(Pushed(Arc::clone(&seen))),
        machine: Arc::new(Performed(Arc::clone(&seen))),
    });
    let clock = Arc::new(ManualClock::new(0));
    let core = actor::Core::new(CoreConfig {
        owns: RustOwns::none(),
        ids: Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>)),
        clock,
        relay: Arc::new(Ignore),
        subsystems: vec![],
    });
    let published = |view: &View| match view.call(&core, "published", Value::Null) {
        Some(answer) => answer,
        None => Box::pin(std::future::ready(Err("no such method".to_owned()))),
    };
    assert_eq!(published(&view).await, Ok(Value::Null));
    let snapshot = json!({ "page": { "route": "/inbox", "params": {} } });
    if let Some(answer) = view.call(&core, "publish", snapshot.clone()) {
        assert_eq!(answer.await, Ok(json!({ "published": true })));
    }
    assert_eq!(published(&view).await, Ok(snapshot.clone()));
    // The main window reported, then gone: what it showed goes with it.
    view.reported(false, Some(true));
    assert_eq!(published(&view).await, Ok(snapshot));
    view.reported(false, Some(false));
    assert_eq!(published(&view).await, Ok(Value::Null));
    assert!(view.call(&core, "nothing", Value::Null).is_none());
}
