//! The link against a real child process: the fake backend fixture, run under `node`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use eo_shell::backend::{BackendCommand, Link, Spawned, spawn};
use eo_shell::core::{self as eo_core, Announcement, CoreHandle, Kind};
use eo_shell::link::{FromBackend, Hello, Keychain, ToBackend, WindowState};
use eo_shell::router::{Fallback, Request, Router};
use serde_json::{Value, json};

fn fake() -> BackendCommand {
    BackendCommand {
        node: std::env::var_os("EO_SHELL_NODE").unwrap_or_else(|| "node".into()),
        entry: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-backend.mjs"),
    }
}

fn hello() -> ToBackend {
    ToBackend::Hello(Box::new(Hello {
        user_data_path: "/tmp/eo-shell-link-test".into(),
        version: "0.0.0".into(),
        is_packaged: false,
        resources_path: None,
        platform: "linux",
        keychain: Keychain {
            scheme: "linux",
            v10: None,
            v11: None,
            backend: "basic_text".into(),
            available: false,
        },
        window: WindowState {
            full_screen: false,
            canvas: false,
            online: true,
        },
        rust_owns: Vec::new(),
    }))
}

async fn next(spawned: &mut Spawned) -> FromBackend {
    tokio::time::timeout(Duration::from_secs(10), spawned.lines.recv())
        .await
        .expect("the backend answered in time")
        .expect("the backend is still writing")
}

/// The answer to `invoke`, while also answering whatever `call` the backend makes meanwhile.
async fn invoke(
    spawned: &mut Spawned,
    channel: &str,
    payload: Option<Value>,
    reply: Value,
) -> (Value, Vec<FromBackend>) {
    invoke_beside(spawned, None, channel, payload, reply).await
}

/// [`invoke`], with the shell's core beside the link: a `core.*` call is answered by it, and an
/// `effect` the backend sends is told to it, as `shell.rs`'s read loop does.
async fn invoke_beside(
    spawned: &mut Spawned,
    core: Option<&CoreHandle>,
    channel: &str,
    payload: Option<Value>,
    reply: Value,
) -> (Value, Vec<FromBackend>) {
    let answer = spawned.link.forward(Request {
        window: "main".into(),
        channel: channel.into(),
        payload,
    });
    let mut answer = tokio::spawn(answer);
    let mut seen = Vec::new();
    loop {
        tokio::select! {
            result = &mut answer => return (result.expect("the invoke finished"), seen),
            line = spawned.lines.recv() => {
                let line = line.expect("the backend is still writing");
                match &line {
                    FromBackend::Result { id, result } => spawned.link.resolve(*id, result.clone()),
                    FromBackend::Call { id, method, args } => match core {
                        Some(core) if eo_core::is_core_method(method) => {
                            spawned.link.answer_core(core, *id, method, args.clone());
                        }
                        _ => {
                            spawned.link.send(&ToBackend::Reply { id: *id, outcome: Ok(reply.clone()) });
                        }
                    },
                    FromBackend::Effect { effect } => {
                        if let Some(core) = core {
                            core.heard(effect.clone());
                        }
                    }
                    _ => {}
                }
                seen.push(line);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fake_backend_speaks_the_link() {
    let mut spawned = spawn(&fake(), &hello()).expect("node runs the fake backend");

    assert_eq!(next(&mut spawned).await, FromBackend::Ready);
    let FromBackend::Call { id, method, .. } = next(&mut spawned).await else {
        panic!("a call")
    };
    assert_eq!(method, "openUserInterface");
    spawned.link.send(&ToBackend::Reply {
        id,
        outcome: Ok(Value::Null),
    });

    // hello arrived whole.
    let (answer, _) = invoke(&mut spawned, "fake:hello", None, Value::Null).await;
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["data"]["userDataPath"], "/tmp/eo-shell-link-test");
    assert_eq!(answer["data"]["keychain"]["backend"], "basic_text");
    assert_eq!(answer["data"]["rustOwns"], json!([]));

    // undefined and null stay apart all the way to the backend.
    let (absent, _) = invoke(&mut spawned, "fake:echo", None, Value::Null).await;
    assert_eq!(
        absent["data"],
        json!({ "window": "main", "hasPayload": false, "payload": "<absent>" })
    );
    let (null, _) = invoke(&mut spawned, "fake:echo", Some(Value::Null), Value::Null).await;
    assert_eq!(
        null["data"],
        json!({ "window": "main", "hasPayload": true, "payload": null })
    );

    // A push arrives as a push, before the answer to what caused it.
    let (pushed, seen) = invoke(
        &mut spawned,
        "fake:push",
        Some(json!({ "n": 1 })),
        Value::Null,
    )
    .await;
    assert_eq!(pushed["data"]["pushed"], true);
    assert!(seen.contains(&FromBackend::Push {
        channel: "push:fake:pushed".into(),
        payload: Some(json!({ "n": 1 }))
    }));

    // A backend call is answered by the shell's reply.
    let (called, seen) = invoke(
        &mut spawned,
        "fake:call",
        Some(json!({ "method": "pickDirectory", "args": { "title": "Choose" } })),
        json!("/home/me/src"),
    )
    .await;
    assert_eq!(called["data"]["value"], "/home/me/src");
    assert!(seen.iter().any(|line| matches!(line, FromBackend::Call { method, args, .. } if method == "pickDirectory" && args["title"] == "Choose")));

    // What the router does not hold reaches the backend through the same door.
    let (refused, _) = {
        let answer = Router::default().dispatch(
            Request {
                window: "canvas".into(),
                channel: "items:list".into(),
                payload: None,
            },
            &*spawned.link,
        );
        let answer = tokio::spawn(answer);
        let line = next(&mut spawned).await;
        let FromBackend::Result { id, result } = line else {
            panic!("a result")
        };
        spawned.link.resolve(id, result);
        (answer.await.expect("answered"), ())
    };
    assert_eq!(refused["ok"], false);

    // The close handshake: prevented, then quit.
    let close_id = spawned.link.next_id();
    spawned.link.send(&ToBackend::CloseRequested {
        id: close_id,
        kind: eo_shell::link::CloseKind::Quit,
    });
    assert_eq!(
        next(&mut spawned).await,
        FromBackend::Decided {
            id: close_id,
            prevented: true
        }
    );
    let FromBackend::Call { method, .. } = next(&mut spawned).await else {
        panic!("a call")
    };
    assert_eq!(method, "quit");

    // Closing stdin ends it.
    spawned.link.close_stdin();
    let code = tokio::time::timeout(Duration::from_secs(10), spawned.exit)
        .await
        .expect("it exited")
        .expect("an exit");
    assert_eq!(code, Some(0));
    assert!(!spawned.link.alive());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invoke_after_the_backend_has_gone_is_refused_in_the_envelope() {
    let spawned = spawn(&fake(), &hello()).expect("node runs the fake backend");
    spawned.link.close_stdin();
    let answer = spawned
        .link
        .forward(Request {
            window: "main".into(),
            channel: "x".into(),
            payload: None,
        })
        .await;
    assert_eq!(answer["ok"], false);
    assert!(
        answer["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("not running"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backend_that_cannot_start_is_an_error() {
    let missing = BackendCommand {
        node: "eo-shell-no-such-node".into(),
        entry: PathBuf::from("x.js"),
    };
    assert!(spawn(&missing, &hello()).is_err());
}

/// What the core announces while Node holds the listeners goes to the backend as `effect`.
struct LinkRelay(Arc<Link>);

impl eo_core::Relay for LinkRelay {
    fn effect(&self, effect: Value) {
        self.0.send(&ToBackend::Effect { effect });
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_backend_reaches_the_core_and_the_core_reaches_the_backend() {
    let mut spawned = spawn(&fake(), &hello()).expect("node runs the fake backend");
    assert_eq!(next(&mut spawned).await, FromBackend::Ready);
    let FromBackend::Call { id, .. } = next(&mut spawned).await else {
        panic!("a call")
    };
    spawned.link.send(&ToBackend::Reply {
        id,
        outcome: Ok(Value::Null),
    });

    let clock: Arc<dyn eo_core::Clock> = Arc::new(eo_core::ManualClock::new(1_700_000_000_000));
    let core = eo_core::start(eo_core::Config {
        owns: eo_core::RustOwns::none(),
        ids: Arc::new(eo_core::Sequential::new(Arc::clone(&clock))),
        clock,
        relay: Arc::new(LinkRelay(Arc::clone(&spawned.link))),
        subsystems: vec![eo_core::actor::echo()],
    });

    // A backend `call core.test.echo` is answered by the core, through the shell's own path.
    let (echoed, seen) = invoke_beside(
        &mut spawned,
        Some(&core),
        "fake:call",
        Some(json!({ "method": "core.test.echo", "args": { "a": [1, null], "b": "x" } })),
        json!("not the core's answer"),
    )
    .await;
    assert_eq!(echoed["ok"], true);
    assert_eq!(echoed["data"]["value"], json!({ "a": [1, null], "b": "x" }));
    assert!(seen.iter().any(
        |line| matches!(line, FromBackend::Call { method, .. } if method == "core.test.echo")
    ));

    // The core reads its injected clock on the actor.
    let (now, _) = invoke_beside(
        &mut spawned,
        Some(&core),
        "fake:call",
        Some(json!({ "method": "core.test.now", "args": {} })),
        Value::Null,
    )
    .await;
    assert_eq!(now["data"]["value"], json!(1_700_000_000_000_i64));

    // A method nobody registered is an `error` reply, as an unknown Platform method is.
    let (refused, _) = invoke_beside(
        &mut spawned,
        Some(&core),
        "fake:call",
        Some(json!({ "method": "core.jobs.kickWatch", "args": {} })),
        Value::Null,
    )
    .await;
    assert_eq!(refused["ok"], false);
    assert_eq!(
        refused["error"]["message"],
        "Error: the shell has no core method core.jobs.kickWatch"
    );

    // An effect the backend announces reaches the core's subscribers.
    let (heard_in, heard) = std::sync::mpsc::channel::<Announcement>();
    assert!(core.run(move |core| {
        let _ = core
            .bus
            .subscribe(Kind::CommentsRemoved, move |announcement| {
                heard_in
                    .send(announcement.clone())
                    .map_err(|error| error.to_string())
            });
    }));
    let (announced, _) = invoke_beside(
        &mut spawned,
        Some(&core),
        "fake:effect",
        Some(json!({ "kind": "commentsRemoved", "itemId": "item-1" })),
        Value::Null,
    )
    .await;
    assert_eq!(announced["data"]["announced"], true);
    assert_eq!(
        heard.recv_timeout(Duration::from_secs(10)).ok(),
        Some(Announcement::CommentsRemoved {
            item_id: "item-1".into()
        })
    );

    // What the core announces while Node holds the listeners arrives as the existing `effect`.
    assert!(core.run(|core| {
        core.bus.announce(&Announcement::CommentPosted {
            comment_id: "comment-1".into(),
            stays_here: false,
            ends_run: false,
        });
    }));
    let effect = json!({ "t": "event", "name": "effect", "effect": { "kind": "commentPosted", "commentId": "comment-1", "staysHere": false, "endsRun": false } });
    let mut events = Value::Null;
    for _ in 0..50 {
        let (answer, _) = invoke(&mut spawned, "fake:events", None, Value::Null).await;
        events = answer["data"].clone();
        if events
            .as_array()
            .is_some_and(|events| events.contains(&effect))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        events
            .as_array()
            .is_some_and(|events| events.contains(&effect)),
        "the backend heard {events}"
    );

    spawned.link.close_stdin();
    let _ = tokio::time::timeout(Duration::from_secs(10), spawned.exit).await;
}
