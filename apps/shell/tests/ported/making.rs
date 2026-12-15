//! W8 LA-1 (rust/W8.md): `work:submitItem` and `work:submitPlan` answered by the core's channels
//! (`eo_core::core::channels::making`), replayed against `apps/shell/tests/fixtures/ported-making.json`,
//! which `apps/desktop/src/main/shell/ported.making.test.ts` records through the TypeScript
//! backend's handlers.
//!
//! Each case's rows loaded into a migrated database, each call answered by [`Channels`] with the
//! clock at the call's `now` and the files it names written first; its answer, the engine's
//! nudges, what it announced, its pushes and the files under `<userData>/attachments` held to the
//! recording, and every table after. No module host stands behind the creation door, as none
//! stood behind the recording's. A plan refused once its feature was written has the TypeScript
//! announce the feature's comments before it rolls them back, which the Rust does not
//! (`roles/discussion_apply.rs`): a recorded `commentPosted` of a comment no row holds after the
//! case is left out of what is compared.
//!
//! A module's creation is recorded as the pseudo-channel `modules.create`, the request
//! `StepWrites::create` makes as its payload: answered by `creation::create_item_from_module_here`
//! (`postModuleCreation` through the creation door, on this database's record), the answer itself
//! held to the recording's.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::ManualClock;
use eo_shell::core::channels::Channels;
use eo_shell::core::channels::live::{LiveSupervisor, Release};
use eo_shell::core::channels::making::creation::{ModuleRun, create_item_from_module_here};
use eo_shell::core::store::{Announce, Fired, Recorder, Store};
use eo_shell::core::supervisor::run_attachments::RunFileStore;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;
use super::core_channels::{Pushed, minted, strings};

const USER_DATA: &str = "<userData>";
const MODULE_CREATE: &str = "modules.create";

/// `modules.create`'s request answered as the core's `StepWrites::create` answers it, on a store of
/// its own over the same writer.
fn created(runtime: &tokio::runtime::Runtime, store: &Store, request: &Value) -> Value {
    let context = ModuleRun {
        module_id: request["module"]["id"].as_str().expect("a module id"),
        module_name: request["module"]["name"].as_str().expect("a module name"),
        item: &request["item"],
        run_id: request["runId"].as_str(),
    };
    runtime
        .block_on(create_item_from_module_here(
            store,
            None,
            &context,
            &request["creation"],
            request["atCap"] == Value::Bool(true),
        ))
        .expect("a creation never throws")
}

struct Live {
    files: Rc<RunFileStore>,
    nudges: RefCell<Vec<Value>>,
}

impl LiveSupervisor for Live {
    fn cancel_run(&self, _: &str, _: Option<&str>) {
        panic!("filing work cancelled a run")
    }
    fn pause(&self, _: bool) {
        panic!("filing work paused the loop")
    }
    fn resume(&self) {
        panic!("filing work resumed the loop")
    }
    fn is_paused(&self) -> bool {
        panic!("filing work asked whether the loop is paused")
    }
    fn active_run_count(&self) -> f64 {
        panic!("filing work counted the active runs")
    }
    fn finishing_run_count(&self) -> f64 {
        panic!("filing work counted the finishing runs")
    }
    fn item_lock_held(&self, _: &str) -> bool {
        panic!("filing work asked for an item's lock")
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        panic!("filing work asked what blocks a dispatch")
    }
    fn notify_state_change(&self, promptly: Option<bool>) {
        let args = promptly.map_or_else(Vec::new, |promptly| vec![json!(promptly)]);
        self.nudges
            .borrow_mut()
            .push(json!({ "fn": "notifyStateChange", "args": args }));
    }
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        panic!("filing work consolidated memory")
    }
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        panic!("filing work asked for a pending consolidation")
    }
    fn claim_item(&self, _: &str) -> Option<Release> {
        panic!("filing work claimed an item")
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

/// Every file under `<userData>/attachments`, relative to it, in order.
fn attachment_files(user_data: &Path) -> Value {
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
    json!(found)
}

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

/// The recording's announcements, less a comment announced and then rolled back with its plan.
fn kept_announcements(fired: &Value, after: &Value) -> Value {
    let held: HashSet<&str> = after["comments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["id"].as_str())
        .collect();
    Value::Array(
        fired
            .as_array()
            .into_iter()
            .flatten()
            .filter(|each| {
                each["bus"] != "commentPosted"
                    || each["comment"]["id"]
                        .as_str()
                        .is_some_and(|id| held.contains(id))
            })
            .cloned()
            .collect(),
    )
}

fn recorded(call: &Value, after: &Value) -> Value {
    json!({
        "result": call["result"],
        "engine": call["engine"],
        "fired": kept_announcements(&call["fired"], after),
        "pushes": call["pushes"],
        "attachmentFiles": call["attachmentFiles"],
    })
}

#[test]
fn filing_work_answers_as_the_typescript_handlers_do() {
    let recording = common::fixture("ported-making.json");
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
            std::env::temp_dir().join(format!("eo-ported-making-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&user_data);
        std::fs::create_dir_all(&user_data).expect("a data directory");
        let user_data_text = user_data.to_string_lossy().into_owned();

        let connection = common::migrated();
        connection
            .execute_batch("PRAGMA foreign_keys = OFF")
            .expect("foreign keys off");
        for table in &tables {
            connection
                .execute(&format!("DELETE FROM \"{table}\""), [])
                .expect("an emptied table");
        }
        common::load(&connection, &case["tables"]);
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
        let creating = Store::new(
            Arc::clone(&writer),
            Rc::clone(&recorder) as Rc<dyn Announce>,
        );
        let live = Rc::new(Live {
            files: Rc::new(RunFileStore {
                root: user_data.join("attachments"),
            }),
            nudges: RefCell::new(Vec::new()),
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
            if let Some(files) = call["files"].as_object() {
                for (path, text) in files {
                    let target = user_data.join(path);
                    std::fs::create_dir_all(target.parent().expect("a parent"))
                        .expect("its directory");
                    std::fs::write(&target, text.as_str().expect("text")).expect("the file");
                }
            }
            clock.set(call["now"].as_i64().expect("now"));
            let payload = call
                .get("payload")
                .map(|payload| placed(payload, &user_data_text));
            let result = if channel == MODULE_CREATE {
                created(&runtime, &creating, payload.as_ref().expect("a request"))
            } else {
                runtime.block_on(
                    handlers
                        .answer_later(channel, payload.as_ref())
                        .unwrap_or_else(|| panic!("{channel} is answered here")),
                )
            };
            let fired = recorder.take();
            ours.push(unplaced(
                &json!({
                    "result": result,
                    "engine": std::mem::take(&mut *live.nudges.borrow_mut()),
                    "fired": fired.iter().map(Fired::recorded).collect::<Vec<_>>(),
                    "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
                    "attachmentFiles": attachment_files(&user_data),
                }),
                &user_data_text,
            ));
            theirs.push(recorded(call, &case["after"]));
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
            for part in ["result", "engine", "fired", "pushes", "attachmentFiles"] {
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
    assert!(calls_made >= 40, "a recording of {calls_made} calls");
}
