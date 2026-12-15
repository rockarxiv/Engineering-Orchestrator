//! A pipeline exported, checked and imported in the core (rust/eo-core/src/core/channels/transfer/,
//! rust/W8.md C7), against what the TypeScript does, recorded by
//! `apps/desktop/src/main/shell/ported.pipelineTransfer.test.ts` through the real handlers and
//! the real module host.
//!
//! Each case's rows are loaded into a database built from the backend's migrations; each call is
//! answered through [`Channels`] with the clock where the recording stopped it, the backends the
//! call says are signed in, the dialogs answered from the call's script, and an imported module's
//! tests run by `node` on the same `moduleHost.mjs`, on a [`LocalSet`] as the core's actor runs
//! them. `"$pipeline"` and `"$document"` in a payload are this replay's own last imported
//! pipeline and exported text, so an export is imported as the Rust wrote it. Every call must
//! answer, push, ask the machine and write its file as recorded — the exported text byte for
//! byte, with the ids each side minted named by order of first appearance — and the rows after
//! must be the recording's. Nothing may be handed back to the backend: the recording holds only
//! documents the core judges.
//!
//! Skipped, saying so, where this machine has no Node.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use eo_shell::core::channels::Channels;
use eo_shell::core::channels::gallery::Seams;
use eo_shell::core::channels::live::LiveSupervisor;
use eo_shell::core::channels::transfer;
use eo_shell::core::jobs::module_host::{KeychainSource, ModuleHost, ModuleHostCommand};
use eo_shell::core::machine::{Asked, Machine};
use eo_shell::core::store::{Outcome, Recorder};
use eo_shell::core::supervisor::seams::LocalFuture;
use eo_shell::core::{ManualClock, TokioTimers};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};
use tokio::task::LocalSet;

use super::common;
use super::core_channels::{Pushed, Table};
use super::pipeline_sections::{known_ids, minted, store};

const USER_DATA: &str = "<userData>";

/// The recording's machine: the backends each call is answered with. The gallery's bundled set
/// and its index are not asked for here.
struct Recorded(Rc<RefCell<Vec<String>>>);

impl Seams for Recorded {
    fn signed_in(&self) -> LocalFuture<Outcome<Vec<String>>> {
        Box::pin(std::future::ready(Ok(self.0.borrow().clone())))
    }
    fn directory(&self) -> Outcome<PathBuf> {
        panic!("an export or an import asked where the gallery's templates are")
    }
    fn fetch_index(&self, url: String) -> LocalFuture<Option<Value>> {
        panic!("an export or an import fetched {url}")
    }
}

/// The shell's dialogs, answered from the call's script; what the shell answers where nobody
/// does (`platform/shell.ts`) where it has none.
#[derive(Default)]
struct Dialogs {
    script: Mutex<serde_json::Map<String, Value>>,
    asked: Mutex<Vec<Value>>,
}

impl Machine for Dialogs {
    fn perform(&self, method: &str, args: Value) {
        panic!("an export or an import performed {method}({args})")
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
        let fallback = match method {
            "pickFile" => json!([]),
            _ => Value::Null,
        };
        self.asked.lock().expect("asked").push(json!({
            "method": method,
            "args": args,
            "returned": answer.clone().unwrap_or(fallback),
        }));
        let method = method.to_owned();
        Box::pin(async move { answer.ok_or_else(|| format!("nobody answered {method}")) })
    }
}

/// The TypeScript's own module host, run by `node`, or `None` where this machine has no Node.
fn module_host(user_data: PathBuf) -> Option<ModuleHost> {
    let host_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../desktop/src/main/modules/moduleHost.mjs")
        .canonicalize()
        .ok()?;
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

/// Every string of `value` with `from` made `to`.
fn replaced(value: &Value, from: &str, to: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(from, to)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| replaced(item, from, to)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.replace(from, to), replaced(item, from, to)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// `"$pipeline"` and `"$document"` in a payload: this replay's last imported pipeline and
/// exported text.
fn resolved(
    payload: Option<&Value>,
    pipeline: Option<&String>,
    document: Option<&String>,
) -> Option<Value> {
    let payload = payload?;
    let text = payload
        .to_string()
        .replace("\"$pipeline\"", &json!(pipeline).to_string())
        .replace("\"$document\"", &json!(document).to_string());
    Some(serde_json::from_str(&text).expect("a payload"))
}

/// Where two values first differ, and what each holds there: a long text shown around the
/// character, since an exported document is one string of some thousands.
fn difference(ours: &Value, theirs: &Value, at: &str) -> String {
    match (ours, theirs) {
        (Value::Object(mine), Value::Object(recorded)) => {
            let mut keys: Vec<&String> = mine.keys().chain(recorded.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                let (mine, recorded) = (
                    mine.get(key).unwrap_or(&Value::Null),
                    recorded.get(key).unwrap_or(&Value::Null),
                );
                if mine != recorded {
                    return difference(mine, recorded, &format!("{at}.{key}"));
                }
            }
            format!("{at}: the same keys in another order")
        }
        (Value::Array(mine), Value::Array(recorded)) => {
            for (index, (mine, recorded)) in mine.iter().zip(recorded).enumerate() {
                if mine != recorded {
                    return difference(mine, recorded, &format!("{at}[{index}]"));
                }
            }
            format!(
                "{at}: {} here, {} recorded; the first beyond: {}",
                mine.len(),
                recorded.len(),
                mine.get(recorded.len())
                    .or_else(|| recorded.get(mine.len()))
                    .unwrap_or(&Value::Null)
            )
        }
        (Value::String(mine), Value::String(recorded)) => {
            let same = mine
                .chars()
                .zip(recorded.chars())
                .take_while(|(a, b)| a == b)
                .count();
            let around = |text: &str| -> String {
                text.chars()
                    .skip(same.saturating_sub(160))
                    .take(400)
                    .collect()
            };
            format!(
                "{at}, from character {same}:\n  here:     {:?}\n  recorded: {:?}",
                around(mine),
                around(recorded)
            )
        }
        _ => format!("{at}:\n  here:     {ours}\n  recorded: {theirs}"),
    }
}

/// `value` with every minted id's number dropped: `<minted 7>` as `<minted>`.
fn unnamed(value: &Value) -> Value {
    match value {
        Value::String(text) => {
            let mut out = String::new();
            let mut rest = text.as_str();
            while let Some(at) = rest.find("<minted ") {
                out.push_str(&rest[..at]);
                out.push_str("<minted>");
                let after = &rest[at + "<minted ".len()..];
                rest = after.find('>').map_or("", |end| &after[end + 1..]);
            }
            out.push_str(rest);
            Value::String(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(unnamed).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), unnamed(item)))
                .collect(),
        ),
        other => other.clone(),
    }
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

fn write(user_data: &Path, path: &str, text: &str) {
    let target = user_data.join(path);
    std::fs::create_dir_all(target.parent().expect("a parent")).expect("its directory");
    std::fs::write(&target, text).expect("the file");
}

#[test]
fn a_pipeline_is_exported_checked_and_imported_as_the_typescript_does() {
    let scratch = std::env::temp_dir().join(format!("eo-c7-transfer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("a scratch directory");
    let Some(host) = module_host(scratch.clone()) else {
        eprintln!("skipped: this machine has no node to run moduleHost.mjs");
        return;
    };
    // The shared environment variable the recorder set, which counts as a name that is set.
    write(
        &scratch,
        "module-secrets/variable-EO_C7_REGION.json",
        "{\"value\":\"eu\"}",
    );
    let user_data = scratch.to_string_lossy().into_owned();

    let recording = common::fixture("ported-pipeline-transfer.json");
    let channels: Vec<&str> = recording["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        channels
            .iter()
            .all(|channel| transfer::CHANNELS.contains(channel) || *channel == "moduleTests:run"),
        "every channel recorded is one C7 answers, or the wait for a module's tests"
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
    let mut exported = 0;
    let mut imported = 0;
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
        let dialogs = Arc::new(Dialogs::default());
        let handlers = Channels::new(
            store(&writer, &recorder, false),
            Rc::new(Table::default()) as Rc<dyn LiveSupervisor>,
        )
        .with_machine(Arc::clone(&dialogs) as Arc<dyn Machine>)
        .with_module_host(Some(host.clone()), Arc::new(TokioTimers), None)
        .with_gallery(Rc::new(Recorded(Rc::clone(&signed_in))));

        let mut known = HashSet::new();
        known_ids(&case["tables"], &mut known);
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        let mut asked = Vec::new();
        let mut latest_pipeline: Option<String> = None;
        let mut latest_document: Option<String> = None;
        let local = LocalSet::new();
        for call in case["calls"].as_array().expect("calls") {
            // A row the case writes between two calls, as the recorder wrote it.
            if let Some(sql) = call["sql"].as_str() {
                known_ids(&call["sql"], &mut known);
                writer
                    .read(|connection| connection.execute_batch(sql))
                    .expect("the case's own statement");
                continue;
            }
            known_ids(call.get("payload").unwrap_or(&Value::Null), &mut known);
            clock.set(call["now"].as_i64().expect("now"));
            *signed_in.borrow_mut() = call["signedIn"]
                .as_array()
                .expect("signedIn")
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            *dialogs.script.lock().expect("script") = replaced(
                call.get("machine").unwrap_or(&json!({})),
                USER_DATA,
                &user_data,
            )
            .as_object()
            .cloned()
            .unwrap_or_default();
            for (path, held) in call["files"].as_object().into_iter().flatten() {
                let text = match held.as_str().expect("a file's text") {
                    "$document" => latest_document.clone().unwrap_or_default(),
                    text => text.to_owned(),
                };
                write(&scratch, path, &text);
            }
            let channel = call["channel"].as_str().expect("channel");
            let payload = resolved(
                call.get("payload"),
                latest_pipeline.as_ref(),
                latest_document.as_ref(),
            );
            // Asked inside the set, as the core's actor asks: an import schedules its modules'
            // runs there. Then what the answer left ready is let run before the call is closed,
            // as the TypeScript's microtasks run before `dispatchIpc` resolves.
            let result = local.block_on(&runtime, async {
                let answer = handlers
                    .answer_later(channel, payload.as_ref())
                    .unwrap_or_else(|| panic!("{channel} is answered here"))
                    .await;
                for _ in 0..16 {
                    tokio::task::yield_now().await;
                }
                answer
            });
            let data = &result["data"];
            let mut written = serde_json::Map::new();
            if result["ok"] == json!(true) {
                if channel == "pipelines:import"
                    && let Some(pipeline) = data["pipelineId"].as_str()
                {
                    latest_pipeline = Some(pipeline.to_owned());
                    imported += 1;
                }
                if channel == "pipelines:export"
                    && let Some(document) = data["document"].as_str()
                {
                    latest_document = Some(document.to_owned());
                    exported += 1;
                }
                if data["written"] == json!(true)
                    && let Some(path) = data["path"].as_str()
                {
                    let text = std::fs::read_to_string(path).expect("the file the export wrote");
                    written.insert(path.replace(&user_data, USER_DATA), json!(text));
                    exported += 1;
                }
            }
            let fired = recorder.take();
            ours.push(json!({
                "result": replaced(&result, &user_data, USER_DATA),
                "effects": fired
                    .iter()
                    .filter_map(|fired| fired.announcement())
                    .map(|announcement| announcement.to_effect())
                    .collect::<Vec<_>>(),
                "pushes": std::mem::take(&mut *pushed.0.lock().expect("pushes")),
                "machineAsked": replaced(
                    &Value::Array(std::mem::take(&mut *dialogs.asked.lock().expect("asked"))),
                    &user_data,
                    USER_DATA,
                ),
                "written": written,
            }));
            theirs.push(json!({
                "result": call["result"],
                "effects": call["effects"],
                "pushes": call["pushes"],
                "machineAsked": call["machineAsked"],
                "written": call["written"],
            }));
            asked.push(call);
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
        // What each call answered first, whichever id a minted one is: a refusal in other words
        // reads better than the rows it left different. Then the rows, then the calls again with
        // each minted id held to the one it is in the rows.
        for named in [false, true] {
            for (index, (mine, recorded)) in ours["calls"]
                .as_array()
                .expect("calls")
                .iter()
                .zip(theirs["calls"].as_array().expect("calls"))
                .enumerate()
            {
                let call = asked[index];
                for part in ["result", "effects", "pushes", "machineAsked", "written"] {
                    let (mine, recorded) = if named {
                        (mine[part].clone(), recorded[part].clone())
                    } else {
                        (unnamed(&mine[part]), unnamed(&recorded[part]))
                    };
                    assert!(
                        mine == recorded,
                        "{what}, call {index}: the {part} of {} {}\n{}",
                        call["channel"],
                        call.get("payload")
                            .map(Value::to_string)
                            .unwrap_or_default()
                            .chars()
                            .take(300)
                            .collect::<String>(),
                        difference(&mine, &recorded, part)
                    );
                }
            }
            if named {
                continue;
            }
            for table in &tables {
                assert!(
                    ours["after"][table] == theirs["after"][table],
                    "{what}: the rows of {table}\n{}",
                    difference(&ours["after"][table], &theirs["after"][table], table)
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(calls_made > 120, "a recording of {calls_made} calls");
    assert!(exported > 8, "a recording of {exported} exports");
    assert!(imported > 5, "a recording of {imported} imports");
}

/// A backend that answers what it is handed, and keeps what that was.
#[derive(Default)]
struct Backend(Mutex<Vec<Value>>);

impl Pusher for Backend {
    fn push(&self, channel: &str, payload: Value) {
        panic!("a handed-back call pushed {channel} {payload}")
    }

    fn effect(&self, effect: Value) {
        panic!("a handed-back call announced {effect}")
    }

    fn ask(&self, question: &str, _: Value) -> eo_shell::ported::write::Asked {
        panic!("a handed-back call asked the backend {question}")
    }

    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        self.0
            .lock()
            .expect("handed")
            .push(json!({ "channel": request.channel, "payload": request.payload }));
        Box::pin(std::future::ready(
            json!({ "ok": true, "data": "the backend's" }),
        ))
    }
}

/// A role carrying a schema the core's judge does not read (a pointer to a meta-schema's
/// `"#meta"` reference, W8 LD-3): ajv decides whether EO can read it, so the check and the import are the backend's
/// whole, with nothing written here and the person asked for a file no more than once.
#[test]
fn a_document_only_the_backend_can_judge_is_handed_back() {
    let scratch = std::env::temp_dir().join(format!("eo-c7-handed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("a scratch directory");
    let recording = common::fixture("ported-pipeline-transfer.json");
    let case = &recording["cases"][0];
    let exported = case["calls"]
        .as_array()
        .expect("calls")
        .iter()
        .filter(|call| call["channel"] == "pipelines:export")
        .find_map(|call| call["result"]["data"]["document"].as_str())
        .expect("an export the recording holds");
    let mut document: Value = serde_json::from_str(exported).expect("the exported document");
    document["roles"][0]["schemasByAction"]["made_up"] = json!({
        "$ref": "https://json-schema.org/draft/2020-12/meta/applicator#/properties/items",
        "type": "object",
        "properties": { "result": { "enum": ["done"] } },
        "required": ["result"],
    });
    let text = document.to_string();
    let project = case["tables"]["projects"][0]["id"].clone();
    let tables: Vec<String> = recording["tables"]
        .as_array()
        .expect("tables")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();

    let connection = common::migrated();
    common::load(&connection, &case["tables"]);
    let backend = Arc::new(Backend::default());
    let writer = Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(common::Frozen(1)) as _,
            Arc::clone(&backend) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    let before = rows(&writer, &tables);
    let dialogs = Arc::new(Dialogs::default());
    let handlers = Channels::new(
        store(&writer, &Rc::new(Recorder::default()), false),
        Rc::new(Table::default()) as Rc<dyn LiveSupervisor>,
    )
    .with_machine(Arc::clone(&dialogs) as Arc<dyn Machine>)
    .with_gallery(Rc::new(Recorded(Rc::new(RefCell::new(vec![
        "claude".to_owned(),
    ])))));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let ask = |channel: &str, payload: Value| -> Value {
        let answer = runtime.block_on(
            handlers
                .answer_later(channel, Some(&payload))
                .unwrap_or_else(|| panic!("{channel} is answered here")),
        );
        assert_eq!(answer, json!({ "ok": true, "data": "the backend's" }));
        backend
            .0
            .lock()
            .expect("handed")
            .pop()
            .expect("a hand-back")
    };

    // Given the document: the payload as it came.
    let given = json!({ "document": text, "into": { "projectId": project } });
    assert_eq!(
        ask("pipelines:importPreflight", given.clone()),
        json!({ "channel": "pipelines:importPreflight", "payload": given })
    );
    // Picked from a file: the text that was read, so the backend shows no second picker.
    write(&scratch, "in/pack.eo-pipeline.json", &text);
    let picked = scratch.join("in/pack.eo-pipeline.json");
    dialogs
        .script
        .lock()
        .expect("script")
        .insert("pickFile".into(), json!([[picked.to_string_lossy()]]));
    assert_eq!(
        ask("pipelines:importPreflight", json!({})),
        json!({ "channel": "pipelines:importPreflight", "payload": { "document": text } })
    );
    assert_eq!(dialogs.asked.lock().expect("asked").len(), 1);
    // The import, as it was asked.
    let asked = json!({ "document": text, "choices": {}, "projectId": project });
    assert_eq!(
        ask("pipelines:import", asked.clone()),
        json!({ "channel": "pipelines:import", "payload": asked })
    );
    assert_eq!(
        rows(&writer, &tables),
        before,
        "nothing is written by a call handed back"
    );
    let _ = std::fs::remove_dir_all(&scratch);
}

/// An export writes down each role's shipped schemas from the packs' own data, or composes them
/// (the system role's intake, over the item types the packs ship), and would be the backend's
/// where a schema is neither: no role the installed pack ships is left so.
#[test]
fn every_role_the_pack_ships_is_exported_by_the_core() {
    eo_shell::compose();
    let packs = eo_shell::installed_packs();
    let held: HashSet<&str> = packs
        .iter()
        .flat_map(|pack| pack.output_schemas())
        .map(|schema| schema.action.as_str())
        .chain(["intake"])
        .collect();
    let roles = eo_shell::ported::registry::roles();
    assert!(!roles.is_empty(), "the installed pack ships roles");
    assert!(
        roles
            .iter()
            .any(|role| role.slug == "system" && role.schemas.contains(&"intake")),
        "the system role declares the composed intake schema"
    );
    let handed_back: Vec<&str> = roles
        .iter()
        .filter(|role| role.schemas.iter().any(|action| !held.contains(action)))
        .map(|role| role.slug)
        .collect();
    assert!(handed_back.is_empty(), "{handed_back:?}");
}
