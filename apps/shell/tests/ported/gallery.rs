//! The gallery's channels answered in the core (rust/eo-core/src/core/channels/gallery/,
//! rust/W8.md C6), against what the TypeScript does, recorded by
//! `apps/desktop/src/main/shell/ported.gallery.test.ts`.
//!
//! Each case's rows are loaded into a database built from the backend's migrations; each call is
//! answered through [`Channels`] with the clock where the recording stopped it, the bundled
//! templates this tree ships, an index that never answers, and the backends the call says are
//! signed in, and the organisation the case signs in to answering `people:list` as recorded (W8
//! LE-2). Nothing is asked of the pack but the forge lines (`forge.needs`, answered as a
//! project with no repository has them): a call that would ask anything else, or hand a channel
//! back to the backend, fails the replay. Every call must answer, push and announce as recorded, and the rows
//! after must be the recording's, with the ids each side minted named by order of first
//! appearance, whole or inside a JSON column.

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::Channels;
use eo_shell::core::channels::gallery::{self, Seams};
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::store::{Outcome, Recorder};
use eo_shell::core::supervisor::seams::{LocalFuture, Pack};
use eo_shell::core::supervisor::side_call_slots::AbortSignal;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, Table};
use super::pipeline_sections::{known_ids, minted, store};

/// The recording's machine: the backends each call is answered with, the tree's bundled set, the
/// index the case serves, or none reachable, and the organisation the case is signed in to (what
/// its record answers each `people:list` with, in order), or none (W8 LE-2).
struct Recorded(
    Rc<RefCell<Vec<String>>>,
    Option<Value>,
    Option<RefCell<VecDeque<Value>>>,
);

impl Seams for Recorded {
    fn organisation_people(
        &self,
        store: &Rc<eo_shell::core::store::Store>,
    ) -> LocalFuture<Outcome<Option<Value>>> {
        let answered = self.2.as_ref().map(|answers| {
            let answer = answers
                .borrow_mut()
                .pop_front()
                .expect("the organisation was asked people:list more often than recorded");
            eo_shell::core::channels::identity::people::list_people_answered(store, Some(&answer))
        });
        Box::pin(std::future::ready(answered.transpose()))
    }
    fn signed_in(&self) -> LocalFuture<Outcome<Vec<String>>> {
        Box::pin(std::future::ready(Ok(self.0.borrow().clone())))
    }
    fn directory(&self) -> Outcome<PathBuf> {
        Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../desktop/resources/gallery"))
    }
    fn fetch_index(&self, _: String) -> LocalFuture<Option<Value>> {
        Box::pin(std::future::ready(self.1.clone()))
    }
}

/// `"$project"` in a payload: the project the case's last answer named.
fn resolved(payload: Option<&Value>, latest: Option<&Value>) -> Option<Value> {
    let payload = payload?;
    let text = payload.to_string().replace(
        "\"$project\"",
        &latest.cloned().unwrap_or(Value::Null).to_string(),
    );
    Some(serde_json::from_str(&text).expect("a payload"))
}

#[test]
fn the_gallery_answers_and_writes_as_the_typescript_does() {
    let recording = common::fixture("ported-gallery.json");
    let channels: Vec<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        channels
            .iter()
            .all(|channel| gallery::CHANNELS.contains(channel)),
        "every channel recorded is one C6 answers"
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
        let signed_in = Rc::new(RefCell::new(Vec::new()));
        let handlers = Channels::new(
            store(&writer, &recorder, false),
            Rc::new(Table::default()) as Rc<dyn LiveSupervisor>,
        )
        .with_pack(Rc::new(ForgeLines(Rc::new(RefCell::new(Vec::new())))))
        .with_gallery(Rc::new(Recorded(
            Rc::clone(&signed_in),
            case.get("index").cloned(),
            case.get("organisation").map(|answers| {
                RefCell::new(
                    answers
                        .as_array()
                        .expect("answers")
                        .iter()
                        .cloned()
                        .collect(),
                )
            }),
        )));

        let mut known = HashSet::new();
        known_ids(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        let mut latest: Option<Value> = None;
        for call in case["calls"].as_array().expect("calls") {
            known_ids(call.get("payload").unwrap_or(&Value::Null), &mut known);
            clock.set(call["now"].as_i64().expect("now"));
            *signed_in.borrow_mut() = call["signedIn"]
                .as_array()
                .expect("signedIn")
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            let channel = call["channel"].as_str().expect("channel");
            let payload = resolved(call.get("payload"), latest.as_ref());
            let result = runtime.block_on(
                handlers
                    .answer_later(channel, payload.as_ref())
                    .unwrap_or_else(|| panic!("{channel} is answered here")),
            );
            if result["ok"] == json!(true)
                && let Some(project) = result["data"]["projectId"].as_str()
            {
                latest = Some(json!(project));
            }
            let fired = recorder.take();
            ours.push(json!({
                "result": result,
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
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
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
            assert_eq!(
                mine,
                recorded,
                "{what}, call {index} ({} {})",
                asked[index]["channel"],
                asked[index]
                    .get("payload")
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
    assert!(calls_made > 50, "a recording of {calls_made} calls");
}

/// The pack's forge lines, asked as `forge.needs` and nothing else.
struct ForgeLines(Rc<RefCell<Vec<Value>>>);

impl Pack for ForgeLines {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        _: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        assert_eq!(
            (kind, method),
            ("forge", "needs"),
            "the pack was asked {kind}.{method}"
        );
        self.0.borrow_mut().push(args);
        Box::pin(std::future::ready(Ok(json!([]))))
    }
}

/// What first run asks on a fresh installation (`e2e/support/app.ts`' `attachRepository`, which
/// `chatTemplateOrigin.spec` and the other specs start from): Software feature to merge with a
/// checkout. On a database holding no pipeline made from it, the core installs it, attaches the
/// checkout and asks the pack for the forge lines under it. Where the installation already holds
/// one (B2's template pass at start), it is adopted: the recording's first-run cases.
#[test]
fn first_run_with_a_repository_installs_software_feature_to_merge() {
    let repository =
        std::env::temp_dir().join(format!("eo-gallery-first-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&repository);
    std::fs::create_dir_all(&repository).expect("a scratch repository");
    let initialised = std::process::Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(&repository)
        .status()
        .expect("git runs");
    assert!(initialised.success(), "git init");
    let writer = Arc::new(
        Writer::from_connection(
            common::migrated(),
            Arc::new(common::Frozen(1)) as _,
            Arc::new(Pushed::default()) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    let asked = Rc::new(RefCell::new(Vec::new()));
    let handlers = Channels::new(
        store(&writer, &Rc::new(Recorder::default()), false),
        Rc::new(Table::default()) as Rc<dyn LiveSupervisor>,
    )
    .with_pack(Rc::new(ForgeLines(Rc::clone(&asked))))
    .with_gallery(Rc::new(Recorded(
        Rc::new(RefCell::new(vec!["claude".to_owned()])),
        None,
        None,
    )));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let path = repository.to_string_lossy().into_owned();
    let answered = runtime.block_on(
        handlers
            .answer_later(
                "gallery:use",
                Some(&json!({
                    "slug": "software-feature-to-merge",
                    "answers": { "keyPrefix": "REPO", "repository": path },
                    "roleSlots": {},
                    "projectName": "repo",
                })),
            )
            .expect("gallery:use is answered here"),
    );
    let _ = std::fs::remove_dir_all(&repository);
    assert_eq!(answered["ok"], json!(true), "{answered}");
    assert_eq!(answered["data"]["problem"], Value::Null, "{answered}");
    let project = answered["data"]["projectId"].clone();
    assert_eq!(*asked.borrow(), vec![json!({ "projectId": project })]);
    let needs = answered["data"]["needs"].as_array().expect("needs");
    let workspace = needs
        .iter()
        .find(|need| need["key"] == "workspace")
        .expect("the workspace line");
    assert_eq!(workspace["met"], json!(true), "{workspace}");
    assert!(
        needs.iter().any(|need| need["key"] == "forge"),
        "the card's forge line: {needs:?}"
    );
}
