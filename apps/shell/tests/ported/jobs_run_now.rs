//! `jobs:runNow` on the core (rust/eo-core/src/core/jobs/run_now.rs, rust/W8.md C3) against what
//! `runJobNowChecked` answers and writes, recorded by
//! `apps/desktop/src/main/shell/ported.jobsRunNow.test.ts`.
//!
//! Each case's rows are loaded into a migrated database file, the job scheduler is made on a core
//! with the clock stopped where the recording stopped it, and each press is answered by
//! `core.jobs.answer`, as the router hands it: the answer, the pushes, the supervisor nudged
//! (`stateChanged`, the TypeScript's `notifyStateChange`), and the rows after. What a press mints
//! (the item, the occurrence, a message, a pipeline version) is renamed on both sides in order of
//! first appearance.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use eo_shell::core::actor::Core;
use eo_shell::core::actor::Subsystem as _;
use eo_shell::core::bus::Relay;
use eo_shell::core::clock::{Clock, ManualClock};
use eo_shell::core::ids::Sequential;
use eo_shell::core::jobs::module_host::{CheckEnv, CheckFuture, WatchCheck};
use eo_shell::core::jobs::rows::{Job, Module};
use eo_shell::core::jobs::{Config, Jobs, MINUTE, run_now};
use eo_shell::core::owns::RustOwns;
use eo_shell::ported::store::{Store, register_functions};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// What the core tells Node about: the nudges, as the harness observes them.
#[derive(Default)]
struct Told(Mutex<Vec<Value>>);

impl Relay for Told {
    fn effect(&self, effect: Value) {
        self.0.lock().expect("effects").push(effect);
    }

    fn state_changed(&self, promptly: bool) {
        self.0
            .lock()
            .expect("effects")
            .push(json!({ "kind": "stateChanged", "promptly": promptly }));
    }
}

/// No press runs a watch job's module.
struct NoCheck;

impl WatchCheck for NoCheck {
    fn check(&self, _: &CheckEnv, _: &Job, _: &Module, _: &Value) -> CheckFuture {
        panic!("a press ran a watch check")
    }
}

#[test]
fn run_now_fires_refuses_and_answers_as_the_typescript_backend_does() {
    let recording = common::fixture("ported-jobs-run-now.json");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            register_functions(&connection).expect("functions");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let clock = Arc::new(ManualClock::new(case["now"].as_i64().expect("now")));
        let ids: Arc<dyn eo_shell::core::ids::Ids> =
            Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>));
        let pushes = Arc::new(common::Pushes::default());
        let told = Arc::new(Told::default());
        let core = Core::new(eo_shell::core::actor::Config {
            owns: RustOwns::of(["jobs", "core"]),
            clock: Arc::clone(&clock) as Arc<dyn Clock>,
            ids: Arc::clone(&ids),
            relay: Arc::clone(&told) as Arc<dyn Relay>,
            subsystems: Vec::new(),
        });
        let jobs: Rc<Jobs> = Jobs::new(
            Config {
                store: Arc::new(Store::new(path.clone())),
                writer: Arc::new(
                    Writer::new(
                        path.clone(),
                        Arc::clone(&clock) as Arc<dyn Clock>,
                        Arc::clone(&pushes) as Arc<dyn Pusher>,
                    )
                    .with_ids(Arc::clone(&ids)),
                ),
                clock: Arc::clone(&clock) as Arc<dyn Clock>,
                ids,
                check: Arc::new(NoCheck),
                attachments: None,
                interval: MINUTE,
            },
            &core,
        );
        let mut known = HashSet::new();
        common::strings(&case["tables"], &mut known);
        let mut got = Vec::new();
        let mut want = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            common::strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            let mut args = json!({ "channel": run_now::CHANNELS[0] });
            if let Some(payload) = call.get("payload") {
                args["payload"] = payload.clone();
            }
            let answering = jobs
                .call(&core, "answer", args)
                .expect("core.jobs.answer is a method");
            let answer = runtime
                .block_on(tokio::task::LocalSet::new().run_until(answering))
                .expect("an answer");
            let pushed: Vec<Value> = std::mem::take(&mut *pushes.0.lock().expect("pushes"));
            let effects: Vec<Value> = std::mem::take(&mut *told.0.lock().expect("effects"));
            got.push(json!({ "result": answer, "pushes": pushed, "effects": effects }));
            want.push(json!({
                "result": call["result"],
                "pushes": call["pushes"],
                "effects": call["effects"],
            }));
        }
        let tables: Vec<String> = case["after"]
            .as_object()
            .expect("after")
            .keys()
            .cloned()
            .collect();
        let after = common::snapshot(
            &rusqlite::Connection::open(&path).expect("the file"),
            &tables,
        );
        let got = common::minted(
            &json!({ "calls": got, "after": after }),
            &known,
            &mut Vec::new(),
        );
        let want = common::minted(
            &json!({ "calls": want, "after": case["after"] }),
            &known,
            &mut Vec::new(),
        );
        let _ = std::fs::remove_file(&path);
        assert_eq!(got, want, "{what}");
    }
}
