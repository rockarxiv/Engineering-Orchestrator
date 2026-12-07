//! `jobs:placement` on the core (rust/eo-core/src/core/jobs/placement.rs, rust/W8.md LC-2) against
//! what `jobPlacementCommand` answers, recorded by
//! `apps/desktop/src/main/shell/ported.jobPlacement.test.ts`.
//!
//! Each case's rows are loaded into a migrated database file, the job scheduler is made with the
//! clock where the recording held it, and each job is asked about through `Jobs::placement` with
//! the machine the recording described: each backend's sign-in as it was answered, the personal
//! module secrets `listSecretNames` listed, and whether a device token was readable. The facts are
//! asked exactly as often as the TypeScript asked them (once for a job the screen keeps, never
//! for one it does not).

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::actor::Core;
use eo_shell::core::bus::Relay;
use eo_shell::core::clock::{Clock, ManualClock};
use eo_shell::core::ids::Sequential;
use eo_shell::core::jobs::module_host::{CheckEnv, CheckFuture, WatchCheck};
use eo_shell::core::jobs::placement::{Facts, Machine};
use eo_shell::core::jobs::rows::{Job, Module};
use eo_shell::core::jobs::{Config, Jobs, MINUTE};
use eo_shell::core::owns::RustOwns;
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::ported::store::{Store, register_functions};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::Value;

use super::common;

struct Quiet;

impl Relay for Quiet {
    fn effect(&self, effect: Value) {
        panic!("placement announced {effect}")
    }
    fn state_changed(&self, _: bool) {
        panic!("placement nudged the supervisor")
    }
}

struct NoCheck;

impl WatchCheck for NoCheck {
    fn check(&self, _: &CheckEnv, _: &Job, _: &Module, _: &Value) -> CheckFuture {
        panic!("placement ran a watch check")
    }
}

/// The machine as the recording described it.
struct Recorded {
    auth_kinds: BTreeMap<String, String>,
    personal: Vec<String>,
    token: Option<bool>,
    asked: Cell<u64>,
}

impl Machine for Recorded {
    fn facts(&self) -> LocalFuture<Result<Facts, String>> {
        self.asked.set(self.asked.get() + 1);
        let personal = self.personal.clone();
        let facts = Facts {
            auth_kinds: self.auth_kinds.clone(),
            personal_secret: Box::new(move |name| personal.iter().any(|listed| listed == name)),
        };
        Box::pin(std::future::ready(Ok(facts)))
    }
    fn token(&self) -> Option<bool> {
        self.token
    }
}

#[test]
fn placement_walks_and_answers_as_the_typescript_backend_does() {
    let recording = common::fixture("ported-job-placement.json");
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
            for table in case["tables"].as_object().expect("tables").keys() {
                connection
                    .execute(&format!("DELETE FROM \"{table}\""), [])
                    .expect("cleared");
            }
            common::load(&connection, &case["tables"]);
        }
        let clock = Arc::new(ManualClock::new(case["now"].as_i64().expect("now")));
        let ids: Arc<dyn eo_shell::core::ids::Ids> =
            Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>));
        let pushes = Arc::new(common::Pushes::default());
        let core = Core::new(eo_shell::core::actor::Config {
            owns: RustOwns::of(["jobs", "core", "runtimes"]),
            clock: Arc::clone(&clock) as Arc<dyn Clock>,
            ids: Arc::clone(&ids),
            relay: Arc::new(Quiet) as Arc<dyn Relay>,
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
        let machine = Recorded {
            auth_kinds: case["authKinds"]
                .as_object()
                .expect("authKinds")
                .iter()
                .map(|(provider, kind)| {
                    (
                        provider.clone(),
                        kind.as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect(),
            personal: case["personalSecrets"]
                .as_array()
                .expect("personalSecrets")
                .iter()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect(),
            token: case["token"].as_bool(),
            asked: Cell::new(0),
        };
        for call in case["calls"].as_array().expect("calls") {
            let job_id = call["jobId"].as_str().expect("jobId");
            machine.asked.set(0);
            let answer = runtime
                .block_on(jobs.placement(job_id, &machine))
                .expect("an answer");
            assert_eq!(answer, call["result"], "{what}: {job_id}");
            assert_eq!(
                machine.asked.get(),
                call["asked"].as_u64().unwrap_or_default(),
                "{what}: {job_id}: the facts asked"
            );
            assert!(
                pushes.0.lock().expect("pushes").is_empty(),
                "{what}: placement pushed"
            );
        }
        let _ = std::fs::remove_file(&path);
    }
}
