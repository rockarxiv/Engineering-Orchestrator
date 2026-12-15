//! W8 C9's channels (`core::channels::record`) against what the TypeScript backend answers.
//!
//! `apps/desktop/src/main/shell/ported.record.test.ts` records `ported-record.json` through
//! `registerAllHandlers` and `dispatchIpc`, as a headless record server registers and dispatches
//! them: what a signed-in desktop asks its record in the `org-*` scenarios, in their order, then
//! every other command and channel of the slice. Here every call is answered on the core's
//! channels over the same rows and files, and must answer, write, announce, push and store the
//! same.

use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::Channels;
use eo_shell::core::channels::live::{LiveSupervisor, Release};
use eo_shell::core::store::{Announce, Fired, Recorder, Store};
use eo_shell::core::supervisor::run_attachments::RunFileStore;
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
        panic!("a record channel cancelled a run")
    }
    fn pause(&self, _: bool) {
        panic!("a record channel paused the loop")
    }
    fn resume(&self) {
        panic!("a record channel resumed the loop")
    }
    fn is_paused(&self) -> bool {
        panic!("a record channel asked whether the loop is paused")
    }
    fn active_run_count(&self) -> f64 {
        panic!("a record channel counted the active runs")
    }
    fn finishing_run_count(&self) -> f64 {
        panic!("a record channel counted the finishing runs")
    }
    fn item_lock_held(&self, _: &str) -> bool {
        panic!("a record channel asked for an item's lock")
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        panic!("a record channel asked what blocks a dispatch")
    }
    fn notify_state_change(&self, _: Option<bool>) {}
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        panic!("a record channel consolidated memory")
    }
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        panic!("a record channel asked for a pending consolidation")
    }
    fn claim_item(&self, _: &str) -> Option<Release> {
        panic!("a record channel claimed an item")
    }
    fn attachments(&self) -> Option<Rc<RunFileStore>> {
        Some(Rc::clone(&self.files))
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

/// Every file under `<userData>/attachments`, relative to `<userData>` and in order, with what
/// it holds.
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
    found.sort();
    Value::Array(
        found
            .into_iter()
            .map(|(path, text)| json!([path, text]))
            .collect(),
    )
}

/// Where two values first differ, for a failure a person can read.
fn differing(ours: &Value, theirs: &Value, path: &str) -> Option<String> {
    match (ours, theirs) {
        (Value::Object(mine), Value::Object(recorded)) => {
            let mut keys: Vec<&String> = mine.keys().chain(recorded.keys()).collect();
            keys.sort();
            keys.dedup();
            keys.into_iter().find_map(|key| {
                differing(
                    mine.get(key).unwrap_or(&Value::Null),
                    recorded.get(key).unwrap_or(&Value::Null),
                    &format!("{path}.{key}"),
                )
                .or_else(|| {
                    (mine.contains_key(key) != recorded.contains_key(key))
                        .then(|| format!("{path}.{key}: present on one side only"))
                })
            })
        }
        (Value::Array(mine), Value::Array(recorded)) if mine.len() == recorded.len() => mine
            .iter()
            .zip(recorded)
            .enumerate()
            .find_map(|(index, (mine, recorded))| {
                differing(mine, recorded, &format!("{path}[{index}]"))
            }),
        _ if ours == theirs => None,
        _ => Some(format!("{path}: ours {ours}, the recording's {theirs}")),
    }
}

fn recorded(call: &Value) -> Value {
    json!({
        "result": call["result"],
        "fired": call["fired"],
        "pushes": call["pushes"],
        "stored": call["stored"],
    })
}

#[test]
fn the_record_answers_a_device_as_the_typescript_handlers_do() {
    let recording = common::fixture("ported-record.json");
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
            std::env::temp_dir().join(format!("eo-ported-record-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&user_data);
        std::fs::create_dir_all(&user_data).expect("a data directory");
        let user_data_text = user_data.to_string_lossy().into_owned();
        for file in case["stored"].as_array().expect("stored files") {
            let target = user_data.join(file[0].as_str().expect("a path"));
            std::fs::create_dir_all(target.parent().expect("a parent")).expect("its directory");
            std::fs::write(&target, latin1(file[1].as_str().expect("bytes"))).expect("the file");
        }

        let connection = common::migrated();
        // The rows a migration seeds are not the recording's: every table starts as the case has it.
        connection
            .execute_batch("PRAGMA foreign_keys = OFF")
            .expect("foreign keys off");
        for table in &tables {
            connection
                .execute(&format!("DELETE FROM \"{table}\""), [])
                .expect("an emptied table");
        }
        common::load(&connection, &placed(&case["tables"], &user_data_text));
        connection
            .execute_batch("PRAGMA foreign_keys = ON")
            .expect("foreign keys on");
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
            let channel = call["channel"].as_str().expect("a channel");
            assert!(channels.contains(&channel), "{channel} is not the slice's");
            answered.insert(channel.to_owned());
            strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            clock.set(call["now"].as_i64().expect("now"));
            let payload = call
                .get("payload")
                .map(|payload| placed(payload, &user_data_text));
            let result = runtime.block_on(
                handlers
                    .answer_later(channel, payload.as_ref())
                    .unwrap_or_else(|| panic!("{channel} is answered here")),
            );
            let fired = recorder.take();
            ours.push(unplaced(
                &json!({
                    "result": result,
                    "fired": fired.iter().map(Fired::recorded).collect::<Vec<_>>(),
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
            for part in ["result", "fired", "pushes", "stored"] {
                assert!(
                    mine[part] == recorded_call[part],
                    "{what}, call {index} ({}): {part} differs at {}",
                    case["calls"][index]["channel"],
                    differing(&mine[part], &recorded_call[part], part).unwrap_or_default()
                );
            }
        }
        for table in &tables {
            assert!(
                ours["after"][table] == theirs["after"][table],
                "{what}: the rows of {table} differ at {}",
                differing(&ours["after"][table], &theirs["after"][table], table)
                    .unwrap_or_default()
            );
        }
    }
    for channel in channels {
        assert!(answered.contains(channel), "{channel} was never replayed");
    }
    assert!(calls_made >= 119, "a recording of {calls_made} calls");
}
