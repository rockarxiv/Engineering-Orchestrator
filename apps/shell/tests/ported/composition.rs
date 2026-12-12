//! The engine's composition as the core answers it (rust/W8.md R2) against what the TypeScript's
//! `packAnswers` answered (`ported-composition.json`, recorded by
//! apps/desktop/src/main/shell/ported.composition.test.ts): every `engine.*` call and every turn's
//! context, asked of `Composition` in the recording's order on the recording's rows, with the pack
//! behind it answering only what the recording says Node's pack answered for that turn. A write's
//! rows are held after the writes, and what a desktop signed in to a record queues of each side
//! call (rust/W8.md LE-2). The supervisor is never started, so every answer is read from what the
//! composition knows before `start`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use eo_shell::core::actor::{Config as CoreConfig, Core};
use eo_shell::core::bus::Relay;
use eo_shell::core::clock::{Clock, ManualClock};
use eo_shell::core::ids::Sequential;
use eo_shell::core::owns::RustOwns;
use eo_shell::core::store::{Recorder, Store};
use eo_shell::core::supervisor::agent_sandbox::Surroundings;
use eo_shell::core::supervisor::composition::{Composition, Facts};
use eo_shell::core::supervisor::dispatch::NodeContextCache;
use eo_shell::core::supervisor::run_supervisor::{Options, Supervisor};
use eo_shell::core::supervisor::seams::{LocalFuture, Pack, Seams};
use eo_shell::core::supervisor::side_call_slots::AbortSignal;
use eo_shell::ported::write::{Asked, Pusher, Writer};
use serde_json::{Map, Value, json};

use super::common;

struct Nowhere;

impl Pusher for Nowhere {
    fn push(&self, _: &str, _: Value) {}
    fn effect(&self, _: Value) {}
    fn ask(&self, question: &str, _: Value) -> Asked {
        panic!("{question} was asked of the backend")
    }
    fn forward(&self, request: eo_shell::router::Request) -> eo_shell::router::Answer {
        panic!("{} was handed to the backend", request.channel)
    }
}

impl Relay for Nowhere {
    fn effect(&self, _: Value) {}
}

/// One answer Node's pack gave: the method, its arguments, and what it answered or threw.
type Heard = (String, Value, Result<Value, String>);

/// Node's pack, as far as the recording heard it answer: each turn's `context.*` answers, by
/// method and arguments. Anything else is a question the core should not have asked.
#[derive(Default)]
struct RecordedPack {
    answers: RefCell<Vec<Heard>>,
    unanswered: RefCell<Vec<String>>,
}

impl RecordedPack {
    fn hear(&self, asked: &Value) {
        let answers = asked
            .as_array()
            .expect("asked")
            .iter()
            .map(|asked| {
                let answer = match asked.get("thrown") {
                    Some(thrown) => Err(thrown.as_str().unwrap_or_default().to_owned()),
                    None => Ok(asked["answer"].clone()),
                };
                (
                    asked["method"].as_str().expect("method").to_owned(),
                    asked["args"].clone(),
                    answer,
                )
            })
            .collect();
        *self.answers.borrow_mut() = answers;
    }
}

impl Pack for RecordedPack {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        _: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        let found = (kind == "context")
            .then(|| {
                self.answers
                    .borrow()
                    .iter()
                    .find(|(held, asked, _)| held == method && *asked == args)
                    .map(|(_, _, answer)| answer.clone())
            })
            .flatten();
        let answer = found.unwrap_or_else(|| {
            let said = format!("pack.{kind}.{method} {args}");
            self.unanswered.borrow_mut().push(said.clone());
            Err(format!("the recording has no answer to {said}"))
        });
        Box::pin(std::future::ready(answer))
    }
}

/// The recording's placeholders, for the directories they stand for here; and back.
struct Places(Vec<(&'static str, String)>);

impl Places {
    fn fill(&self, value: &Value) -> Value {
        let mut text = value.to_string();
        for (mark, path) in &self.0 {
            text = text.replace(mark, &path.replace('\\', "\\\\"));
        }
        serde_json::from_str(&text).expect("filled")
    }

    fn mark(&self, value: &Value) -> Value {
        let mut text = value.to_string();
        for (mark, path) in &self.0 {
            text = text.replace(&path.replace('\\', "\\\\"), mark);
        }
        serde_json::from_str(&text).expect("marked")
    }
}

fn rows(store: &Store, query: &str) -> Value {
    store
        .read(|connection| {
            let mut statement = connection.prepare(query)?;
            let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
            let found = statement.query_map([], |row| {
                let mut out = Map::new();
                for (index, name) in names.iter().enumerate() {
                    let value = match row.get_ref(index)? {
                        rusqlite::types::ValueRef::Null => Value::Null,
                        rusqlite::types::ValueRef::Integer(number) => json!(number),
                        rusqlite::types::ValueRef::Real(number) => json!(number),
                        rusqlite::types::ValueRef::Text(text) => {
                            json!(String::from_utf8_lossy(text))
                        }
                        rusqlite::types::ValueRef::Blob(_) => json!("<blob>"),
                    };
                    out.insert(name.clone(), value);
                }
                Ok(Value::Object(out))
            })?;
            found.collect::<rusqlite::Result<Vec<_>>>()
        })
        .map(Value::Array)
        .expect("rows")
}

fn write_files(root: &Path, files: &Value) {
    for (path, content) in files.as_object().expect("files") {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
        std::fs::write(path, content.as_str().expect("text")).expect("written");
    }
}

/// What a call answered, as the recording writes it: `{ answer }` or `{ thrown }`.
fn outcome(answer: Result<Value, String>, places: &Places) -> Value {
    match answer {
        Ok(answer) => json!({ "answer": places.mark(&answer) }),
        Err(thrown) => json!({ "thrown": places.mark(&json!(thrown)) }),
    }
}

fn recorded_outcome(case: &Value) -> Value {
    match case.get("thrown") {
        Some(thrown) => json!({ "thrown": thrown }),
        None => json!({ "answer": case["answer"] }),
    }
}

#[test]
fn the_engines_composition_is_answered_as_the_typescript_answered_it() {
    let recorded = common::fixture("ported-composition.json");
    let root = std::env::temp_dir().join(format!("eo-ported-composition-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (user_data, runtime, files) = (
        root.join("userData"),
        root.join("runtime"),
        root.join("files"),
    );
    for directory in [&user_data, &runtime, &files] {
        std::fs::create_dir_all(directory).expect("a directory");
    }
    write_files(&user_data.join("module-secrets"), &recorded["secretFiles"]);
    std::fs::write(files.join("report.csv"), "a,b\n1,2\n").expect("a run's file");
    let text = |path: &PathBuf| path.to_string_lossy().into_owned();
    let places = Places(vec![
        ("<userData>", text(&user_data)),
        ("<runtime>", text(&runtime)),
        ("<files>", text(&files)),
    ]);

    let now = recorded["now"].as_i64().expect("now");
    let connection = common::migrated();
    common::load(&connection, &recorded["tables"]);
    let clock = Arc::new(ManualClock::new(now));
    let writer = Writer::from_connection(
        connection,
        Arc::clone(&clock) as Arc<dyn Clock>,
        Arc::new(Nowhere),
    )
    .expect("a writer");
    let store = Rc::new(Store::new(Arc::new(writer), Rc::new(Recorder::default())));
    let surroundings = Surroundings {
        home: recorded["surroundings"]["home"]
            .as_str()
            .expect("home")
            .to_owned(),
        variables: recorded["surroundings"]["variables"]
            .as_object()
            .expect("variables")
            .iter()
            .map(|(name, value)| (name.clone(), value.as_str().expect("a value").to_owned()))
            .collect::<HashMap<_, _>>(),
    };

    let runtime_root = text(&runtime);
    let local = tokio::task::LocalSet::new();
    let built = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let mut failures: Vec<String> = Vec::new();
    built.block_on(local.run_until(async {
        let core = Core::new(CoreConfig {
            owns: RustOwns::of([]),
            ids: Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>)),
            clock: Arc::clone(&clock) as Arc<dyn Clock>,
            relay: Arc::new(Nowhere),
            subsystems: vec![],
        });
        let pack = Rc::new(RecordedPack::default());
        let supervisor = Supervisor::new(
            &core,
            Rc::clone(&store),
            Options::default(),
            Seams::with_pack(Rc::clone(&pack) as Rc<dyn Pack>),
            Rc::new(NodeContextCache::default()),
        );
        let composition =
            Composition::new(Rc::clone(&pack) as Rc<dyn Pack>, user_data.clone(), None);
        composition.bind(&supervisor);
        // The supervisor is never started here, so this is what the composition reads before
        // `start` says where the backend's files are (rust/W8.md LE-2).
        let enabled = Rc::clone(&store);
        composition.set_before_start(Facts {
            runtime_root,
            codex_home_roots: None,
            claude_api_key: None,
            managed_enabled: Rc::new(move |provider: &str| {
                eo_shell::core::providers::engine::managed_runtime_enabled(&enabled, provider)
            }),
            surroundings: Some(Rc::new(surroundings)),
        });

        let engine = recorded["engine"].as_array().expect("engine");
        let (reads, writes): (Vec<&Value>, Vec<&Value>) = engine.iter().partition(|case| {
            !matches!(
                case["method"].as_str(),
                Some("recordSideCall" | "postArtifacts")
            )
        });
        let mut methods = std::collections::BTreeSet::new();
        let mut ask_engine = async |case: &Value, failures: &mut Vec<String>| {
            let method = case["method"].as_str().expect("method");
            methods.insert(method.to_owned());
            let answer = composition
                .call("engine", method, places.fill(&case["args"]), None)
                .await;
            let got = outcome(answer, &places);
            if got != recorded_outcome(case) {
                failures.push(format!(
                    "engine.{method} ({}): answered {got}\n    recorded {}",
                    case["what"],
                    recorded_outcome(case)
                ));
            }
        };
        for case in reads {
            ask_engine(case, &mut failures).await;
        }

        for turn in recorded["turns"].as_array().expect("turns") {
            pack.hear(&turn["asked"]);
            let answer = composition
                .call("context", "buildTurnContext", turn["args"].clone(), None)
                .await;
            let got = outcome(answer, &places);
            if got != recorded_outcome(turn) {
                failures.push(format!(
                    "context.buildTurnContext ({}): answered {got}\n    recorded {}",
                    turn["what"],
                    recorded_outcome(turn)
                ));
            }
        }

        for case in writes {
            ask_engine(case, &mut failures).await;
        }
        let written = &recorded["written"];
        for (query, held) in [
            ("sideCallQuery", "sideCalls"),
            ("commentQuery", "outputs"),
            ("attachmentQuery", "attachments"),
        ] {
            let got = places.mark(&rows(&store, written[query].as_str().expect("a query")));
            if got != written[held] {
                failures.push(format!(
                    "{held} after the writes: {got}\n    recorded {}",
                    written[held]
                ));
            }
        }
        // What a desktop signed in to a record queues of each side call on an item the record
        // owns (`sideCallCosts`), as the core's `CoreDeviceRecord::queue_side_call` builds it.
        let linked: Vec<&str> = recorded["linkedItems"]
            .as_array()
            .expect("linked items")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let queued: Vec<Value> = engine
            .iter()
            .filter(|case| case["method"] == "recordSideCall")
            .filter_map(|case| {
                let item = case["args"]["itemId"].as_str()?;
                linked.contains(&item).then(|| {
                    let row = eo_shell::core::supervisor::composition::side_call_row(
                        &case["args"],
                        &case["args"]["id"],
                    );
                    let mut command =
                        eo_shell::core::record::outbound::side_call_command("minted", &row, item);
                    command.as_object_mut().expect("a command").remove("id");
                    json!({ "itemId": item, "kind": "sideCall", "command": command })
                })
            })
            .collect();
        if Value::Array(queued.clone()) != written["queued"] {
            failures.push(format!(
                "the side calls queued for the record: {}\n    recorded {}",
                Value::Array(queued),
                written["queued"]
            ));
        }
        for said in pack.unanswered.borrow().iter() {
            failures.push(format!(
                "the core asked what Node's pack never answered: {said}"
            ));
        }
        // Every method the core answers was asked, bar the provider's facts, which are this
        // process's own (`node_context.rs`'s tests).
        let mut expected: Vec<&str> = eo_shell::core::supervisor::composition::ENGINE_METHODS
            .iter()
            .copied()
            .filter(|method| *method != "providerFacts")
            .collect();
        expected.sort_unstable();
        assert_eq!(
            methods.iter().map(String::as_str).collect::<Vec<_>>(),
            expected,
            "the recording must ask every engine.* method the core answers"
        );
    }));
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}
