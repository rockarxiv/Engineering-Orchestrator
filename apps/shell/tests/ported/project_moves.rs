//! W8 LB-1's channels (`core::channels::projects` and `record:adopt` in
//! `core::channels::record::adopt`) against what the TypeScript does.
//!
//! `apps/desktop/src/main/shell/ported.projectMoves.test.ts` records `ported-project-moves.json`:
//! on a machine's database, `createProjectCommand`, `moveProjectToRecordCommand` and
//! `undecidedProjectsCommand` with the sign-in a case names, every page a move sends answered by
//! the record's own handlers on a second database. Here the machine's calls are answered by the
//! core's projects channels over the same rows, every page they send answered by the core's
//! `record:adopt` over the record's rows, and both must answer, send, write, announce, push and
//! store the same.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::Channels;
use eo_shell::core::channels::live::{LiveSupervisor, Release};
use eo_shell::core::channels::projects::{self, moving::Handover};
use eo_shell::core::record::remote_record::LocalFuture;
use eo_shell::core::store::{Announce, Fired, Recorder, Store};
use eo_shell::core::supervisor::run_attachments::RunFileStore;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, minted, strings};

const USER_DATA: &str = "<userData>";

/// The record's supervisor, asked only where its files are kept.
struct Live {
    files: Rc<RunFileStore>,
}

impl LiveSupervisor for Live {
    fn cancel_run(&self, _: &str, _: Option<&str>) {
        panic!("a move cancelled a run")
    }
    fn pause(&self, _: bool) {
        panic!("a move paused the loop")
    }
    fn resume(&self) {
        panic!("a move resumed the loop")
    }
    fn is_paused(&self) -> bool {
        panic!("a move asked whether the loop is paused")
    }
    fn active_run_count(&self) -> f64 {
        panic!("a move counted the active runs")
    }
    fn finishing_run_count(&self) -> f64 {
        panic!("a move counted the finishing runs")
    }
    fn item_lock_held(&self, _: &str) -> bool {
        panic!("a move asked for an item's lock")
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        panic!("a move asked what blocks a dispatch")
    }
    fn notify_state_change(&self, _: Option<bool>) {}
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        panic!("a move consolidated memory")
    }
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        panic!("a move asked for a pending consolidation")
    }
    fn claim_item(&self, _: &str) -> Option<Release> {
        panic!("a move claimed an item")
    }
    fn attachments(&self) -> Option<Rc<RunFileStore>> {
        Some(Rc::clone(&self.files))
    }
}

/// The machine's sign-in as the case names it, every page answered by the core's `record:adopt`
/// on the record's database, and what each answered kept.
struct Scripted {
    handover: Value,
    record: Rc<Channels>,
    recorder: Rc<Recorder>,
    pushed: Arc<Pushed>,
    user_data: String,
    root: std::path::PathBuf,
    adopts: RefCell<Vec<Value>>,
}

impl Handover for Scripted {
    fn signed_in(&self) -> bool {
        self.handover["signedIn"] == true
    }

    fn person_id(&self) -> Option<String> {
        self.handover["personId"].as_str().map(str::to_owned)
    }

    fn person_name(&self) -> Option<String> {
        self.handover["personName"].as_str().map(str::to_owned)
    }

    fn send(&self, request: Value) -> LocalFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let mut payload = json!({ "deviceId": self.handover["deviceId"] });
            for key in ["project", "keyNextValue", "final", "abandon", "page"] {
                payload[key] = request[key].clone();
            }
            let _ = self.recorder.take();
            self.pushed.0.lock().expect("pushes").clear();
            let answer = self
                .record
                .answer_later("record:adopt", Some(&payload))
                .expect("record:adopt is answered here")
                .await;
            let fired = self.recorder.take();
            self.adopts.borrow_mut().push(unplaced(
                &json!({
                    "payload": payload,
                    "result": answer,
                    "fired": fired.iter().map(Fired::recorded).collect::<Vec<_>>(),
                    "pushes": std::mem::take(&mut *self.pushed.0.lock().expect("pushes")),
                    "stored": stored(&self.root),
                }),
                &self.user_data,
            ));
            if answer["ok"] != true {
                return Err(answer["error"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned());
            }
            if let Some(problem) = answer["data"]["problem"].as_str() {
                return Err(problem.to_owned());
            }
            Ok(answer["data"]["accepted"].clone())
        })
    }

    fn has_files(&self) -> bool {
        self.handover["files"].is_object()
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        self.handover["files"][path].as_str().map(latin1)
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

/// Every file under the record's `<userData>/attachments`, relative to `<userData>`, in order.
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
        (Value::Array(mine), Value::Array(recorded)) => Some(format!(
            "{path}: {} entries here, {} recorded",
            mine.len(),
            recorded.len()
        )),
        _ if ours == theirs => None,
        _ => Some(format!("{path}: ours {ours}, the recording's {theirs}")),
    }
}

/// A migrated database holding exactly a case's rows.
fn arranged(tables: &[String], rows: &Value) -> rusqlite::Connection {
    let connection = common::migrated();
    connection
        .execute_batch("PRAGMA foreign_keys = OFF")
        .expect("foreign keys off");
    for table in tables {
        connection
            .execute(&format!("DELETE FROM \"{table}\""), [])
            .expect("an emptied table");
    }
    common::load(&connection, rows);
    connection
        .execute_batch("PRAGMA foreign_keys = ON")
        .expect("foreign keys on");
    connection
}

#[test]
fn a_project_is_made_and_moved_as_the_typescript_makes_and_moves_it() {
    let recording = common::fixture("ported-project-moves.json");
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let channels: Vec<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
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
            std::env::temp_dir().join(format!("eo-ported-moves-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&user_data);
        std::fs::create_dir_all(&user_data).expect("a data directory");
        let user_data_text = user_data.to_string_lossy().into_owned();

        let clock = Arc::new(ManualClock::new(0));
        let device_pushed = Arc::new(Pushed::default());
        let device_writer = Arc::new(
            Writer::from_connection(
                arranged(&tables, &case["tables"]["device"]),
                Arc::clone(&clock) as _,
                Arc::clone(&device_pushed) as Arc<dyn Pusher>,
            )
            .expect("the machine's writer"),
        );
        let device = Rc::new(Store::new(
            Arc::clone(&device_writer),
            Rc::new(Recorder::default()) as Rc<dyn Announce>,
        ));
        let record_pushed = Arc::new(Pushed::default());
        let record_writer = Arc::new(
            Writer::from_connection(
                arranged(&tables, &case["tables"]["record"]),
                Arc::clone(&clock) as _,
                Arc::clone(&record_pushed) as Arc<dyn Pusher>,
            )
            .expect("the record's writer"),
        );
        let recorder = Rc::new(Recorder::default());
        let record = Rc::new(Channels::new(
            Store::new(
                Arc::clone(&record_writer),
                Rc::clone(&recorder) as Rc<dyn Announce>,
            ),
            Rc::new(Live {
                files: Rc::new(RunFileStore {
                    root: user_data.join("attachments"),
                }),
            }) as Rc<dyn LiveSupervisor>,
        ));
        let scripted = Rc::new(Scripted {
            handover: case["handover"].clone(),
            record,
            recorder,
            pushed: Arc::clone(&record_pushed),
            user_data: user_data_text.clone(),
            root: user_data.clone(),
            adopts: RefCell::new(Vec::new()),
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");

        let mut known = HashSet::new();
        strings(&case["tables"], &mut known);
        strings(&case["handover"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            let channel = call["channel"].as_str().expect("a channel");
            answered.insert(channel.to_owned());
            strings(call.get("payload").unwrap_or(&Value::Null), &mut known);
            clock.set(call["now"].as_i64().expect("now"));
            scripted.adopts.borrow_mut().clear();
            device_pushed.0.lock().expect("pushes").clear();
            let result = runtime.block_on(
                projects::answer_later(
                    Rc::clone(&device),
                    Rc::clone(&scripted) as Rc<dyn Handover>,
                    channel,
                    call.get("payload"),
                )
                .unwrap_or_else(|| panic!("{channel} is answered here")),
            );
            let adopts = std::mem::take(&mut *scripted.adopts.borrow_mut());
            for _ in &adopts {
                answered.insert("record:adopt".to_owned());
            }
            ours.push(json!({
                "result": result,
                "pushes": std::mem::take(&mut *device_pushed.0.lock().expect("pushes")),
                "adopts": adopts,
            }));
            theirs.push(json!({
                "result": call["result"],
                "pushes": call["pushes"],
                "adopts": call["adopts"],
            }));
            calls_made += 1;
        }
        let after = json!({
            "device": device_writer
                .read(|connection| Ok(common::snapshot(connection, &tables)))
                .expect("the machine's rows after"),
            "record": unplaced(
                &record_writer
                    .read(|connection| Ok(common::snapshot(connection, &tables)))
                    .expect("the record's rows after"),
                &user_data_text,
            ),
        });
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
            for part in ["result", "pushes", "adopts"] {
                assert!(
                    mine[part] == recorded_call[part],
                    "{what}, call {index} ({}): {part} differs at {}",
                    case["calls"][index]["channel"],
                    differing(&mine[part], &recorded_call[part], part).unwrap_or_default()
                );
            }
        }
        for side in ["device", "record"] {
            for table in &tables {
                assert!(
                    ours["after"][side][table] == theirs["after"][side][table],
                    "{what}: the {side}'s rows of {table} differ at {}",
                    differing(
                        &ours["after"][side][table],
                        &theirs["after"][side][table],
                        table
                    )
                    .unwrap_or_default()
                );
            }
        }
    }
    for channel in channels {
        assert!(answered.contains(channel), "{channel} was never replayed");
    }
    assert!(calls_made >= 20, "a recording of {calls_made} calls");
}
