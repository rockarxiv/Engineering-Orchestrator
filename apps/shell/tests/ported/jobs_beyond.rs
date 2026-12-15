//! What the jobs writes (rust/eo-core/src/ported/jobs.rs) handed back to the backend until
//! rust/W8.md LE-1, against the TypeScript's answers (`ported-jobs-beyond.json`, recorded by
//! apps/desktop/src/main/shell/ported.jobsBeyond.test.ts): a save placed where it can or cannot
//! run, a watch job's save and resume, a pipeline whose entry step is retired, and a replica's
//! saves and delete.
//!
//! The writer is handed what the core answers for it (`Writer::on_reach`): the placement, worked
//! out here by the job scheduler's own `placement_for_job` over the machine the recording
//! described, and the watch intake's kick, counted. The replica is the recording's answer to
//! `isReplica` and `isProjectReplica`. Nothing is handed back.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eo_shell::core::jobs::placement::{Facts, placed_job_of, placement_for_job, placement_refused};
use eo_shell::ported;
use eo_shell::ported::store::Store;
use eo_shell::ported::write::{Asked, Pusher, Reach, Writer};
use eo_shell::router::{Answer, Request, Router};
use serde_json::{Value, json};

use super::common;

/// The desktop as the recording described it: whether it is a replica.
struct Desk {
    replica: bool,
    project_replica: bool,
}

impl Pusher for Desk {
    fn push(&self, _: &str, _: Value) {}

    fn effect(&self, _: Value) {}

    fn ask(&self, question: &str, _: Value) -> Asked {
        let answer = match question {
            "isReplica" => Ok(Value::Bool(self.replica)),
            "isProjectReplica" => Ok(Value::Bool(self.project_replica)),
            other => Err(format!("no answer to {other}")),
        };
        Box::pin(std::future::ready(answer))
    }

    fn forward(&self, request: Request) -> Answer {
        panic!("{} was handed back to the backend", request.channel)
    }
}

/// The core's answers: the placement over the recorded sign-in, and the watch intake's kick.
struct Core {
    path: PathBuf,
    auth_kinds: BTreeMap<String, String>,
    kicks: Mutex<u64>,
}

impl Reach for Core {
    fn answers(&self, method: &str) -> bool {
        matches!(method, "jobs.kickWatch" | "jobs.placementRefusal")
    }

    fn ask(&self, method: &str, args: Value) -> Asked {
        let answer = match method {
            "jobs.kickWatch" => {
                *self.kicks.lock().expect("kicks") += 1;
                Ok(Value::Null)
            }
            _ => {
                let connection = rusqlite::Connection::open(&self.path).expect("the file");
                let facts = Facts {
                    auth_kinds: self.auth_kinds.clone(),
                    personal_secret: Box::new(|_| false),
                };
                let job = placed_job_of(&args);
                placement_for_job(&connection, &job, &facts)
                    .map_err(|error| error.to_string())
                    .map(|placement| {
                        placement_refused(&placement, job.runs_on.as_deref().unwrap_or("device"))
                            .map_or(Value::Null, Value::String)
                    })
            }
        };
        Box::pin(std::future::ready(answer))
    }
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// What a write minted, renamed as the recorder renames it: an id whole, a secret wherever it is.
struct Minted<'a> {
    known: &'a HashSet<String>,
    ids: Vec<String>,
    secrets: Vec<String>,
}

impl Minted<'_> {
    fn rename(&mut self, value: &Value) -> Value {
        match value {
            Value::String(text) if is_uuid(text) && !self.known.contains(text) => {
                let index = self
                    .ids
                    .iter()
                    .position(|id| id == text)
                    .unwrap_or_else(|| {
                        self.ids.push(text.clone());
                        self.ids.len() - 1
                    });
                Value::String(format!("0000ffff-0000-7000-8000-{:012}", index + 1))
            }
            Value::String(text) => {
                let bytes = text.as_bytes();
                let (mut out, mut at, mut start) = (String::new(), 0, 0);
                while start + 64 <= bytes.len() {
                    let run = &bytes[start..start + 64];
                    if run
                        .iter()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
                    {
                        let secret = &text[start..start + 64];
                        let index = self
                            .secrets
                            .iter()
                            .position(|known| known == secret)
                            .unwrap_or_else(|| {
                                self.secrets.push(secret.to_owned());
                                self.secrets.len() - 1
                            });
                        out.push_str(&text[at..start]);
                        out.push_str(&format!("5ec2e7{:058}", index + 1));
                        start += 64;
                        at = start;
                    } else {
                        start += 1;
                    }
                }
                out.push_str(&text[at..]);
                Value::String(out)
            }
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| self.rename(item)).collect())
            }
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, item)| (key.clone(), self.rename(item)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
}

#[tokio::test]
async fn the_jobs_writes_answer_what_they_handed_back_as_the_typescript_does() {
    let recorded = common::fixture("ported-jobs-beyond.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for case in cases {
        let path = common::migrated_file();
        {
            let connection = rusqlite::Connection::open(&path).expect("the file");
            connection
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .expect("pragma");
            common::load(&connection, &case["tables"]);
        }
        let core = Arc::new(Core {
            path: path.clone(),
            auth_kinds: case["authKinds"]
                .as_object()
                .expect("authKinds")
                .iter()
                .map(|(key, value)| (key.clone(), value.as_str().unwrap_or_default().to_owned()))
                .collect(),
            kicks: Mutex::new(0),
        });
        let writer = Writer::new(
            path.clone(),
            Arc::new(common::Frozen(case["now"].as_i64().expect("now"))),
            Arc::new(Desk {
                replica: case["replica"] == true,
                project_replica: case["projectReplica"] == true,
            }),
        );
        writer.on_reach(Arc::clone(&core) as Arc<dyn Reach>);
        let router = ported::jobs::register(
            Router::default(),
            Arc::new(Store::new(path.clone())),
            Arc::new(writer),
        );
        let mut known = HashSet::new();
        common::strings(&case["tables"], &mut known);
        let mut got = Vec::new();
        for call in case["calls"].as_array().expect("calls") {
            common::strings(&call["payload"], &mut known);
            *core.kicks.lock().expect("kicks") = 0;
            let answer = router
                .dispatch(
                    Request {
                        window: "main".into(),
                        channel: call["channel"].as_str().expect("channel").into(),
                        payload: Some(call["payload"].clone()),
                    },
                    &common::Unreachable,
                )
                .await;
            assert_eq!(answer["ok"], json!(true), "{}: {answer}", case["what"]);
            let kicks = *core.kicks.lock().expect("kicks");
            got.push(json!({
                "channel": call["channel"],
                "payload": call["payload"],
                "result": answer["data"],
                "kicks": kicks,
            }));
        }
        let tables: Vec<String> = case["after"]
            .as_object()
            .expect("after")
            .keys()
            .cloned()
            .collect();
        let after = common::snapshot(
            &rusqlite::Connection::open(&path).expect("the file"),
            &tables,
        );
        let _ = std::fs::remove_file(&path);
        let mut ours = Minted {
            known: &known,
            ids: Vec::new(),
            secrets: Vec::new(),
        };
        let calls = ours.rename(&Value::Array(got));
        let after = ours.rename(&after);
        assert_eq!(
            json!({ "calls": calls, "after": after }),
            json!({ "calls": case["calls"], "after": case["after"] }),
            "ported-jobs-beyond.json, {}",
            case["what"]
        );
    }
}
