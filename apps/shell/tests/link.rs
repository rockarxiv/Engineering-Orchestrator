//! The link against a real child process: the fake backend fixture, run under `node`.

use std::path::PathBuf;
use std::time::Duration;

use eo_shell::backend::{BackendCommand, Spawned, spawn};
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
                    FromBackend::Call { id, .. } => {
                        spawned.link.send(&ToBackend::Reply { id: *id, outcome: Ok(reply.clone()) });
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
            &spawned.link,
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
