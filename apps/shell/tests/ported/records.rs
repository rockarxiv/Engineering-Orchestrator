//! W8 C2's channels (`core::channels::records`) against what the TypeScript backend answers.
//!
//! `apps/desktop/src/main/shell/ported.records.test.ts` records `ported-records.json` through
//! `registerAllHandlers` and `dispatchIpc`, with the machine's zone held to the recording's: the
//! reads, a person's memory writes and what is read around them, a skill's version put back, a
//! comment's delete with its Jira half, and the files with the dialogs around them. Here every
//! call is answered on the core's channels over the same rows and files, the machine's dialogs
//! answered from the call's script and Jira's half (`call pack.items.deleteJiraComment`) from the
//! call's own, and must answer, write, announce, push, store and ask the same. `guards:runMemory`
//! reads the machine, so only its shape is held to.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use eo_shell::core::ManualClock;
use eo_shell::core::channels::Channels;
use eo_shell::core::channels::live::{LiveSupervisor, Release};
use eo_shell::core::machine::{Asked, Machine};
use eo_shell::core::store::{Announce, Fired, Recorder, Store};
use eo_shell::core::supervisor::run_attachments::RunFileStore;
use eo_shell::core::supervisor::seams::{LocalFuture, Pack};
use eo_shell::core::supervisor::side_call_slots::AbortSignal;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, minted, strings};

const USER_DATA: &str = "<userData>";

/// The supervisor the files are kept beside; nothing else of it is asked.
struct Live {
    files: Rc<RunFileStore>,
}

impl LiveSupervisor for Live {
    fn cancel_run(&self, _: &str, _: Option<&str>) {
        panic!("a records channel cancelled a run")
    }
    fn pause(&self, _: bool) {
        panic!("a records channel paused the loop")
    }
    fn resume(&self) {
        panic!("a records channel resumed the loop")
    }
    fn is_paused(&self) -> bool {
        panic!("a records channel asked whether the loop is paused")
    }
    fn active_run_count(&self) -> f64 {
        panic!("a records channel counted the active runs")
    }
    fn finishing_run_count(&self) -> f64 {
        panic!("a records channel counted the finishing runs")
    }
    fn item_lock_held(&self, _: &str) -> bool {
        panic!("a records channel asked for an item's lock")
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        panic!("a records channel asked what blocks a dispatch")
    }
    fn notify_state_change(&self, _: Option<bool>) {}
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        panic!("a records channel consolidated memory")
    }
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        panic!("a records channel asked for a pending consolidation")
    }
    fn claim_item(&self, _: &str) -> Option<Release> {
        panic!("a records channel claimed an item")
    }
    fn attachments(&self) -> Option<Rc<RunFileStore>> {
        Some(Rc::clone(&self.files))
    }
}

/// The shell's dialogs, answered from the call's script; what the shell answers where nobody
/// does (`platform/shell.ts`) where it has none.
#[derive(Default)]
struct Dialogs {
    script: Mutex<serde_json::Map<String, Value>>,
    asked: Mutex<Vec<Value>>,
}

fn fallback(method: &str) -> Value {
    match method {
        "pickFile" => json!([]),
        "openPath" => json!("EO's shell could not open it."),
        _ => Value::Null,
    }
}

impl Machine for Dialogs {
    fn perform(&self, method: &str, args: Value) {
        self.asked
            .lock()
            .expect("asked")
            .push(json!({ "method": method, "args": args }));
    }

    fn ask(&self, method: &str, args: Value) -> Asked {
        let answer = self
            .script
            .lock()
            .expect("script")
            .get_mut(method)
            .and_then(Value::as_array_mut)
            .filter(|queue| !queue.is_empty())
            .map(|queue| queue.remove(0));
        self.asked.lock().expect("asked").push(json!({
            "method": method,
            "args": args,
            "returned": answer.clone().unwrap_or_else(|| fallback(method)),
        }));
        let method = method.to_owned();
        Box::pin(async move { answer.ok_or_else(|| format!("nobody answered {method}")) })
    }
}

/// Jira's half of a comment's delete, answered from the call's script.
#[derive(Default)]
struct Jira {
    script: std::cell::RefCell<Value>,
    deletes: std::cell::RefCell<VecDeque<Value>>,
}

impl Pack for Jira {
    fn call(
        &self,
        kind: &str,
        method: &str,
        _: Value,
        _: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        assert_eq!(
            (kind, method),
            ("items", "deleteJiraComment"),
            "a records channel asked the pack's {kind}.{method}"
        );
        let script = self.script.borrow().clone();
        let answer = if let Some(reason) = script.get("unconnected") {
            json!({ "outcome": "unconnected", "problem": reason })
        } else {
            match self.deletes.borrow_mut().pop_front() {
                Some(next) if next["outcome"] == "failed" => {
                    json!({ "outcome": "failed", "problem": next["problem"] })
                }
                _ => json!({ "outcome": "deleted" }),
            }
        };
        Box::pin(std::future::ready(Ok(answer)))
    }
}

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

fn latin1(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| u8::try_from(u32::from(c)).expect("a latin-1 character"))
        .collect()
}

fn stage(user_data: &Path, staged: &Value) {
    let directory = user_data.join("attachments").join("staging");
    std::fs::create_dir_all(&directory).expect("the staging directory");
    for file in staged.as_array().expect("staged files") {
        let id = file["id"].as_str().expect("id");
        let name = file["name"].as_str().expect("name");
        let data = latin1(file["data"].as_str().expect("data"));
        std::fs::write(directory.join(format!("{id}.bin")), &data).expect("the staged bytes");
        let mime_type = if name.ends_with(".png") {
            "image/png"
        } else {
            "text/plain"
        };
        let metadata = json!({
            "id": id,
            "name": name,
            "mimeType": mime_type,
            "size": data.len(),
            "kind": if mime_type.starts_with("image/") { "image" } else { "file" },
            "stagedAt": 1,
        });
        std::fs::write(directory.join(format!("{id}.json")), metadata.to_string())
            .expect("the staged metadata");
    }
}

fn write(user_data: &Path, path: &str, bytes: &[u8]) {
    let target = user_data.join(path);
    std::fs::create_dir_all(target.parent().expect("a parent")).expect("its directory");
    std::fs::write(&target, bytes).expect("the file");
}

/// Every file under `<userData>/attachments` and `<userData>/out`, relative to `<userData>` and
/// in order, with what it holds.
fn stored(user_data: &Path) -> Value {
    fn walk(root: &Path, directory: &Path, found: &mut Vec<(String, String)>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, found);
            } else {
                let bytes = std::fs::read(&path).expect("a stored file");
                found.push((
                    path.strip_prefix(root)
                        .expect("under the root")
                        .to_string_lossy()
                        .replace('\\', "/"),
                    bytes.iter().map(|byte| char::from(*byte)).collect(),
                ));
            }
        }
    }
    let mut found = Vec::new();
    walk(user_data, &user_data.join("attachments"), &mut found);
    walk(user_data, &user_data.join("out"), &mut found);
    found.sort();
    Value::Array(
        found
            .into_iter()
            .map(|(path, text)| json!([path, text]))
            .collect(),
    )
}

/// `shapeOf(value)`: what `guards:runMemory`'s answer holds, without the machine's figures. Its
/// `reason` is text where the machine cannot contain a run and null where it can, which is the
/// machine's too, so it is held as either.
fn shape_of(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(shape_of).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| {
                    let shape = if key == "reason" && (item.is_null() || item.is_string()) {
                        json!("string or null")
                    } else {
                        shape_of(item)
                    };
                    (key.clone(), shape)
                })
                .collect(),
        ),
        Value::Null => json!("null"),
        Value::Bool(_) => json!("boolean"),
        Value::Number(_) => json!("number"),
        Value::String(_) => json!("string"),
    }
}

fn recorded(call: &Value) -> Value {
    json!({
        "result": call["result"],
        "machineAsked": call["machineAsked"],
        "fired": call["fired"],
        "effects": call["effects"],
        "pushes": call["pushes"],
        "stored": call["stored"],
    })
}

#[test]
fn records_memory_and_files_answer_write_store_and_ask_as_the_typescript_handlers_do() {
    let recording = common::fixture("ported-records.json");
    let zone = recording["zone"].as_str().expect("the recording's zone");
    eo_shell::core::jobs::item::with_local_zone(zone, || replay(&recording));
}

fn replay(recording: &Value) {
    let channels: Vec<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut answered = HashSet::new();
    let mut calls_made = 0;
    for (number, case) in recording["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .enumerate()
    {
        let what = case["what"].as_str().unwrap_or_default();
        let user_data =
            std::env::temp_dir().join(format!("eo-ported-records-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&user_data);
        std::fs::create_dir_all(&user_data).expect("a data directory");
        let user_data_text = user_data.to_string_lossy().into_owned();
        for file in case["stored"].as_array().expect("stored files") {
            let path = file[0].as_str().expect("a path");
            write(&user_data, path, &latin1(file[1].as_str().expect("bytes")));
        }

        let connection = common::migrated();
        common::load(&connection, &placed(&case["tables"], &user_data_text));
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
        let replicas: HashSet<String> = case["replicas"]
            .as_array()
            .expect("replicas")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let store = Store::new(
            Arc::clone(&writer),
            Rc::clone(&recorder) as Rc<dyn Announce>,
        )
        .with_replicas(Rc::new(move |item: Option<&str>| {
            item.is_some_and(|item| replicas.contains(item))
        }));
        let live = Rc::new(Live {
            files: Rc::new(RunFileStore {
                root: user_data.join("attachments"),
            }),
        });
        let dialogs = Arc::new(Dialogs::default());
        let jira = Rc::new(Jira::default());
        let handlers = Channels::new(store, Rc::clone(&live) as Rc<dyn LiveSupervisor>)
            .with_pack(Rc::clone(&jira) as Rc<dyn Pack>)
            .with_machine(Arc::clone(&dialogs) as Arc<dyn Machine>);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            let channel = call["channel"].as_str().expect("a channel");
            assert!(channels.contains(&channel), "{channel} is not the slice's");
            answered.insert(channel.to_owned());
            strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            strings(call.get("stage").unwrap_or(&Value::Null), &mut known);
            if let Some(staged) = call.get("stage") {
                stage(&user_data, staged);
            }
            if let Some(files) = call.get("files").and_then(Value::as_object) {
                for (path, text) in files {
                    write(&user_data, path, text.as_str().expect("text").as_bytes());
                }
            }
            clock.set(call["now"].as_i64().expect("now"));
            *dialogs.script.lock().expect("script") =
                placed(call.get("machine").unwrap_or(&json!({})), &user_data_text)
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
            dialogs.asked.lock().expect("asked").clear();
            let script = call.get("jira").cloned().unwrap_or(Value::Null);
            *jira.deletes.borrow_mut() = script
                .as_array()
                .map(|deletes| deletes.iter().cloned().collect())
                .unwrap_or_default();
            *jira.script.borrow_mut() = script;
            let payload = call
                .get("payload")
                .map(|payload| placed(payload, &user_data_text));
            let result = runtime.block_on(
                handlers
                    .answer_later(channel, payload.as_ref())
                    .unwrap_or_else(|| panic!("{channel} is answered here")),
            );
            let result = if channel == "guards:runMemory" {
                json!({ "shape": shape_of(&result) })
            } else {
                result
            };
            let fired = recorder.take();
            ours.push(unplaced(
                &json!({
                    "result": result,
                    "machineAsked": dialogs.asked.lock().expect("asked").clone(),
                    "fired": fired.iter().map(Fired::recorded).collect::<Vec<_>>(),
                    "effects": fired
                        .iter()
                        .filter_map(Fired::announcement)
                        .map(|announcement| announcement.to_effect())
                        .collect::<Vec<_>>(),
                    "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
                    "stored": stored(&user_data),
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
                "{what}, call {index} ({} {})",
                case["calls"][index]["channel"],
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
    for channel in channels {
        assert!(answered.contains(channel), "{channel} was never replayed");
    }
    assert!(calls_made > 100, "a recording of {calls_made} calls");
}
