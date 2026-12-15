//! Suggesting a change to a pipeline the organisation manages, both ends of it
//! (`ipc/suggestionCommands.ts`, EO-331, ARCHITECTURE.md, "Divergence and suggestions";
//! rust/W8.md LD-2):
//!
//! - `pipelines:suggest` ([`suggest`], `suggestChangeCommand`): the desktop's half. The copy is
//!   made the person's (`markDiverged`, only where the organisation published it), the pipeline is
//!   exported by the export a person's file is made by (C7's [`export_pipeline`]), and the
//!   document sent to the organisation's record as `suggestions:create`, whose answer comes back
//!   as it was given. A failure to send leaves the copy diverged: the retry is pressing again.
//! - `suggestions:create` ([`create`], `createSuggestionCommand`): the record's half. The document
//!   is parsed to be refused early, then filed as an item on the "Pipeline changes" pipeline
//!   (`suggestionsPipeline`, made the first time anybody suggests anything: one human step offered
//!   to the admins and a terminal one to settle on), of EO's own `pipeline_change` type in the
//!   project the pipeline is in, and the document stored as it was sent, as the item's output.
//!
//! The organisation is reached through [`Organisation`]: on a desktop, the device record's
//! transport (`managed.client()`), which carries this machine's device token; none where it is
//! not signed in. A document only the backend can judge (C7's `Unjudged`) is handed back whole.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use crate::core::boot::templates::graph::create_pipeline;
use crate::core::channels::checks::{self, Acting, Checked};
use crate::core::channels::identity::people::{acting_caller, find_group_by_name, save_group};
use crate::core::channels::transfer::document::{Parsed, parse_export};
use crate::core::channels::transfer::export::{Exported, export_pipeline};
use crate::core::repo::graph_writes::{create_route, create_step, set_entry_step, set_step_owner};
use crate::core::repo::pipelines::{get_pipeline, list_pipelines, list_steps_for_pipeline};
use crate::core::store::sql::{bound, first, js};
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::{expected, object, ok, refused};

/// The channels answered here.
pub const CHANNELS: [&str; 2] = ["pipelines:suggest", "suggestions:create"];

/// `SUGGESTIONS_PIPELINE_NAME`, `SUGGESTION_STEP_NAME`, `SUGGESTION_DONE_STEP_NAME`,
/// `ADMINS_GROUP_NAME`, `SUGGESTION_PACK_SLUG` and `SUGGESTION_ITEM_TYPE_SLUG`
/// (`packages/core/src/suggestions.ts`).
const SUGGESTIONS_PIPELINE_NAME: &str = "Pipeline changes";
const SUGGESTION_STEP_NAME: &str = "Review the change";
const SUGGESTION_DONE_STEP_NAME: &str = "Settled";
const ADMINS_GROUP_NAME: &str = "Admins";
const SUGGESTION_PACK_SLUG: &str = "eo";
const SUGGESTION_ITEM_TYPE_SLUG: &str = "pipeline_change";

/// `suggestChangeCommand`'s refusals.
const PIPELINE_GONE: &str = "That pipeline no longer exists.";
const NOBODY_TO_SUGGEST_TO: &str = "This machine is not signed in to an organisation server, so there is nobody to suggest this to. A pipeline nobody publishes is yours to edit here.";

/// The review step's instructions, and the settled step's.
const REVIEW_INSTRUCTIONS: &str = "Somebody suggested a change to a pipeline this organisation manages. Read the diff, ask in the thread, then approve it or send it back.";
const SETTLED_INSTRUCTIONS: &str = "Where a suggestion comes to rest, approved or not.";

/// `SUGGESTION_RESULTS`: Approve and Send back, as the step declares them.
fn suggestion_results() -> Value {
    json!([
        { "key": "approved", "label": "Approve", "tone": "success", "requiresComment": false },
        { "key": "changes", "label": "Send back", "tone": "warning", "requiresComment": true },
    ])
}

/// `SUGGESTION_ITEM_TYPE`: EO's own type for a suggestion, asking for nothing.
fn suggestion_item_type() -> Value {
    json!({
        "packSlug": SUGGESTION_PACK_SLUG,
        "slug": SUGGESTION_ITEM_TYPE_SLUG,
        "label": "Pipeline change",
        "plural": "Pipeline changes",
        "container": false,
        "specShape": { "type": "object", "properties": {}, "required": [] },
        "actionOverrides": {},
    })
}

/// The organisation's record, as `pipelines:suggest` reaches it (`context.managed?.client()`).
pub trait Organisation {
    /// Whether this machine is signed in to one: `client() !== null`.
    fn signed_in(&self) -> bool;
    /// `client.request("suggestions:create", payload)`: the contract's envelope, or what the
    /// transport threw.
    fn send(&self, payload: Value) -> LocalFuture<Result<Value, String>>;
}

/// The device record the core's supervisor installed, and its transport.
pub struct SignedIn;

impl Organisation for SignedIn {
    fn signed_in(&self) -> bool {
        crate::core::record::device_record::installed().is_some_and(|record| record.linked())
    }

    fn send(&self, payload: Value) -> LocalFuture<Result<Value, String>> {
        let asking = crate::core::record::device_record::installed()
            .and_then(|record| record.request("suggestions:create", payload));
        Box::pin(async move {
            match asking {
                Some(asking) => asking.await,
                None => Err("EO is not signed in to an organisation.".to_owned()),
            }
        })
    }
}

/// What a channel here came to.
pub enum Answered {
    /// The envelope.
    Envelope(Value),
    /// A document only the backend can judge: the payload, to hand back whole.
    HandBack,
}

// ── The payloads ────────────────────────────────────────────────────

/// `suggestions:create`'s payload.
pub struct Create {
    pub pipeline_id: String,
    pub pipeline_name: String,
    /// `basedOn`: a positive integer, or `null`.
    pub based_on: Value,
    pub document: String,
    pub acting: Acting,
}

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// `z.number().int().positive().nullable().default(null)`.
fn based_on(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<Value> {
    match fields.get("basedOn") {
        None | Some(Value::Null) => Some(Value::Null),
        Some(Value::Number(number)) => {
            let value = number.as_f64().unwrap_or(f64::NAN);
            if value.fract() != 0.0 || !value.is_finite() {
                issues.push("Invalid input: expected int, received number".into());
                None
            } else if value > MAX_SAFE_INTEGER {
                issues.push("Too big: expected int to be <=9007199254740991".into());
                None
            } else if value < -MAX_SAFE_INTEGER {
                issues.push("Too small: expected int to be >=-9007199254740991".into());
                None
            } else if value <= 0.0 {
                issues.push("Too small: expected number to be >0".into());
                None
            } else {
                Some(Value::Number(number.clone()))
            }
        }
        other => {
            issues.push(expected("number", other));
            None
        }
    }
}

/// `suggestions:create`: `{ pipelineId, pipelineName, basedOn, document, ...ACTING_DEVICE }`.
pub fn check_create(payload: Option<&Value>) -> Checked<Create> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let pipeline_id = checks::string(fields, "pipelineId", &mut issues);
    let pipeline_name = checks::string(fields, "pipelineName", &mut issues);
    let based_on = based_on(fields, &mut issues);
    let document = checks::string(fields, "document", &mut issues);
    let acting = checks::acting(fields, &mut issues);
    let checked = match (pipeline_id, pipeline_name, based_on, document, acting) {
        (Some(pipeline_id), Some(pipeline_name), Some(based_on), Some(document), Some(acting)) => {
            Some(Create {
                pipeline_id,
                pipeline_name,
                based_on,
                document,
                acting,
            })
        }
        _ => None,
    };
    checks::done(checked, issues)
}

// ── The desktop's half ──────────────────────────────────────────────

/// `markDiverged(db, pipelineId, versionId, at)`: the mark, unless one is there already.
fn mark_diverged(store: &Store, pipeline_id: &str, version_id: &Value) -> Outcome<()> {
    let at = store.now();
    store.write(|connection| {
        if super::suggestions::is_diverged(connection, pipeline_id)? {
            return Ok(());
        }
        connection.execute(
            "UPDATE pipelines SET diverged_from_version_id = ?2, diverged_at = ?3, updated_at = ?3 WHERE pipelines.id = ?1",
            rusqlite::params![pipeline_id, crate::core::store::sql::bind(version_id), at],
        )?;
        Ok(())
    })
}

/// `basedOnVersion(db, pipelineId)`: the number of the version this machine's copy was made from.
fn based_on_version(store: &Store, pipeline_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        let Some(version_id) = super::suggestions::diverged_from(connection, pipeline_id)? else {
            return Ok(Value::Null);
        };
        Ok(first(
            connection,
            "SELECT number FROM pipeline_versions WHERE pipeline_versions.id = ?1",
            &[bound(&version_id)],
        )?
        .map_or(Value::Null, |row| js(&row[0])))
    })
}

/// `suggestChangeCommand(db, context, { pipelineId })`.
pub async fn suggest(
    store: &Store,
    organisation: &dyn Organisation,
    pipeline_id: &str,
) -> Outcome<Answered> {
    let refuse = |problem: Value| {
        Ok(Answered::Envelope(json!({
            "suggested": false, "itemId": null, "itemKey": null, "problem": problem,
        })))
    };
    let Some(pipeline) = store.read(|connection| get_pipeline(connection, pipeline_id))? else {
        return refuse(json!(PIPELINE_GONE));
    };
    if !organisation.signed_in() {
        return refuse(json!(NOBODY_TO_SUGGEST_TO));
    }

    // Diverged only where there is something to diverge from (`publishedPipelineRow`).
    let published = store.read(|connection| {
        first(
            connection,
            "SELECT version_id FROM published_sections WHERE (published_sections.section = 'pipelines' AND published_sections.subject_id = ?1)",
            &[bound(pipeline_id)],
        )
    })?;
    if let Some(published) = published {
        mark_diverged(store, pipeline_id, &js(&published[0]))?;
    }

    let document = match store.read(|connection| export_pipeline(connection, pipeline_id))? {
        Exported::Document(document) => document,
        Exported::Refused(reason) => return refuse(json!(reason)),
        Exported::Unjudged => return Ok(Answered::HandBack),
    };

    let based_on = based_on_version(store, pipeline_id)?;
    let answer = organisation
        .send(json!({
            "pipelineId": pipeline_id,
            "pipelineName": pipeline["name"],
            "basedOn": based_on,
            "document": crate::core::memory::js::stringify_pretty(&document),
        }))
        .await
        .map_err(Thrown)?;
    if answer["ok"] != Value::Bool(true) {
        return refuse(answer["error"]["message"].clone());
    }
    let data = &answer["data"];
    let or_null = |key: &str| data.get(key).cloned().unwrap_or(Value::Null);
    Ok(Answered::Envelope(json!({
        // `answer.data.itemId !== null`: an absent one is not null.
        "suggested": data.get("itemId") != Some(&Value::Null),
        "itemId": or_null("itemId"),
        "itemKey": or_null("itemKey"),
        "problem": or_null("problem"),
    })))
}

// ── The record's half ───────────────────────────────────────────────

/// `whereSuggestionsLand(db, pipelineId)`: the pipeline's project, else the one this installation
/// shows, else its first.
fn where_suggestions_land(store: &Store, pipeline_id: &str) -> Outcome<Value> {
    let project = store
        .read(|connection| get_pipeline(connection, pipeline_id))?
        .map_or(Value::Null, |pipeline| pipeline["projectId"].clone());
    if !project.is_null() {
        return Ok(project);
    }
    let active = crate::core::channels::commands::active_project_id(store)?;
    if !active.is_null() {
        return Ok(active);
    }
    Ok(crate::core::channels::commands::list_projects(store)?
        .first()
        .map_or(Value::Null, |project| project["id"].clone()))
}

/// `adminsGroupId(db)`: the group by that name, or one made with every admin on it.
fn admins_group_id(store: &Store) -> Outcome<String> {
    if let Some(existing) =
        store.read(|connection| find_group_by_name(connection, ADMINS_GROUP_NAME))?
    {
        return Ok(existing["id"].as_str().unwrap_or_default().to_owned());
    }
    let admins: Vec<String> = store
        .read(crate::core::channels::identity::people::list_people)?
        .iter()
        .filter(|person| person["isAdmin"] == Value::Bool(true))
        .filter_map(|person| person["id"].as_str().map(str::to_owned))
        .collect();
    let saved = save_group(store, None, ADMINS_GROUP_NAME, &admins)?;
    Ok(saved["id"].as_str().unwrap_or_default().to_owned())
}

/// `suggestionsPipeline(db)`: the "Pipeline changes" pipeline and its review step, made the first
/// time anybody suggests anything.
fn suggestions_pipeline(store: &Store) -> Outcome<(String, String)> {
    let existing = store.read(|connection| {
        let Some(pipeline) = list_pipelines(connection, None, false)?
            .into_iter()
            .find(|pipeline| pipeline["name"] == SUGGESTIONS_PIPELINE_NAME)
        else {
            return Ok(None);
        };
        let id = pipeline["id"].as_str().unwrap_or_default().to_owned();
        let review = list_steps_for_pipeline(connection, &id)?
            .into_iter()
            .find(|step| step["name"] == SUGGESTION_STEP_NAME)
            .and_then(|step| step["id"].as_str().map(str::to_owned));
        Ok(Some((id, review)))
    })?;
    if let Some((pipeline_id, Some(review))) = &existing {
        return Ok((pipeline_id.clone(), review.clone()));
    }

    let writer = std::sync::Arc::clone(store.writer());
    let now = store.now();
    let (pipeline_id, review) = store.write(|connection| {
        let pipeline_id = match &existing {
            Some((id, _)) => id.clone(),
            None => create_pipeline(
                connection,
                &writer,
                &Value::Null,
                &json!(SUGGESTIONS_PIPELINE_NAME),
                &Value::Null,
                0,
            )?,
        };
        let step = |fields: Value| -> rusqlite::Result<String> {
            let fields = fields.as_object().cloned().unwrap_or_default();
            create_step(connection, &writer.new_id(), &fields)
        };
        let review = step(json!({
            "pipelineId": pipeline_id,
            "position": 0,
            "name": SUGGESTION_STEP_NAME,
            "type": "user",
            "instructionsSummary": REVIEW_INSTRUCTIONS,
            "results": suggestion_results(),
        }))?;
        let settled = step(json!({
            "pipelineId": pipeline_id,
            "position": 1,
            "name": SUGGESTION_DONE_STEP_NAME,
            "type": "user",
            "isTerminal": true,
            "instructionsSummary": SETTLED_INSTRUCTIONS,
        }))?;
        for (position, result) in suggestion_results()
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let route = json!({
                "pipelineId": pipeline_id,
                "fromStepId": review,
                "resultKey": result["key"],
                "label": result["label"],
                "tone": result["tone"],
                "target": settled,
                "position": position,
            });
            create_route(
                connection,
                &writer.new_id(),
                route.as_object().unwrap_or(&Map::new()),
            )?;
        }
        set_entry_step(connection, &pipeline_id, Some(&review), now)?;
        Ok((pipeline_id, review))
    })?;
    // Offered to the admins rather than held by one of them.
    let group = admins_group_id(store)?;
    store.write(|connection| set_step_owner(connection, &review, None, Some(&group)))?;
    Ok((pipeline_id, review))
}

/// `ensureSuggestionItemType(db, projectId)`: the suggestion type, in the scope the item is
/// filed in.
fn ensure_suggestion_item_type(store: &Store, project_id: &Value) -> Outcome<()> {
    let scope = project_id.as_str();
    let held = store.read(|connection| {
        let found = match scope {
            None => first(
                connection,
                "SELECT id FROM item_types WHERE (item_types.project_id IS NULL AND item_types.pack_slug = ?1 AND item_types.slug = ?2)",
                &[bound(SUGGESTION_PACK_SLUG), bound(SUGGESTION_ITEM_TYPE_SLUG)],
            )?,
            Some(project) => first(
                connection,
                "SELECT id FROM item_types WHERE (item_types.project_id = ?1 AND item_types.pack_slug = ?2 AND item_types.slug = ?3)",
                &[bound(project), bound(SUGGESTION_PACK_SLUG), bound(SUGGESTION_ITEM_TYPE_SLUG)],
            )?,
        };
        Ok(found.is_some())
    })?;
    if held {
        return Ok(());
    }
    crate::core::boot::insert_item_type(store, scope, &suggestion_item_type())
}

/// `createSuggestionCommand(db, input)`.
pub fn create(store: &Store, input: &Create) -> Outcome<Answered> {
    let answer = |item_id: Value, item_key: Value, problem: Value| {
        Ok(Answered::Envelope(
            json!({ "itemId": item_id, "itemKey": item_key, "problem": problem }),
        ))
    };
    match parse_export(&input.document) {
        Parsed::Document(_) => {}
        Parsed::Refused(reason) => return answer(Value::Null, Value::Null, json!(reason)),
        Parsed::Unjudged => return Ok(Answered::HandBack),
    }

    let caller = store.read(|connection| acting_caller(connection, &input.acting))?;
    let project_id = where_suggestions_land(store, &input.pipeline_id)?;
    let (pipeline_id, step_id) = suggestions_pipeline(store)?;
    ensure_suggestion_item_type(store, &project_id)?;

    let author_name = caller
        .person
        .as_ref()
        .map_or(Value::Null, |person| person["name"].clone());
    let title =
        core_suggestions_rs::port::suggestion_title(input.pipeline_name.clone()).map_err(Thrown)?;
    let body = core_suggestions_rs::port::suggestion_body(json!({
        "pipelineName": input.pipeline_name,
        "basedOn": input.based_on,
        "author": author_name,
    }))
    .map_err(Thrown)?;
    let mut item = json!({
        "type": { "packSlug": SUGGESTION_PACK_SLUG, "slug": SUGGESTION_ITEM_TYPE_SLUG },
        "projectId": project_id,
        "title": title,
        "body": body,
        "spec": {
            "pipelineId": input.pipeline_id,
            "pipelineName": input.pipeline_name,
            "basedOn": input.based_on,
        },
        "stepId": step_id,
        "pipelineId": pipeline_id,
    });
    if let Some(person) = &caller.person {
        item["createdBy"] = person["id"].clone();
    }
    let created = match crate::core::roles::item_create::create_item(store, &item)? {
        Ok(created) => created,
        Err(problem) => return answer(Value::Null, Value::Null, json!(problem)),
    };

    // `humanAuthor(caller)`: the person only where a device served them.
    let author = match &caller.person {
        Some(person) if caller.served => json!({ "type": "human", "personId": person["id"] }),
        _ => json!({ "type": "human" }),
    };
    crate::core::store::comments::post_output_comment(
        store,
        &json!({ "itemId": created["id"], "author": author, "body": input.document }),
    )?;
    answer(created["id"].clone(), created["key"].clone(), Value::Null)
}

// ── The channels ────────────────────────────────────────────────────

/// `channel`'s answer to `payload` in the envelope, with its registration's pushes; `None` for a
/// channel not held here. A document only the backend judges is handed to `hand_back`.
pub fn answer_later(
    store: Rc<Store>,
    organisation: Rc<dyn Organisation>,
    channel: &str,
    payload: Option<&Value>,
) -> Option<LocalFuture<Answered>> {
    let channel = channel.to_owned();
    match channel.as_str() {
        "pipelines:suggest" => {
            let pipeline_id = match checks::one_string(payload, "pipelineId") {
                Ok(pipeline_id) => pipeline_id,
                Err(issues) => {
                    return Some(Box::pin(std::future::ready(Answered::Envelope(refused(
                        &channel, issues,
                    )))));
                }
            };
            Some(Box::pin(async move {
                match suggest(&store, organisation.as_ref(), &pipeline_id).await {
                    // `announcePipeline`: every screen hears, whatever the answer.
                    Ok(Answered::Envelope(data)) => {
                        store.push("config:changed", json!({}));
                        Answered::Envelope(ok(data))
                    }
                    Ok(Answered::HandBack) => Answered::HandBack,
                    Err(Thrown(error)) => Answered::Envelope(internal_error(&channel, &error)),
                }
            }))
        }
        "suggestions:create" => {
            let answered = match check_create(payload) {
                Err(issues) => Answered::Envelope(refused(&channel, issues)),
                Ok(input) => match create(&store, &input) {
                    Ok(Answered::Envelope(data)) => {
                        // A suggestion is an item: the board hears about it as any new one.
                        if let Some(item_id) = data["itemId"].as_str() {
                            store.push("items:changed", json!({ "itemId": item_id }));
                        }
                        Answered::Envelope(ok(data))
                    }
                    Ok(Answered::HandBack) => Answered::HandBack,
                    Err(Thrown(error)) => Answered::Envelope(internal_error(&channel, &error)),
                },
            };
            Some(Box::pin(std::future::ready(answered)))
        }
        _ => None,
    }
}

/// `handleIpcRequest`'s answer to a handler that threw, in the packaged build's words.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}
