//! `items:update` whole, answered in the core where no backend is spawned
//! (rust/eo-core/src/core/channels/item_update.rs, rust/W8.md LF-2), against what the TypeScript's
//! `updateItemCommand` answers, writes, stores, pushes and asks of the record, recorded by
//! `apps/desktop/src/main/shell/ported.itemsUpdate.test.ts`.
//!
//! As `comments_post.rs` replays `comments:post`: each case's rows loaded into a database built from
//! the backend's migrations (`<userData>` made the replay's own data directory), the items the
//! case marks as the organisation's record's answered so by the store, each call answered with the
//! clock where the recording stopped it, the record's `changeDependencies` answered from the
//! call's own table, and the packs' loops counted where the edit kicks them. Compared: the
//! answer, what the record was asked, the kicks, the bus, the effects, the pushes, the files left
//! under `<userData>/attachments`, and the rows after; what a call mints renamed on both sides in
//! order of first appearance.

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use eo_shell::core::ManualClock;
use eo_shell::core::channels::item_update::{self, Answered, DependencyRecord, Editing};
use eo_shell::core::store::{Announce, Fired, Outcome, Recorder, Store};
use eo_shell::core::supervisor::run_attachments::RunFileStore;
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, minted, strings};

const USER_DATA: &str = "<userData>";

/// The record's stand-in: each answer the recording scripted, in order, and what it was asked.
#[derive(Default)]
struct Scripted {
    answers: RefCell<VecDeque<Value>>,
    asked: RefCell<Vec<Value>>,
}

impl DependencyRecord for Scripted {
    fn change_dependencies(&self, request: Value) -> LocalFuture<Outcome<Value>> {
        let returned = self
            .answers
            .borrow_mut()
            .pop_front()
            .expect("the record was asked changeDependencies with no answer recorded");
        self.asked.borrow_mut().push(json!({
            "fn": "changeDependencies",
            "args": [request],
            "returned": returned,
        }));
        Box::pin(std::future::ready(Ok(returned)))
    }
}

/// `<userData>` made `to`, everywhere in a value.
fn swapped(value: &Value, from: &str, to: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(from, to)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| swapped(item, from, to)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), swapped(item, from, to)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The recorder's `write`: files somewhere under the data directory, for a call to name.
fn write(user_data: &Path, files: &Value) {
    for (path, text) in files.as_object().expect("files") {
        let target = user_data.join(path);
        std::fs::create_dir_all(target.parent().expect("a parent")).expect("its directory");
        std::fs::write(&target, text.as_str().expect("text")).expect("the file");
    }
}

/// Every file under `<userData>/attachments`, relative to it, in order.
fn attachment_files(user_data: &Path) -> Vec<String> {
    fn walk(root: &Path, directory: &Path, found: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, found);
            } else {
                found.push(
                    path.strip_prefix(root)
                        .expect("under the root")
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let root = user_data.join("attachments");
    let mut found = Vec::new();
    walk(&root, &root, &mut found);
    found.sort();
    found
}

/// What the recording holds one call to.
fn recorded(call: &Value) -> Value {
    json!({
        "result": call["result"],
        "record": call["record"],
        "kicks": call["kicks"],
        "fired": call["fired"],
        "effects": call["effects"],
        "pushes": call["pushes"],
        "attachmentFiles": call["attachmentFiles"],
    })
}

#[test]
fn items_update_answers_writes_stores_and_asks_the_record_as_the_typescript_handler_does() {
    let recording = common::fixture("ported-items-update.json");
    assert_eq!(recording["channels"], json!(["items:update"]));
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut calls_made = 0;
    for (number, case) in recording["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .enumerate()
    {
        let what = case["what"].as_str().unwrap_or_default();
        let user_data: PathBuf = std::env::temp_dir().join(format!(
            "eo-ported-items-update-{}-{number}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&user_data);
        std::fs::create_dir_all(&user_data).expect("a data directory");
        let here = user_data.to_string_lossy().into_owned();

        let connection = common::migrated();
        common::load(&connection, &swapped(&case["tables"], USER_DATA, &here));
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
        let kicks = Arc::new(AtomicUsize::new(0));
        let counting = Arc::clone(&kicks);
        writer.on_kick(Arc::new(move |_: &str| {
            counting.fetch_add(1, Ordering::SeqCst);
        }));
        let replicas: HashSet<String> = case["replicas"]
            .as_array()
            .expect("replicas")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let recorder = Rc::new(Recorder::default());
        let store = Rc::new(
            Store::new(
                Arc::clone(&writer),
                Rc::clone(&recorder) as Rc<dyn Announce>,
            )
            .with_replicas(Rc::new(move |item: Option<&str>| {
                item.is_some_and(|item| replicas.contains(item))
            })),
        );
        let files = Rc::new(RunFileStore {
            root: user_data.join("attachments"),
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            if let Some(files) = call.get("files") {
                write(&user_data, files);
            }
            clock.set(call["now"].as_i64().expect("now"));
            let record = Rc::new(Scripted::default());
            for asked in call["record"].as_array().expect("record") {
                record
                    .answers
                    .borrow_mut()
                    .push_back(asked["returned"].clone());
            }
            kicks.store(0, Ordering::SeqCst);
            let editing = Editing {
                store: Rc::clone(&store),
                files: Some(Rc::clone(&files)),
                record: Rc::clone(&record) as Rc<dyn DependencyRecord>,
                packs: eo_core::pack::installed()
                    .iter()
                    .map(AsRef::as_ref)
                    .collect(),
            };
            let payload = call
                .get("payload")
                .map(|payload| swapped(payload, USER_DATA, &here));
            let result =
                match runtime.block_on(item_update::answer_later(editing, payload.as_ref())) {
                    Answered::Envelope(answer) => answer,
                    Answered::HandBack => panic!("{what}: an edit handed back to a backend"),
                };
            let fired = recorder.take();
            ours.push(swapped(
                &json!({
                    "result": result,
                    "record": record.asked.borrow().clone(),
                    "kicks": kicks.load(Ordering::SeqCst),
                    "fired": fired.iter().map(Fired::recorded).collect::<Vec<_>>(),
                    "effects": fired
                        .iter()
                        .filter_map(Fired::announcement)
                        .map(|announcement| announcement.to_effect())
                        .collect::<Vec<_>>(),
                    "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
                    "attachmentFiles": attachment_files(&user_data),
                }),
                &here,
                USER_DATA,
            ));
            theirs.push(recorded(call));
            calls_made += 1;
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
        let after = swapped(&after, &here, USER_DATA);
        let _ = std::fs::remove_dir_all(&user_data);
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
        for (index, (mine, recorded_call)) in ours["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .zip(theirs["calls"].as_array().expect("calls"))
            .enumerate()
        {
            assert_eq!(
                mine,
                recorded_call,
                "{what}, call {index} ({})",
                case["calls"][index]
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
    assert!(calls_made > 70, "a recording of {calls_made} calls");
}
