//! A pipeline's `module` entry rule judged on an item that exists (rust/W8.md LC-2), which
//! `call pack.modules.entryRefusal` asked the backend until then: the core's
//! `EntryChecker::existing_refusal` against what `moduleEntryRefusal` answered, recorded by
//! `apps/desktop/src/main/shell/ported.entryRefusal.test.ts` with the real module host.
//!
//! Each case's rows are loaded into a database built from the backend's migrations, and the
//! arrival is judged by `node` on the same `moduleHost.mjs`. What the core asks of the running
//! loop rather than reads is answered as the TypeScript was: the branch a stacked item's pull
//! request would target (asked only where the store cannot say, so the recorded answer is handed
//! back) and `launcher.items.context` (handed back in order, each asked with the workspace the
//! TypeScript asked with). The verdict — which module ran, what it was shown of the item as it
//! would enter, and every refusal's words — must be the recording's.
//!
//! Skipped, saying so, where this machine has no Node.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use eo_shell::core::jobs::entry::{EntryChecker, ExistingArrival, ExistingSeams};
use eo_shell::core::jobs::module_host::{CheckEnv, node_tmpdir};
use eo_shell::core::{ManualClock, TokioTimers};
use eo_shell::ported::store::Store;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::Value;

use super::common;
use super::core_channels::Pushed;

/// The answers the TypeScript was given, handed back in order.
struct Recorded {
    targets: RefCell<VecDeque<Value>>,
    contexts: RefCell<VecDeque<Value>>,
}

impl ExistingSeams for Recorded {
    fn target_branch<'a>(&'a self, _: &'a str) -> Pin<Box<dyn Future<Output = Value> + 'a>> {
        let target = self.targets.borrow_mut().pop_front();
        Box::pin(async move { target.expect("the TypeScript asked for a target here too") })
    }

    fn run_context<'a>(
        &'a self,
        _: &'a str,
        mut workspace: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + 'a>> {
        let asked = self
            .contexts
            .borrow_mut()
            .pop_front()
            .expect("the TypeScript asked for a context here too");
        if workspace["cwd"].as_str() == Some(node_tmpdir().to_string_lossy().as_ref()) {
            workspace["cwd"] = Value::String("<tmpdir>".into());
        }
        assert_eq!(
            workspace, asked["workspace"],
            "the workspace a context is asked with"
        );
        Box::pin(async move { Ok(asked["answered"].clone()) })
    }
}

#[test]
fn an_entry_rule_on_an_item_that_exists_is_judged_as_the_typescript_judges_it() {
    let scratch = std::env::temp_dir().join(format!("eo-lc2-entry-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).expect("a scratch directory");
    let Some(host) = super::modules::module_host(scratch.clone()) else {
        eprintln!("skipped: this machine has no node to run moduleHost.mjs");
        return;
    };
    let recording = common::fixture("ported-entry-refusal.json");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let cases = recording["cases"].as_array().expect("cases");
    assert!(cases.len() >= 10, "the recording holds its cases");
    for case in cases {
        let what = case["what"].as_str().unwrap_or_default();
        let path = common::migrated_file();
        let loading = rusqlite::Connection::open(&path).expect("the database");
        loading
            .execute_batch("PRAGMA foreign_keys = OFF")
            .expect("foreign keys off");
        common::load(&loading, &case["tables"]);
        drop(loading);
        let writer = Arc::new(
            Writer::from_connection(
                rusqlite::Connection::open(&path).expect("the database"),
                Arc::new(ManualClock::new(1_750_000_000_000)) as _,
                Arc::new(Pushed::default()) as Arc<dyn Pusher>,
            )
            .expect("a writer"),
        );
        let checker = EntryChecker {
            host: (case["configured"] == true).then(|| host.clone()),
            env: CheckEnv {
                store: Arc::new(Store::new(path.clone())),
                writer,
                clock: Arc::new(ManualClock::new(1_750_000_000_000)),
                timers: Arc::new(TokioTimers),
            },
        };
        let list = |key: &str| -> VecDeque<Value> {
            case[key]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect()
        };
        let seams = Recorded {
            // A target is asked here only where the store cannot say, which the recordings make
            // the stacked item's one: its first answer.
            targets: RefCell::new(list("targets")),
            contexts: RefCell::new(list("contexts")),
        };
        let arrival = &case["arrival"];
        let checks = arrival["checks"].as_array().cloned().unwrap_or_default();
        let local = tokio::task::LocalSet::new();
        let verdict = local
            .block_on(
                &runtime,
                checker.existing_refusal(
                    &ExistingArrival {
                        door: arrival["door"].as_str().expect("door"),
                        item: &arrival["item"],
                        from_step_id: &arrival["fromStepId"],
                        checks: &checks,
                    },
                    &seams,
                ),
            )
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        assert_eq!(
            verdict.map_or(Value::Null, Value::String),
            case["verdict"],
            "{what}"
        );
        assert!(
            seams.contexts.borrow().is_empty(),
            "{what}: every context the TypeScript asked for was asked here"
        );
        let _ = std::fs::remove_file(&path);
    }
    let _ = std::fs::remove_dir_all(&scratch);
}
