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

pub mod held;
pub mod payload;
pub mod save;
pub mod sections;
pub mod step_items;
pub mod suggesting;
pub mod suggestions;
pub mod versions;

use std::rc::Rc;

use serde_json::{Map, Value};

use super::checks::{Acting, Checked, acting, done, one_string};
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::{check_void, expected, object, ok, refused};

/// The channels answered here.
pub const CHANNELS: [&str; 10] = [
    "pipelines:divergence",
    "sections:list",
    "sections:publishPreflight",
    "sections:publish",
    "pipeline:save",
    "pipeline:validate",
    "pipeline:versions",
    "projects:staffing",
    "pipeline:moveStepItems",
    "roleActions:inspect",
];

/// The channels about a pipeline's held template update and origin (W8 LA-2), answered by
/// [`answer_held`] on whichever record holds them: a desktop's own, or the organisation's while
/// it can be asked; and the record's halves, which a device asks of it.
pub const HELD_CHANNELS: [&str; 6] = [
    "pipeline:updateConflict",
    "pipeline:templateStatus",
    "pipeline:keepOwnVersion",
    "record:updateConflict",
    "record:templateStatus",
    "record:resolveUpdateConflict",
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
pub(in crate::core::channels) fn module_secrets() -> Option<std::path::PathBuf> {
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
    answer_with_host(store, supervisor, channel, payload, None)
}

/// [`answer_with`], told whether this process runs modules (`module_host`), which a save's
/// module entry rules are judged by; `None` hands a save naming a catalogued module back.
pub fn answer_with_host(
    store: &Store,
    supervisor: &dyn super::live::LiveSupervisor,
    channel: &str,
    payload: Option<&Value>,
    module_host: Option<bool>,
) -> Option<Answered> {
    let parsed = match channel {
        "pipeline:save" | "pipeline:validate" | "pipeline:versions" => {
            payload::parse(channel, payload)?
        }
        "pipeline:moveStepItems" | "roleActions:inspect" => {
            return Some(match payload::parse(channel, payload)? {
                Err(_) => Answered::HandBack,
                Ok(Err(issues)) => envelope(channel, Err(issues)),
                Ok(Ok(input)) => answer_steps(store, channel, &input),
            });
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
                &save::SaveOptions {
                    module_host,
                    ..save::SaveOptions::default()
                },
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

/// `pipeline:moveStepItems` (`items:changed` where any moved, as its handler pushes) and
/// `roleActions:inspect` (handed back where the core cannot vouch for the schema).
fn answer_steps(store: &Store, channel: &str, input: &Value) -> Answered {
    let text = |key: &str| input[key].as_str().unwrap_or_default().to_owned();
    if channel == "roleActions:inspect" {
        return match step_items::inspect_role_action(store, &text("role"), &text("action")) {
            Ok(None) => Answered::HandBack,
            Ok(Some(answer)) => envelope(channel, Ok(Ok(answer))),
            Err(thrown) => envelope(channel, Ok(Err(thrown))),
        };
    }
    let moved = step_items::move_step_items(store, &text("fromStepId"), &text("toStepId"));
    if let Ok(answer) = &moved
        && answer["moved"].as_u64().is_some_and(|moved| moved > 0)
    {
        store.push("items:changed", serde_json::json!({}));
    }
    envelope(channel, Ok(moved))
}

/// Who holds a pipeline's template update (`recordHoldingUpdateOf`): this database, as the
/// record or not, or the organisation's record while there is one to ask.
enum Holder {
    Here { on_the_record: bool },
    Record(crate::core::record::device_record::CoreDeviceRecord),
}

fn holder_of(store: &Store, pipeline_id: &str) -> Outcome<Holder> {
    let Some(record) = crate::core::record::device_record::installed() else {
        return Ok(Holder::Here {
            on_the_record: false,
        });
    };
    if record.is_the_record() || !held::held_by_record(store, pipeline_id)? {
        return Ok(Holder::Here {
            on_the_record: record.is_the_record(),
        });
    }
    Ok(if record.linked() {
        Holder::Record(record)
    } else {
        Holder::Here {
            on_the_record: false,
        }
    })
}

/// The device record's `updateConflict({ pipelineId })` (EO-534), routed by
/// `recordHoldingUpdateOf` as [`answer_held`] routes it: for the assistant's draft card (W8 LB-3).
pub(crate) async fn update_conflict_through_record(
    store: &Store,
    pipeline_id: &str,
) -> Outcome<Value> {
    match holder_of(store, pipeline_id)? {
        Holder::Here { on_the_record } => {
            held::describe_update_conflict(store, pipeline_id, on_the_record)
        }
        Holder::Record(record) => {
            record
                .update_conflict(&serde_json::json!({ "pipelineId": pipeline_id }))
                .await
        }
    }
}

/// The device record's `resolveUpdateConflict(request)` (EO-534), routed the same way, the
/// version filed under `created_by` where this database holds it (W8 LB-3).
pub(crate) async fn resolve_update_conflict_through_record(
    store: &Store,
    request: &Value,
    created_by: Value,
    module_host: Option<bool>,
) -> Outcome<Value> {
    let pipeline_id = request["pipelineId"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    match holder_of(store, &pipeline_id)? {
        Holder::Here { on_the_record } => held::resolve_update_conflict_here(
            store,
            request,
            created_by,
            on_the_record,
            module_host,
        ),
        Holder::Record(record) => record.resolve_update_conflict(request).await,
    }
}

/// [`HELD_CHANNELS`]: each answered on this store, or asked of the organisation's record, with
/// the template history the gallery holds (`history`). A payload the reader cannot follow is the
/// backend's.
pub fn answer_held(
    store: Rc<Store>,
    gallery: Rc<super::gallery::Held>,
    channel: &str,
    payload: Option<&Value>,
    module_host: Option<bool>,
) -> Option<LocalFuture<Answered>> {
    let input = match payload::parse(channel, payload)? {
        Err(_) => return Some(Box::pin(std::future::ready(Answered::HandBack))),
        Ok(Err(issues)) => {
            return Some(Box::pin(std::future::ready(envelope(channel, Err(issues)))));
        }
        Ok(Ok(input)) => input,
    };
    let channel = channel.to_owned();
    Some(Box::pin(async move {
        let answered = held_answer(&store, &gallery, &channel, &input, module_host).await;
        envelope(&channel, Ok(answered))
    }))
}

async fn held_answer(
    store: &Store,
    gallery: &super::gallery::Held,
    channel: &str,
    input: &Value,
    module_host: Option<bool>,
) -> Outcome<Value> {
    let pipeline_id = input["pipelineId"].as_str().unwrap_or_default().to_owned();
    match channel {
        // The record's halves: a pipeline this record holds is its own (`onTheRecord`).
        "record:updateConflict" => held::describe_update_conflict(store, &pipeline_id, true),
        "record:templateStatus" => {
            let history = gallery.template_history()?;
            held::describe_template_status(store, &pipeline_id, &history, true)
        }
        "record:resolveUpdateConflict" => {
            let device = input["deviceId"].as_str().unwrap_or_default().to_owned();
            let person = store
                .read(|connection| super::record::people::person_of_device(connection, &device))?;
            let Some(person) = person.filter(|person| person["isAdmin"] == true) else {
                return Ok(serde_json::json!({
                    "resolved": false, "toVersion": null, "version": null,
                    "problem": held::RESOLVE_UPDATE_NOT_AN_ADMIN,
                }));
            };
            let mut request = input.clone();
            if let Value::Object(fields) = &mut request {
                fields.shift_remove("deviceId");
            }
            let answer = held::resolve_update_conflict_here(
                store,
                &request,
                person["id"].clone(),
                true,
                module_host,
            )?;
            if answer["resolved"] == true || !answer["version"].is_null() {
                store.push("items:changed", serde_json::json!({}));
            }
            Ok(answer)
        }
        "pipeline:updateConflict" => match holder_of(store, &pipeline_id)? {
            Holder::Here { on_the_record } => {
                held::describe_update_conflict(store, &pipeline_id, on_the_record)
            }
            Holder::Record(record) => {
                record
                    .update_conflict(&serde_json::json!({ "pipelineId": pipeline_id }))
                    .await
            }
        },
        "pipeline:templateStatus" => match holder_of(store, &pipeline_id)? {
            Holder::Here { on_the_record } => {
                let history = gallery.template_history()?;
                held::describe_template_status(store, &pipeline_id, &history, on_the_record)
            }
            Holder::Record(record) => {
                record
                    .template_status(&serde_json::json!({ "pipelineId": pipeline_id }))
                    .await
            }
        },
        // `pipeline:keepOwnVersion`: resolved as `kept` where the update is held, and
        // `items:changed` pushed where it was, since the notice it closes is in every inbox.
        _ => {
            let request = serde_json::json!({
                "pipelineId": pipeline_id, "resolution": "kept", "chatId": null, "graph": null,
                "templateStepIds": {},
            });
            let kept = match holder_of(store, &pipeline_id)? {
                Holder::Here { on_the_record } => held::resolve_update_conflict_here(
                    store,
                    &request,
                    Value::Null,
                    on_the_record,
                    module_host,
                )?,
                Holder::Record(record) => record.resolve_update_conflict(&request).await?,
            };
            let resolved = kept["resolved"] == true;
            if resolved {
                store.push("items:changed", serde_json::json!({}));
            }
            Ok(serde_json::json!({
                "kept": resolved,
                "toVersion": kept["toVersion"],
                "problem": if resolved { Value::Null } else { kept["problem"].clone() },
            }))
        }
    }
}
