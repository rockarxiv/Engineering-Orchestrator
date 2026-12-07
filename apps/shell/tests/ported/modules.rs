//! The module catalogue's channels answered in the core (rust/eo-core/src/core/channels/modules/,
//! rust/W8.md C5) against what the TypeScript does, recorded by
//! `apps/desktop/src/main/shell/ported.modules.test.ts` through the real handlers and the real
//! module host.
//!
//! Each case's rows are loaded into a database built from the backend's migrations; each call is
//! answered through [`Channels`] with the clock where the recording stopped it, the module's tests
//! run by `node` on the same `moduleHost.mjs`, on a [`LocalSet`] as the core's actor runs them.
//! A save's background run is waited for by the recording's next call (a run of a module that
//! does not exist, which queues behind it). Every call must answer, push and announce as
//! recorded, and the rows after must be the recording's, with the ids each side minted named by
//! order of first appearance, whole or inside a JSON column. What readiness says about this
//! machine (the directories searched, its name) and a stored run's fingerprint (a digest over
//! minted ids) are blanked on both sides, as the recorder blanks them.
//!
//! Skipped, saying so, where this machine has no Node.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::channels::Channels;
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::channels::modules;
use eo_shell::core::jobs::module_host::{KeychainSource, ModuleHost, ModuleHostCommand};
use eo_shell::core::store::Recorder;
use eo_shell::core::{ManualClock, TokioTimers};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};
use tokio::task::LocalSet;

use super::common;
use super::core_channels::{Pushed, Table};
use super::pipeline_sections::{known_ids, minted, store};

/// The TypeScript's own module host, run by `node`, or `None` where this machine has no Node.
pub(super) fn module_host(user_data: PathBuf) -> Option<ModuleHost> {
    let host_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../desktop/src/main/modules/moduleHost.mjs")
        .canonicalize()
        .ok()?;
    // Named bare, as the core's default names it: a case's host has no PATH of its own, so the
    // core finds it on its own (`run_module_tests`' `node_program`).
    let node = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    node.then(|| {
        ModuleHost::new(
            ModuleHostCommand {
                node: "node".into(),
                host_path,
            },
            user_data,
            KeychainSource::Known(eo_shell::link::Keychain {
                scheme: "linux",
                v10: None,
                v11: None,
                backend: "basic_text".into(),
                available: false,
            }),
        )
    })
}

/// What a readiness answer says about this machine, blanked as the recorder blanks it.
fn blanked(mut result: Value) -> Value {
    if let Some(check) = result
        .get_mut("data")
        .and_then(|data| data.get_mut("check"))
        .filter(|check| check.is_object())
    {
        check["searched"] = json!([]);
        check["device"] = json!("");
    }
    result
}

/// The rows of `tables`, a stored run's fingerprint blanked as the recorder blanks it.
fn rows(writer: &Writer, tables: &[String]) -> Value {
    let mut after = writer
        .read(|connection| Ok(common::snapshot(connection, tables)))
        .expect("the rows after");
    if let Some(results) = after
        .get_mut("module_test_results")
        .and_then(Value::as_array_mut)
    {
        for row in results {
            row["fingerprint"] = json!("");
        }
    }
    after
}

#[test]
fn the_module_catalogues_channels_answer_and_write_as_the_typescript_does() {
    let scratch = std::env::temp_dir().join(format!("eo-c5-modules-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).expect("a scratch directory");
    let Some(host) = module_host(scratch.clone()) else {
        eprintln!("skipped: this machine has no node to run moduleHost.mjs");
        return;
    };
    let recording = common::fixture("ported-modules.json");
    let channels: Vec<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        channels
            .iter()
            .all(|channel| modules::CHANNELS.contains(channel)),
        "every channel recorded is one C5 answers"
    );
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let mut calls_made = 0;
    for case in recording["cases"].as_array().expect("cases") {
        let what = case["what"].as_str().unwrap_or_default();
        let connection = common::migrated();
        common::load(&connection, &case["tables"]);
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
        let handlers = Channels::new(
            store(&writer, &recorder, false),
            Rc::new(Table::default()) as Rc<dyn LiveSupervisor>,
        )
        .with_module_host(Some(host.clone()), Arc::new(TokioTimers), None);

        let mut known = HashSet::new();
        known_ids(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        let local = LocalSet::new();
        for call in case["calls"].as_array().expect("calls") {
            known_ids(call.get("payload").unwrap_or(&Value::Null), &mut known);
            clock.set(call["now"].as_i64().expect("now"));
            let channel = call["channel"].as_str().expect("channel");
            // Asked inside the set, as the core's actor asks: a write schedules its run there.
            // Then what the answer left ready is let run before the call is closed, as the
            // TypeScript's microtasks run before `dispatchIpc` resolves: a run with no cases
            // spawns nothing, so it is stored and pushed within the call that scheduled it there.
            let result = local.block_on(&runtime, async {
                let answer = handlers
                    .answer_later(channel, call.get("payload"))
                    .unwrap_or_else(|| panic!("{channel} is answered here"))
                    .await;
                for _ in 0..16 {
                    tokio::task::yield_now().await;
                }
                answer
            });
            let fired = recorder.take();
            ours.push(json!({
                "result": blanked(result),
                "effects": fired
                    .iter()
                    .filter_map(|fired| fired.announcement())
                    .map(|announcement| announcement.to_effect())
                    .collect::<Vec<_>>(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
            }));
            theirs.push(json!({
                "result": call["result"],
                "effects": call["effects"],
                "pushes": call["pushes"],
            }));
            calls_made += 1;
        }
        let after = rows(&writer, &tables);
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
        let asked = case["calls"].as_array().expect("calls");
        for (index, (mine, recorded)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            let call = &asked[index];
            assert_eq!(
                mine,
                recorded,
                "{what}, call {index} ({} {})",
                call["channel"],
                call.get("payload")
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
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(calls_made > 80, "a recording of {calls_made} calls");
}
