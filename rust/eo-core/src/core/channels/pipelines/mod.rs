//! W8 C4a (rust/W8.md): the pipelines, sections and suggestions channels the core answers once it
//! owns `core`, on its actor beside the other channels ([`super::Channels`]):
//!
//! - `pipelines:divergence` — [`suggestions::divergence`].
//! - `sections:list`, `sections:publishPreflight`, `sections:publish` — [`sections`]; a publish
//!   that wrote pushes `config:changed`, as its handler does. A publish of the agents or the packs
//!   section is refused here where the backend would refuse it, and otherwise handed back to the
//!   backend to write ([`sections::Published::HandBack`]).
//!
//! And what approving a suggestion asks (`call pack.suggestions.refusal` and `…settle`),
//! answered by the core's own pack from [`suggestions::answer`], so `items:decide` waits on
//! nothing in Node between the person's comment and the transition.
//!
//! Each payload is checked as zod checks the contract's schema (`packages/core/src/ipc.ts`):
//! unknown keys dropped, defaults filled in, every issue in zod 4's words and order.
//!
//! - `pipeline:versions` — [`versions`]; `projects:staffing` — `projectStaffing`, beside
//!   `pipelineSteps:list`'s reading of who runs a step (`ported::pipelines::step_views`).
//! - `pipeline:save`, `pipeline:validate` — [`save`], their payloads read by [`payload`]; a save
//!   that wrote tells the engine and pushes `config:changed`, as its handler does, and a save
//!   reaching what is still the backend's is handed back to it whole.
//!
//! Parity: `apps/desktop/src/main/shell/ported.pipelineSections.test.ts` records
//! `apps/shell/tests/fixtures/ported-pipeline-sections.json` through the real handlers, and
//! `ported.suggestionSettle.test.ts` records `suggestionDoors(db)` on the record's rows into
//! `ported-suggestion-settle.json`; `apps/shell/tests/ported/pipeline_sections.rs` replays both.

pub mod payload;
pub mod save;
pub mod sections;
pub mod suggestions;
pub mod versions;

use serde_json::{Map, Value};

use super::checks::{Acting, Checked, acting, done, one_string};
use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::{check_void, expected, object, ok, refused};

/// The channels answered here.
pub const CHANNELS: [&str; 8] = [
    "pipelines:divergence",
    "sections:list",
    "sections:publishPreflight",
    "sections:publish",
    "pipeline:save",
    "pipeline:validate",
    "pipeline:versions",
    "projects:staffing",
];

/// What a channel here answers: its envelope, or the request to hand back to the backend.
pub enum Answered {
    Envelope(Value),
    HandBack,
}

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// `PublishedSectionNameSchema`.
fn section(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<String> {
    match fields.get("section") {
        Some(Value::String(name)) if sections::PUBLISHED_SECTIONS.contains(&name.as_str()) => {
            Some(name.clone())
        }
        _ => {
            let options: Vec<String> = sections::PUBLISHED_SECTIONS
                .iter()
                .map(|name| format!("\"{name}\""))
                .collect();
            issues.push(format!(
                "Invalid option: expected one of {}",
                options.join("|")
            ));
            None
        }
    }
}

/// `z.string().nullable().default(null)`.
fn nullable_string(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<Option<String>> {
    match fields.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.number().int().positive().nullable().default(null)`.
fn version_number(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<Option<Value>> {
    let value = match fields.get("versionNumber") {
        None | Some(Value::Null) => return Some(None),
        Some(Value::Number(number)) => number.as_f64().unwrap_or(f64::NAN),
        other => {
            issues.push(expected("number", other));
            return None;
        }
    };
    if value.fract() != 0.0 {
        issues.push("Invalid input: expected int, received number".to_owned());
        return None;
    }
    let before = issues.len();
    if value > MAX_SAFE {
        issues.push("Too big: expected int to be <=9007199254740991".to_owned());
    }
    if value < -MAX_SAFE {
        issues.push("Too small: expected int to be >=-9007199254740991".to_owned());
    }
    if value <= 0.0 {
        issues.push("Too small: expected number to be >0".to_owned());
    }
    (issues.len() == before).then(|| fields.get("versionNumber").cloned())
}

/// `sections:publishPreflight`'s payload.
fn check_preflight(payload: Option<&Value>) -> Checked<sections::Preflight> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let section = section(fields, &mut issues);
    let pipeline_id = nullable_string(fields, "pipelineId", &mut issues);
    let version_number = version_number(fields, &mut issues);
    let checked = match (section, pipeline_id, version_number) {
        (Some(section), Some(pipeline_id), Some(version_number)) => Some(sections::Preflight {
            section,
            pipeline_id,
            version_number,
        }),
        _ => None,
    };
    done(checked, issues)
}

/// `sections:publish`'s payload: the preflight's with `ACTING_DEVICE`.
fn check_publish(payload: Option<&Value>) -> Checked<sections::Publish> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let section = section(fields, &mut issues);
    let pipeline_id = nullable_string(fields, "pipelineId", &mut issues);
    let version_number = version_number(fields, &mut issues);
    let acting: Option<Acting> = acting(fields, &mut issues);
    let checked = match (section, pipeline_id, version_number, acting) {
        (Some(section), Some(pipeline_id), Some(version_number), Some(acting)) => {
            Some(sections::Publish {
                section,
                pipeline_id,
                version_number,
                acting,
            })
        }
        _ => None,
    };
    done(checked, issues)
}

/// `handleIpcRequest`'s answer to a handler that threw, in the packaged build's words.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    serde_json::json!({ "ok": false, "error": { "message": "Internal error" } })
}

fn envelope(channel: &str, answered: Result<Outcome<Value>, Vec<String>>) -> Answered {
    Answered::Envelope(match answered {
        Err(issues) => refused(channel, issues),
        Ok(Ok(data)) => ok(data),
        Ok(Err(Thrown(error))) => internal_error(channel, &error),
    })
}

/// `channel`'s answer to `payload` (`None` is no payload at all), or `None` for a channel this
/// part does not hold.
pub fn answer(store: &Store, channel: &str, payload: Option<&Value>) -> Option<Answered> {
    Some(match channel {
        "pipelines:divergence" => envelope(
            channel,
            one_string(payload, "pipelineId").map(|id| suggestions::divergence(store, &id)),
        ),
        "sections:list" => envelope(channel, check_void(payload).map(|()| sections::list(store))),
        "sections:publishPreflight" => envelope(
            channel,
            check_preflight(payload).map(|input| sections::preflight(store, &input)),
        ),
        "sections:publish" => match check_publish(payload) {
            Err(issues) => envelope(channel, Err(issues)),
            Ok(input) => match sections::publish(store, &input) {
                Ok(sections::Published::HandBack) => Answered::HandBack,
                Ok(sections::Published::Answer(answer)) => {
                    // The admin's own screens first: a publish changes what the section looks
                    // like here, and a rollback has rewritten the graph the board draws.
                    if answer.get("problem").is_none_or(Value::is_null) {
                        store.push("config:changed", serde_json::json!({}));
                    }
                    envelope(channel, Ok(Ok(answer)))
                }
                Err(thrown) => envelope(channel, Ok(Err(thrown))),
            },
        },
        _ => return None,
    })
}

/// `<userData>/module-secrets`, where the core's supervisor installed this machine's record; none
/// where it did not (a replay), which keeps no secret files.
fn module_secrets() -> Option<std::path::PathBuf> {
    let record = crate::core::record::device_record::installed()?;
    let session = record.session();
    Some(
        session
            .organisation_secrets
            .parent()?
            .join("module-secrets"),
    )
}

/// [`answer`], and the channels that write the graph or judge it, which tell the engine
/// (`supervisor`).
pub fn answer_with(
    store: &Store,
    supervisor: &dyn super::live::LiveSupervisor,
    channel: &str,
    payload: Option<&Value>,
) -> Option<Answered> {
    let parsed = match channel {
        "pipeline:save" | "pipeline:validate" | "pipeline:versions" => {
            payload::parse(channel, payload)?
        }
        "projects:staffing" => {
            return Some(envelope(
                channel,
                one_string(payload, "projectId").map(|project_id| {
                    store.read(|connection| {
                        crate::ported::pipelines::step_views::project_staffing(
                            connection,
                            &project_id,
                        )
                        .map_err(crate::core::store::refuse)
                    })
                }),
            ));
        }
        _ => return answer(store, channel, payload),
    };
    let input = match parsed {
        Err(_) => return Some(Answered::HandBack),
        Ok(Err(issues)) => return Some(envelope(channel, Err(issues))),
        Ok(Ok(input)) => input,
    };
    if channel == "pipeline:versions" {
        return Some(envelope(channel, Ok(versions::versions(store, &input))));
    }
    let active = match super::commands::active_project_id(store) {
        Ok(active) => active,
        Err(thrown) => return Some(envelope(channel, Ok(Err(thrown)))),
    };
    Some(match channel {
        "pipeline:validate" => match save::validate_pipeline(store, &active, &input) {
            Ok(None) => Answered::HandBack,
            Ok(Some(answer)) => envelope(channel, Ok(Ok(answer))),
            Err(thrown) => envelope(channel, Ok(Err(thrown))),
        },
        _ => {
            let secrets = module_secrets();
            let removed = |step_ids: Vec<String>| {
                if let Some(root) = &secrets {
                    save::clear_step_secrets(root, &step_ids);
                }
            };
            match save::save_pipeline(
                store,
                &active,
                &input,
                &save::SaveOptions::default(),
                Some(&removed),
            ) {
                Ok(save::Saved::HandBack(_)) => Answered::HandBack,
                Ok(save::Saved::Answer(answer)) => {
                    if answer["saved"] == Value::Bool(true) {
                        // A new or re-owned step may be immediately dispatchable.
                        supervisor.notify_state_change(None);
                        store.push("config:changed", serde_json::json!({}));
                    }
                    envelope(channel, Ok(Ok(answer)))
                }
                Err(thrown) => envelope(channel, Ok(Err(thrown))),
            }
        }
    })
}
