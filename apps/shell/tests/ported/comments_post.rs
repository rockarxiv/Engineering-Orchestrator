//! `comments:post` answered in the core (rust/eo-core/src/core/channels/comments.rs, rust/W8.md
//! C3) against what the TypeScript's `postCommentCommand` does, recorded by
//! `apps/desktop/src/main/shell/ported.commentsPost.test.ts`.
//!
//! As `core_channels.rs` replays the other core channels: each case's rows loaded into a database
//! built from the backend's migrations, each call answered through [`Channels`] with the clock
//! where the recording stopped it, and the running supervisor answered from the call's own table.
//! Besides: the files a call stages or names are laid down under a data directory of the replay's
//! own, which stands where the recording wrote `<userData>`; a steer the recording's backend took
//! `late` milliseconds over is one that is not ready when first asked and moves the clock on when
//! it is; what a post sets going and does not wait for (a late steer's account, a resume) runs
//! to its end before the call is compared; and the files left under `<userData>/attachments` must
//! be the recording's.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::task::Poll;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::Channels;
use eo_shell::core::channels::live::{LiveSupervisor, Release};
use eo_shell::core::clock::Clock;
use eo_shell::core::store::{Announce, Fired, Outcome, Recorder, Store, Thrown};
use eo_shell::core::supervisor::run_attachments::RunFileStore;
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, Table, minted, strings};

const USER_DATA: &str = "<userData>";

/// The supervisor a post reaches: the call's table, a clock the waits move, the work a post set
/// going, and the attachment store under the replay's data directory.
struct Live {
    table: Table,
    clock: Arc<ManualClock>,
    spawned: RefCell<Vec<LocalFuture<()>>>,
    files: Rc<RunFileStore>,
}

impl LiveSupervisor for Live {
    fn cancel_run(&self, run_id: &str, cancellation: Option<&str>) {
        self.table.cancel_run(run_id, cancellation);
    }
    fn pause(&self, cancel_running: bool) {
        self.table.pause(cancel_running);
    }
    fn resume(&self) {
        self.table.resume();
    }
    fn is_paused(&self) -> bool {
        self.table.is_paused()
    }
    fn active_run_count(&self) -> f64 {
        self.table.active_run_count()
    }
    fn finishing_run_count(&self) -> f64 {
        self.table.finishing_run_count()
    }
    fn item_lock_held(&self, item_id: &str) -> bool {
        self.table.item_lock_held(item_id)
    }
    fn dispatch_blocker_for(&self, item_id: &str) -> Value {
        self.table.dispatch_blocker_for(item_id)
    }
    fn notify_state_change(&self, promptly: Option<bool>) {
        self.table.notify_state_change(promptly);
    }
    fn consolidate_memory_now(&self, scope: &Value) -> Value {
        self.table.consolidate_memory_now(scope)
    }
    fn memory_consolidation_pending(&self, scope: &Value) -> Value {
        self.table.memory_consolidation_pending(scope)
    }
    fn claim_item(&self, item_id: &str) -> Option<Release> {
        self.table.claim_item(item_id)
    }
    /// A wait that moves the clock on only when it is waited on: a steer that answers at once
    /// leaves the clock where it was, as the recording's race did.
    fn sleep(&self, ms: u64) -> LocalFuture<()> {
        let clock = Arc::clone(&self.clock);
        Box::pin(async move {
            clock.advance(ms as i64);
        })
    }
    fn resume_item(&self, item_id: &str) -> LocalFuture<Outcome<()>> {
        let answer = self.table.ask("resumeItem", vec![json!(item_id)], true);
        let thrown = answer
            .get("throws")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Box::pin(async move {
            match thrown {
                Some(error) => Err(Thrown(error)),
                None => Ok(()),
            }
        })
    }
    fn steer_run(&self, run_id: &str, message: Value) -> LocalFuture<Value> {
        let answer = self
            .table
            .ask("steerRun", vec![json!(run_id), message], true);
        let Some(late) = answer.get("late").and_then(Value::as_i64) else {
            return Box::pin(std::future::ready(answer));
        };
        let returned = answer["returned"].clone();
        let clock = Arc::clone(&self.clock);
        let started = clock.now_ms();
        let asked = Cell::new(false);
        Box::pin(std::future::poll_fn(move |context| {
            if asked.replace(true) {
                clock.set(started + late);
                Poll::Ready(returned.clone())
            } else {
                context.waker().wake_by_ref();
                Poll::Pending
            }
        }))
    }
    fn spawn(&self, work: LocalFuture<()>) {
        self.spawned.borrow_mut().push(work);
    }
    fn attachments(&self) -> Option<Rc<RunFileStore>> {
        Some(Rc::clone(&self.files))
    }
}

/// `<userData>` made the replay's directory, everywhere in a payload.
fn placed(value: &Value, user_data: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(USER_DATA, user_data)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| placed(item, user_data)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), placed(item, user_data)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The replay's directory made `<userData>` again, everywhere in what it made.
fn unplaced(value: &Value, user_data: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(user_data, USER_DATA)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| unplaced(item, user_data)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), unplaced(item, user_data)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The recorder's `stage`: each file a person staged, as `attachments:stage` keeps it.
fn stage(user_data: &Path, staged: &Value) {
    let directory = user_data.join("attachments").join("staging");
    std::fs::create_dir_all(&directory).expect("the staging directory");
    for file in staged.as_array().expect("staged files") {
        let id = file["id"].as_str().expect("id");
        let name = file["name"].as_str().expect("name");
        // Latin-1, as the recorder's `Buffer.from(data, "latin1")`.
        let data: Vec<u8> = file["data"]
            .as_str()
            .expect("data")
            .chars()
            .map(|c| u8::try_from(u32::from(c)).expect("a latin-1 character"))
            .collect();
        std::fs::write(directory.join(format!("{id}.bin")), &data).expect("the staged bytes");
        let mime_type = if name.ends_with(".png") {
            "image/png"
        } else if name.ends_with(".md") {
            "text/markdown"
        } else {
            "text/plain"
        };
        let metadata = json!({
            "id": id,
            "name": name,
            "mimeType": mime_type,
            "size": file.get("size").cloned().unwrap_or(json!(data.len())),
            "kind": if mime_type.starts_with("image/") { "image" } else { "file" },
            "stagedAt": 1,
        });
        std::fs::write(directory.join(format!("{id}.json")), metadata.to_string())
            .expect("the staged metadata");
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
        "supervisor": call["supervisor"],
        "fired": call["fired"],
        "effects": call["effects"],
        "pushes": call["pushes"],
        "attachmentFiles": call["attachmentFiles"],
    })
}

#[test]
fn comments_post_answers_writes_stores_and_asks_as_the_typescript_handler_does() {
    let recording = common::fixture("ported-comments-post.json");
    assert_eq!(recording["channels"], json!(["comments:post"]));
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
            "eo-ported-comments-post-{}-{number}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&user_data);
        std::fs::create_dir_all(&user_data).expect("a data directory");
        let user_data_text = user_data.to_string_lossy().into_owned();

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
        let store = Store::new(
            Arc::clone(&writer),
            Rc::clone(&recorder) as Rc<dyn Announce>,
        );
        let live = Rc::new(Live {
            table: Table::default(),
            clock: Arc::clone(&clock),
            spawned: RefCell::new(Vec::new()),
            files: Rc::new(RunFileStore {
                root: user_data.join("attachments"),
            }),
        });
        let handlers = Channels::new(store, Rc::clone(&live) as Rc<dyn LiveSupervisor>);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            strings(call.get("stage").unwrap_or(&Value::Null), &mut known);
            if let Some(staged) = call.get("stage") {
                stage(&user_data, staged);
            }
            if let Some(files) = call.get("files") {
                write(&user_data, files);
            }
            clock.set(call["now"].as_i64().expect("now"));
            live.table.load(&call["supervisor"]);
            let payload = call
                .get("payload")
                .map(|payload| placed(payload, &user_data_text));
            let result = runtime.block_on(
                handlers
                    .answer_later("comments:post", payload.as_ref())
                    .expect("comments:post is answered here"),
            );
            // What the post set going and nobody awaited, run to its end.
            loop {
                let spawned = std::mem::take(&mut *live.spawned.borrow_mut());
                if spawned.is_empty() {
                    break;
                }
                for work in spawned {
                    runtime.block_on(work);
                }
            }
            let fired = recorder.take();
            ours.push(unplaced(
                &json!({
                    "result": result,
                    "supervisor": live.table.asked.borrow().clone(),
                    "fired": fired.iter().map(Fired::recorded).collect::<Vec<_>>(),
                    "effects": fired
                        .iter()
                        .filter_map(Fired::announcement)
                        .map(|announcement| announcement.to_effect())
                        .collect::<Vec<_>>(),
                    "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
                    "attachmentFiles": attachment_files(&user_data),
                }),
                &user_data_text,
            ));
            theirs.push(recorded(call));
            calls_made += 1;
        }
        let after = writer
            .read(|connection| Ok(common::snapshot(connection, &tables)))
            .expect("the rows after");
        let after = unplaced(&after, &user_data_text);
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
    assert!(calls_made > 50, "a recording of {calls_made} calls");
}
