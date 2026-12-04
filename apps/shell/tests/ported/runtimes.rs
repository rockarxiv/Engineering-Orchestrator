//! The core's runtime manager (rust/eo-core/src/core/runtimes, rust/CORE.md W3) against what the TypeScript's
//! `runtime:*` handlers answered (`ported-runtimes.json`, recorded by
//! apps/desktop/src/main/shell/ported.runtimes.test.ts): each case's rows loaded and its files
//! written under a data directory of this test's own, each call sent through the router to a core
//! that owns `runtimes`, and the answer, the pushes, the effects and the rows after held to the
//! recording. `<data>` stands for the data directory on both sides.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use eo_shell::core::actor::{self, Config as CoreConfig, Core};
use eo_shell::core::bus::Relay;
use eo_shell::core::clock::{Clock, ManualClock};
use eo_shell::core::ids::Sequential;
use eo_shell::core::machine::NoMachine;
use eo_shell::core::owns::RustOwns;
use eo_shell::core::runtimes;
use eo_shell::link::Keychain;
use eo_shell::ported::store::Store;
use eo_shell::ported::write::{Asked, Pusher, Writer};
use eo_shell::router::{Answer, Request, Router};
use serde_json::{Value, json};

use super::common;

/// What the replayed calls pushed and announced, in order.
#[derive(Default)]
struct Heard {
    pushes: Mutex<Vec<Value>>,
    effects: Mutex<Vec<Value>>,
}

struct Told(Arc<Heard>);

impl Pusher for Told {
    fn push(&self, channel: &str, payload: Value) {
        self.0
            .pushes
            .lock()
            .expect("pushes")
            .push(json!({ "channel": channel, "payload": payload }));
    }
    fn effect(&self, effect: Value) {
        self.0.effects.lock().expect("effects").push(effect);
    }
    fn ask(&self, question: &str, _: Value) -> Asked {
        panic!("the runtime manager asked {question}");
    }
    fn forward(&self, request: Request) -> Answer {
        panic!("{} reached the backend", request.channel);
    }
}

impl Relay for Told {
    fn effect(&self, effect: Value) {
        Pusher::effect(self, effect);
    }
}

/// `<data>` swapped for `from` → `to` in every string.
fn swap(value: &Value, from: &str, to: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(from, to)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| swap(item, from, to)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), swap(item, from, to)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn write_files(data: &Path, files: &Value) {
    for file in files.as_array().expect("files") {
        let path = data.join(file["path"].as_str().expect("path"));
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("the folder");
        std::fs::write(&path, file["text"].as_str().expect("text")).expect("the file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = u32::try_from(file["mode"].as_u64().expect("mode")).expect("a mode");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
                .expect("its mode");
        }
    }
}

fn scratch(index: usize) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("eo-ported-runtimes-{}-{index}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("a data directory");
    path
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn the_runtime_channels_answer_as_the_typescript_does() {
    let recorded = common::fixture("ported-runtimes.json");
    let tables: Vec<String> = recorded["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .map(|table| table.as_str().expect("a table").to_owned())
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    for (index, case) in recorded["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .enumerate()
    {
        let what = case["what"].as_str().expect("what");
        let data = scratch(index);
        let data_text = data.to_string_lossy().into_owned();
        write_files(&data, &case["files"]);
        let database = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&database).expect("the database");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let heard = Arc::new(Heard::default());
        let clock = Arc::new(ManualClock::new(case["now"].as_i64().expect("now")));
        let writer = Arc::new(Writer::new(
            database.clone(),
            Arc::clone(&clock) as Arc<dyn Clock>,
            Arc::new(Told(Arc::clone(&heard))),
        ));
        let core = Core::new(CoreConfig {
            owns: RustOwns::of([runtimes::NAME]),
            ids: Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>)),
            clock,
            relay: Arc::new(Told(Arc::clone(&heard))),
            subsystems: vec![runtimes::install(runtimes::Config {
                store: Arc::new(Store::new(database.clone())),
                writer,
                machine: Arc::new(NoMachine),
                user_data: data.clone(),
                keychain: Keychain {
                    scheme: "linux",
                    v10: None,
                    v11: None,
                    backend: "basic_text".into(),
                    available: false,
                },
                registry: "http://127.0.0.1:9".into(),
                codex_home: Some(data.join("codex-home")),
            })],
        });
        let (handle, inbox) = actor::channel();
        let router = runtimes::register(Router::default(), &handle);
        let local = tokio::task::LocalSet::new();
        let served = local.spawn_local(actor::serve(Rc::clone(&core), inbox));
        let (got, want) = local
            .run_until(async {
                let mut got = Vec::new();
                let mut want = Vec::new();
                for call in case["calls"].as_array().expect("calls") {
                    let channel = call["channel"].as_str().expect("channel").to_owned();
                    seen.insert(channel.clone());
                    let payload = call.get("payload").map(|payload| swap(payload, "<data>", &data_text));
                    let answer = router
                        .dispatch(
                            Request {
                                window: "main".into(),
                                channel: channel.clone(),
                                payload,
                            },
                            &common::Unreachable,
                        )
                        .await;
                    let pushes = std::mem::take(&mut *heard.pushes.lock().expect("pushes"));
                    let effects = std::mem::take(&mut *heard.effects.lock().expect("effects"));
                    got.push(swap(
                        &json!({ "channel": channel, "result": answer, "pushes": pushes, "effects": effects }),
                        &data_text,
                        "<data>",
                    ));
                    want.push(json!({ "channel": channel, "result": call["result"], "pushes": call["pushes"], "effects": call["effects"] }));
                }
                (got, want)
            })
            .await;
        // The router holds handles too: the actor stops once every one is gone.
        drop(router);
        drop(handle);
        let _ = local.run_until(served).await;
        for (got, want) in got.iter().zip(&want) {
            assert_eq!(got, want, "{what}");
        }
        assert_eq!(got.len(), want.len(), "{what}");
        let mut after = common::snapshot(
            &rusqlite::Connection::open(&database).expect("the database"),
            &tables,
        );
        // The runtimes' own settings: the recorder keeps only those (`ours`).
        if let Some(Value::Array(rows)) = after.get_mut("app_settings") {
            rows.retain(|row| {
                row["key"]
                    .as_str()
                    .is_some_and(|key| key.starts_with("runtimes."))
            });
        }
        assert_eq!(after, case["after"], "{what}: the rows after");
        let _ = std::fs::remove_file(&database);
        let _ = std::fs::remove_dir_all(&data);
    }
    let mut ported: Vec<&str> = runtimes::CHANNELS.to_vec();
    ported.sort_unstable();
    assert_eq!(
        seen.iter().map(String::as_str).collect::<Vec<_>>(),
        ported,
        "ported-runtimes.json must record every channel the core answers, and only those"
    );
}
