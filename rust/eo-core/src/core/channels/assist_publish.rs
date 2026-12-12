//! Publishing a draft the assistant raised, and the chat about a held template update (rust/W8.md,
//! LB-3), answered where the chat's view is (`assist_view`), so only where no backend is spawned,
//! as C8b's and LA-3's presses.
//!
//! - `assist:draft` — `readAssistDraftForPublishWithRecord`: the graph behind a draft card, held
//!   to "newest wins", the section lock on a rename or new icon, the template step ids of a draft
//!   resolving a held update, the record asked about an update it holds, and a design card's
//!   trial (`designCardView`). Writes nothing.
//! - `assist:draftPublished` — `assistDraftPublished`: a published draft resolving the held update
//!   its chat was opened for, checked against the pipeline as it stands (invariant 5).
//! - `assist:publishNew` — `publishNewAssistPipeline`: the pipeline a draft names, created and saved
//!   through the one save in one transaction.
//! - `assist:publishOnRecord` — `publishOnRecord`: a draft resolving an update the organisation's
//!   record holds, published there, and here where this desktop keeps its own copy.
//! - `assist:openUpdateConflict` — `openUpdateConflictAssist`: Fix with assistant, the chat made
//!   once on whichever record holds the conflict (`roles::update_conflict_chat`), shown.
//!
//! A save these reach is told whether this process runs modules as the channels beside it were
//! (`pipelines::save::installed_module_host`, W8 LC-1), so a draft whose entry rules run a
//! catalogued module is judged here as `pipeline:save` judges it.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::assist_view::AssistView;
use super::checks::{Checked, done, nullable_string, string};
use super::comments::with_deps;
use super::live::LiveSupervisor;
use super::pipelines::save::{SaveOptions, Saved, save_pipeline};
use super::pipelines::{
    held, resolve_update_conflict_through_record, update_conflict_through_record,
};
use crate::core::boot::templates::conflicts::{Conflict, get_update_conflict};
use crate::core::boot::templates::graph::create_pipeline;
use crate::core::repo::pipelines::{list_routes_for_pipeline, list_steps_for_pipeline};
use crate::core::roles::architect::architect_agent;
use crate::core::roles::assist::{assist_chat_project_id, resume_assist_room};
use crate::core::roles::assist_drafts::{
    assist_draft_for_publish, is_assist_draft_card, modules_waiting_reason,
};
use crate::core::roles::conversation_view::{Kind, approvable_ids};
use crate::core::roles::prompts::ASSIST_STEP;
use crate::core::roles::update_conflict_chat::{Answerer, ChatRequest, open_update_conflict_chat};
use crate::core::store::sql::{bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, comments, items};
use crate::core::supervisor::seams::LocalFuture;
use crate::core::trials::design::{design_card_view, design_trial_problem};
use crate::ported::{object, ok, refused};

/// The presses answered here, where the view is installed.
pub const CHANNELS: [&str; 5] = [
    "assist:draft",
    "assist:draftPublished",
    "assist:publishNew",
    "assist:publishOnRecord",
    "assist:openUpdateConflict",
];

pub(super) const SUPERSEDED: &str =
    "That draft has been superseded by a newer one. Read the latest and publish that instead.";

/// `handleIpcRequest`'s answer to a handler that threw, in the packaged build's words.
pub(super) fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

fn s(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// `!platform.hasMachine`: whether this database is the organisation's record itself.
pub(super) fn on_the_record() -> bool {
    crate::core::record::device_record::installed().is_some_and(|record| record.is_the_record())
}

// ── Payloads ────────────────────────────────────────────────────────

enum Input {
    Card {
        conversation: String,
        message: String,
    },
    Conflict {
        conflict: String,
        comment: Option<String>,
    },
}

/// `{ conversationId: z.string(), messageId: z.string() }`.
fn card(payload: Option<&Value>) -> Checked<Input> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let conversation = string(fields, "conversationId", &mut issues);
    let message = string(fields, "messageId", &mut issues);
    done(
        conversation
            .zip(message)
            .map(|(conversation, message)| Input::Card {
                conversation,
                message,
            }),
        issues,
    )
}

/// `{ conflictId: z.string().min(1), commentId: z.string().nullable() }`.
fn conflict(payload: Option<&Value>) -> Checked<Input> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let conflict = match fields.get("conflictId") {
        Some(Value::String(id)) if id.encode_utf16().count() < 1 => {
            issues.push("Too small: expected string to have >=1 characters".into());
            None
        }
        _ => string(fields, "conflictId", &mut issues),
    };
    let comment = nullable_string(fields, "commentId", &mut issues);
    done(
        conflict
            .zip(comment)
            .map(|(conflict, comment)| Input::Conflict { conflict, comment }),
        issues,
    )
}

/// One of [`CHANNELS`], in the `IpcResult` envelope.
pub fn answer(view: &Rc<AssistView>, channel: &str, payload: Option<&Value>) -> LocalFuture<Value> {
    let channel = channel.to_owned();
    let view = Rc::clone(view);
    let checked = match channel.as_str() {
        "assist:openUpdateConflict" => conflict(payload),
        _ => card(payload),
    };
    Box::pin(async move {
        let input = match checked {
            Err(issues) => return refused(&channel, issues),
            Ok(input) => input,
        };
        let answered = match (channel.as_str(), input) {
            (
                "assist:draft",
                Input::Card {
                    conversation,
                    message,
                },
            ) => read_draft_with_record(&view, &conversation, &message).await,
            (
                "assist:draftPublished",
                Input::Card {
                    conversation,
                    message,
                },
            ) => draft_published(&view, &conversation, &message),
            (
                "assist:publishNew",
                Input::Card {
                    conversation,
                    message,
                },
            ) => publish_new(&view, &conversation, &message),
            (
                "assist:publishOnRecord",
                Input::Card {
                    conversation,
                    message,
                },
            ) => publish_on_record(&view, &conversation, &message).await,
            ("assist:openUpdateConflict", Input::Conflict { conflict, comment }) => {
                open_update_conflict(&view, &conflict, comment.as_deref()).await
            }
            _ => Err(Thrown(format!("{channel} was checked as another channel"))),
        };
        match answered {
            Ok(data) => ok(data),
            Err(Thrown(error)) => internal_error(&channel, &error),
        }
    })
}

// ── The conversation and its held update ────────────────────────────

/// `assistConversationForWrite(db, conversationId)`.
pub(super) fn conversation_for_write(store: &Store, conversation_id: &str) -> Outcome<Value> {
    let Some(conversation) =
        store.read(|connection| items::get_item(connection, conversation_id))?
    else {
        return Err(Thrown("That conversation does not exist.".into()));
    };
    if conversation["stepId"] != ASSIST_STEP {
        return Err(Thrown("That is not an assist conversation.".into()));
    }
    if !conversation["archivedAt"].is_null() {
        return Err(Thrown("That conversation is closed.".into()));
    }
    Ok(conversation)
}

/// Whether `message_id` is a card of the newest turn still open (`approvableIds(…, ASSIST)`).
pub(super) fn approvable(
    view: &AssistView,
    conversation: &Value,
    message_id: &str,
) -> Outcome<bool> {
    with_deps(view.store(), view.supervisor(), |deps| {
        Ok(approvable_ids(deps, conversation, Kind::Assist, None)?.contains(message_id))
    })
}

/// `assistDraftForPublish(db, conversation, commentId)`.
fn draft_for_publish(view: &AssistView, conversation: &Value, comment_id: &str) -> Outcome<Value> {
    with_deps(view.store(), view.supervisor(), |deps| {
        assist_draft_for_publish(deps, conversation, comment_id)
    })
}

/// `openUpdateConflictForChat(db, chatId)`: the open conflict whose chat this is.
fn open_update_conflict_for_chat(store: &Store, chat_id: &str) -> Outcome<Option<Conflict>> {
    let id = store.read(|connection| {
        first(
            connection,
            "SELECT id FROM pipeline_update_conflicts WHERE (pipeline_update_conflicts.chat_id = ?1 AND \
             pipeline_update_conflicts.resolved_at IS NULL)",
            &[bound(chat_id)],
        )
    })?;
    let Some(id) = id.map(|row| s(&js(&row[0]))) else {
        return Ok(None);
    };
    Ok(store
        .read(|connection| get_update_conflict(connection, &id))?
        .map(|(conflict, ..)| conflict))
}

/// `heldUpdateFor(db, conversation, pipelineId, place)`: the open conflict the chat was opened for,
/// where it holds this pipeline and this database is the one to hold it.
pub(crate) fn held_update_for(
    store: &Store,
    conversation: &Value,
    pipeline_id: &Value,
    on_the_record: bool,
) -> Outcome<Option<Conflict>> {
    let Some(pipeline_id) = pipeline_id.as_str() else {
        return Ok(None);
    };
    if held::update_held_elsewhere(store, pipeline_id, on_the_record)? {
        return Ok(None);
    }
    Ok(
        open_update_conflict_for_chat(store, &s(&conversation["id"]))?
            .filter(|held| held.pipeline_id == pipeline_id),
    )
}

fn template_step_ids(read: &Value) -> Map<String, Value> {
    read["templateStepIds"]
        .as_object()
        .cloned()
        .unwrap_or_default()
}

fn steps_of(read: &Value) -> &[Value] {
    read["steps"].as_array().map_or(&[], Vec::as_slice)
}

// ── assist:draft ────────────────────────────────────────────────────

/// `noDraftToPublish(problem)`.
fn no_draft_to_publish(problem: &str) -> Value {
    json!({
        "pipelineId": null,
        "newPipelineName": null,
        "steps": [],
        "routes": [],
        "entryStepId": null,
        "problem": problem,
        "waiting": [],
        "waitingProblem": null,
        "actions": [],
        "rename": null,
        "icon": null,
        "restoredFrom": null,
        "updateConflictId": null,
        "updateConflictOnRecord": false,
        "trial": null,
    })
}

/// `metadataLockedReason(lock, rename, icon)`.
pub(super) fn metadata_locked_reason(lock: &Value, rename: &Value, icon: &Value) -> String {
    let by = if lock["publishedBy"].is_null() {
        String::new()
    } else {
        format!(" {} published it.", s(&lock["publishedBy"]))
    };
    let what = match (rename.is_null(), icon.is_null()) {
        (false, false) => "renames the pipeline and changes its icon",
        (false, true) => "renames the pipeline",
        _ => "changes the pipeline's icon",
    };
    format!(
        "The {} section is managed by your organisation.{by} This draft {what}, which this machine cannot change, so nothing was published — \
         not the graph either, since half of the card is not what Publish was pressed on. Ask for the draft again without the new name or icon to publish the rest.",
        s(&lock["section"])
    )
}

/// `readAssistDraftForPublish(db, input, place)`.
pub(super) fn read_draft(
    view: &AssistView,
    conversation_id: &str,
    message_id: &str,
    on_the_record: bool,
) -> Outcome<Value> {
    let store = view.store();
    let conversation = conversation_for_write(store, conversation_id)?;
    if !approvable(view, &conversation, message_id)? {
        return Ok(no_draft_to_publish(SUPERSEDED));
    }
    let read = draft_for_publish(view, &conversation, message_id)?;
    if read["ok"] != true {
        return Ok(no_draft_to_publish(&s(&read["reason"])));
    }
    if let Some(pipeline_id) = read["pipelineId"].as_str()
        && (!read["rename"].is_null() || !read["icon"].is_null())
    {
        let lock = crate::core::door::section_lock_for(
            store,
            "pipelines:update",
            Some(&json!({ "id": pipeline_id })),
        )?;
        if !lock.is_null() {
            return Ok(no_draft_to_publish(&metadata_locked_reason(
                &lock,
                &read["rename"],
                &read["icon"],
            )));
        }
    }
    let held = held_update_for(store, &conversation, &read["pipelineId"], on_the_record)?;
    if let Some(held) = &held
        && let Some(problem) = held::template_step_ids_problem(
            store,
            held,
            steps_of(&read),
            &template_step_ids(&read),
        )?
    {
        return Ok(no_draft_to_publish(&problem));
    }
    let waiting = read["waiting"].as_array().cloned().unwrap_or_default();
    let mut answer = json!({
        "pipelineId": read["pipelineId"],
        "newPipelineName": read["newPipelineName"],
        "steps": read["steps"],
        "routes": read["routes"],
        "entryStepId": read["entryStepId"],
    });
    if let Some(rules) = read.get("entryRules") {
        answer["entryRules"] = rules.clone();
    }
    for (key, value) in [
        ("problem", Value::Null),
        ("waiting", json!(waiting)),
        (
            "waitingProblem",
            if waiting.is_empty() {
                Value::Null
            } else {
                json!(modules_waiting_reason(&waiting))
            },
        ),
        ("actions", read["actions"].clone()),
        ("rename", read["rename"].clone()),
        ("icon", read["icon"].clone()),
        ("restoredFrom", read["restoredFrom"].clone()),
        (
            "updateConflictId",
            held.as_ref().map_or(Value::Null, |held| json!(held.id)),
        ),
        ("updateConflictOnRecord", json!(false)),
        ("trial", Value::Null),
    ] {
        answer[key] = value;
    }
    let Some(comment) = comments::get_comment(store, message_id)? else {
        return Ok(answer);
    };
    let prepared = answer.clone();
    let trial = with_deps(store, view.supervisor(), |deps| {
        design_card_view(deps, &conversation, &comment, &prepared, &|card| {
            design_trial_problem(
                deps,
                &conversation,
                card,
                &|_| Ok(Some(prepared.clone())),
                on_the_record,
            )
        })
    })?;
    answer["trial"] = trial.unwrap_or(Value::Null);
    Ok(answer)
}

/// `readAssistDraftForPublishWithRecord(db, record, input, place)`: the read, and the record asked
/// whether a draft for a pipeline it holds resolves its held update.
pub(super) async fn read_draft_with_record(
    view: &AssistView,
    conversation_id: &str,
    message_id: &str,
) -> Outcome<Value> {
    let place = on_the_record();
    let read = read_draft(view, conversation_id, message_id, place)?;
    let store = view.store();
    let Some(pipeline_id) = read["pipelineId"].as_str().map(str::to_owned) else {
        return Ok(read);
    };
    if !read["problem"].is_null()
        || !read["updateConflictId"].is_null()
        || !held::update_held_elsewhere(store, &pipeline_id, place)?
    {
        return Ok(read);
    }
    let asked = update_conflict_through_record(store, &pipeline_id).await?;
    let conflict = &asked["conflict"];
    if conflict.is_null() && asked["authoritative"] != true {
        let problem = if asked["problem"].is_null() {
            "it did not answer.".to_owned()
        } else {
            s(&asked["problem"])
        };
        return Ok(no_draft_to_publish(&format!(
            "This draft is for a pipeline your organisation's record holds, and EO could not ask the record whether it resolves a held template update, so nothing was published. \
             Try again once the record can be reached: {problem}"
        )));
    }
    if conflict.is_null() || conflict["chatId"] != conversation_id {
        return Ok(read);
    }
    let mut read = read;
    read["updateConflictId"] = conflict["conflictId"].clone();
    read["updateConflictOnRecord"] = json!(true);
    Ok(read)
}

// ── assist:draftPublished ───────────────────────────────────────────

/// `currentVersion(db, pipelineId)`'s `createdAt`.
fn current_version_created_at(store: &Store, pipeline_id: &str) -> Outcome<Option<f64>> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT pipeline_versions.created_at FROM pipelines JOIN pipeline_versions \
             ON pipeline_versions.id = pipelines.current_version_id WHERE pipelines.id = ?1",
            &[bound(pipeline_id)],
        )?
        .and_then(|row| js(&row[0]).as_f64()))
    })
}

/// `assistDraftPublished(db, input, place)`; `items:changed` where it resolved, as its handler
/// pushes.
fn draft_published(view: &AssistView, conversation_id: &str, message_id: &str) -> Outcome<Value> {
    let answer = assist_draft_published(view, conversation_id, message_id)?;
    if answer["resolved"] == true {
        view.store().push("items:changed", json!({}));
    }
    Ok(answer)
}

/// `assistDraftPublished(db, input, place)` itself, which pushes nothing: Approve and publish
/// (`assist_approve`) asks it after its own commit, and pushes as its own handler does.
pub(super) fn assist_draft_published(
    view: &AssistView,
    conversation_id: &str,
    message_id: &str,
) -> Outcome<Value> {
    let store = view.store();
    let still = |problem: String| json!({ "resolved": false, "problem": format!("The template update is still held: {problem}") });
    let conversation = store
        .read(|connection| items::get_item(connection, conversation_id))?
        .filter(|conversation| conversation["stepId"] == ASSIST_STEP);
    let comment = match &conversation {
        None => None,
        Some(_) => comments::get_comment(store, message_id)?,
    };
    let (Some(conversation), Some(comment)) = (conversation, comment) else {
        return Ok(json!({ "resolved": false, "problem": "That message is not a draft card." }));
    };
    let is_card = comment["itemId"] == conversation["id"]
        && with_deps(store, view.supervisor(), |deps| {
            is_assist_draft_card(deps, &s(&conversation["id"]), &s(&comment["id"]), None)
        })?;
    if !is_card {
        return Ok(json!({ "resolved": false, "problem": "That message is not a draft card." }));
    }
    let read = draft_for_publish(view, &conversation, &s(&comment["id"]))?;
    let read_ok = read["ok"] == true;
    let pipeline = if read_ok {
        read["pipelineId"].clone()
    } else {
        Value::Null
    };
    let Some(held) = held_update_for(store, &conversation, &pipeline, on_the_record())? else {
        return Ok(json!({ "resolved": false, "problem": null }));
    };
    if !read_ok {
        return Ok(still(s(&read["reason"])));
    }
    let version = current_version_created_at(store, &held.pipeline_id)?;
    if version.is_none_or(|created| created < comment["createdAt"].as_f64().unwrap_or(0.0)) {
        return Ok(still(
            "this draft has not been published since it was offered.".into(),
        ));
    }
    let agents = store.read(crate::core::repo::agents::list_agents)?;
    let kinded = |steps: Vec<Value>| -> Outcome<Vec<Value>> {
        steps
            .into_iter()
            .map(|step| desktop_stepagents_rs::port::with_kind(json!(agents), step).map_err(Thrown))
            .collect()
    };
    let published = json!({
        "steps": kinded(steps_of(&read).to_vec())?,
        "routes": read["routes"],
    });
    let live_steps: Vec<Value> = store
        .read(|connection| list_steps_for_pipeline(connection, &held.pipeline_id))?
        .into_iter()
        .filter(|step| step["offBoard"] != true)
        .collect();
    let live = json!({
        "steps": kinded(live_steps)?,
        "routes": store.read(|connection| list_routes_for_pipeline(connection, &held.pipeline_id))?,
    });
    let compared = templatemerge_rs::port::compare_three_way(published.clone(), live, published)
        .map_err(Thrown)?;
    if compared["changes"]
        .as_array()
        .is_some_and(|changes| !changes.is_empty())
    {
        return Ok(still("the pipeline as it stands is not this draft.".into()));
    }
    let map = template_step_ids(&read);
    if let Some(problem) = held::template_step_ids_problem(store, &held, steps_of(&read), &map)? {
        return Ok(still(problem));
    }
    Ok(
        match held::resolve_held_update(store, &held, "published", &map)? {
            Ok(()) => json!({ "resolved": true, "problem": null }),
            Err(problem) => still(problem),
        },
    )
}

// ── assist:publishNew ───────────────────────────────────────────────

/// `errorsOf(saved)`: the blocking half of what the save refused with, as one sentence.
pub(super) fn errors_of(saved: &Value) -> String {
    saved["problems"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|problem| problem["severity"] == "error")
        .map(|problem| s(&problem["message"]))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The save as `savePipeline` answers it, or the throw naming what is still the backend's.
pub(super) fn save(store: &Store, input: &Value) -> Outcome<Value> {
    let active = super::commands::active_project_id(store)?;
    let options = SaveOptions {
        module_host: super::pipelines::save::installed_module_host(),
        ..SaveOptions::default()
    };
    match save_pipeline(store, &active, input, &options, None)? {
        Saved::Answer(saved) => Ok(saved),
        Saved::HandBack(what) => Err(Thrown(format!(
            "the draft's save reaches {what}, which is the backend's"
        ))),
    }
}

/// [`save`] with `onStepsRemoved`: the steps the save left unreachable handed to `removed`.
pub(super) fn save_with_removed(
    store: &Store,
    input: &Value,
    removed: &dyn Fn(Vec<String>),
) -> Outcome<Value> {
    let active = super::commands::active_project_id(store)?;
    let options = SaveOptions {
        module_host: super::pipelines::save::installed_module_host(),
        ..SaveOptions::default()
    };
    match save_pipeline(store, &active, input, &options, Some(removed))? {
        Saved::Answer(saved) => Ok(saved),
        Saved::HandBack(what) => Err(Thrown(format!(
            "the draft's save reaches {what}, which is the backend's"
        ))),
    }
}

/// `entryRulesOf(graph)` added to `input`.
pub(super) fn with_entry_rules(mut input: Value, graph: &Value) -> Value {
    if let Some(rules) = graph.get("entryRules") {
        input["entryRules"] = rules.clone();
    }
    input
}

/// `createAndSavePipeline(db, engine, projectId, name, graph)`, inside the caller's transaction:
/// the pipeline's id, or what the save refused it with.
pub(super) fn create_and_save_pipeline(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    project_id: &Value,
    name: &Value,
    graph: &Value,
) -> Outcome<Result<String, String>> {
    let home = store.read(|connection| {
        crate::ported::pipelines_writes::pipeline_home(
            connection,
            project_id
                .as_str()
                .map(|id| rusqlite::types::Value::Text(id.to_owned())),
        )
    })?;
    let Some(rusqlite::types::Value::Text(home)) = home else {
        return Ok(Err(
            crate::ported::pipelines_writes::PIPELINE_NEEDS_PROJECT.to_owned()
        ));
    };
    let writer = store.writer().clone();
    let position = store.now();
    let pipeline_id = store.write(|connection| {
        create_pipeline(
            connection,
            &writer,
            &json!(home),
            name,
            &graph["icon"],
            position,
        )
    })?;
    let placed = |key: &str| -> Vec<Value> {
        graph[key]
            .as_array()
            .into_iter()
            .flatten()
            .map(|each| {
                let mut each = each.clone();
                each["pipelineId"] = json!(pipeline_id);
                each
            })
            .collect()
    };
    let mut input = json!({
        "pipelineId": pipeline_id,
        "steps": placed("steps"),
        "routes": placed("routes"),
        "entryStepId": graph["entryStepId"].as_str().unwrap_or(""),
    });
    input = with_entry_rules(input, graph);
    if graph["actions"]
        .as_array()
        .is_some_and(|actions| !actions.is_empty())
    {
        input["actions"] = graph["actions"].clone();
    }
    let saved = save(store, &input)?;
    if saved["saved"] != true {
        return Ok(Err(errors_of(&saved)));
    }
    supervisor.notify_state_change(None);
    Ok(Ok(pipeline_id))
}

/// `publishNewAssistPipeline(db, engine, input)`; `config:changed` where it saved.
fn publish_new(view: &AssistView, conversation_id: &str, message_id: &str) -> Outcome<Value> {
    let store = view.store();
    let refuse =
        |problem: String| json!({ "saved": false, "pipelineId": null, "problem": problem });
    let conversation = conversation_for_write(store, conversation_id)?;
    if !approvable(view, &conversation, message_id)? {
        return Ok(refuse(SUPERSEDED.into()));
    }
    let graph = draft_for_publish(view, &conversation, message_id)?;
    if graph["ok"] != true {
        return Ok(refuse(s(&graph["reason"])));
    }
    let waiting = graph["waiting"].as_array().cloned().unwrap_or_default();
    if !waiting.is_empty() {
        return Ok(refuse(modules_waiting_reason(&waiting)));
    }
    if graph["newPipelineName"].is_null() {
        return Ok(refuse("That draft changes a pipeline that already exists rather than creating one, so there is nothing to create.".into()));
    }
    let project = store.read(|connection| {
        crate::core::repo::projects::chat_pipeline_project_id(
            connection,
            &conversation["projectId"],
        )
    })?;
    store.begin()?;
    let made = create_and_save_pipeline(
        store,
        view.supervisor(),
        &project,
        &graph["newPipelineName"],
        &graph,
    );
    store.end(matches!(made, Ok(Ok(_))))?;
    Ok(match made? {
        Ok(pipeline_id) => {
            store.push("config:changed", json!({}));
            json!({ "saved": true, "pipelineId": pipeline_id, "problem": null })
        }
        Err(problem) => refuse(format!("Nothing was created: {problem}")),
    })
}

// ── assist:publishOnRecord ──────────────────────────────────────────

/// `publishOnRecord(db, engine, record, input)`; `config:changed` where it saved, `items:changed`
/// where it resolved.
async fn publish_on_record(
    view: &AssistView,
    conversation_id: &str,
    message_id: &str,
) -> Outcome<Value> {
    let store = view.store();
    let refuse = |problem: String| json!({ "saved": false, "resolved": false, "problem": problem });
    let conversation = conversation_for_write(store, conversation_id)?;
    if !approvable(view, &conversation, message_id)? {
        return Ok(refuse(SUPERSEDED.into()));
    }
    let read = draft_for_publish(view, &conversation, message_id)?;
    if read["ok"] != true {
        return Ok(refuse(s(&read["reason"])));
    }
    let waiting = read["waiting"].as_array().cloned().unwrap_or_default();
    if !waiting.is_empty() {
        return Ok(refuse(modules_waiting_reason(&waiting)));
    }
    let Some(pipeline_id) = read["pipelineId"].as_str().map(str::to_owned) else {
        return Ok(refuse(
            "That draft creates a pipeline, so there is no held template update for it to resolve."
                .into(),
        ));
    };
    let carries_more = !read["rename"].is_null()
        || !read["icon"].is_null()
        || read["actions"]
            .as_array()
            .is_some_and(|actions| !actions.is_empty())
        || !read["restoredFrom"].is_null();
    if carries_more {
        return Ok(refuse(
            "This draft resolves a template update your organisation's record holds, and it also renames the pipeline, changes its icon, restores a version or brings action definitions. \
             Only the graph can be published on the record, so nothing was published. Ask for the draft again with the graph alone."
                .into(),
        ));
    }
    let graph = with_entry_rules(
        json!({ "steps": read["steps"], "routes": read["routes"], "entryStepId": read["entryStepId"] }),
        &read,
    );
    let request = json!({
        "pipelineId": pipeline_id,
        "resolution": "published",
        "chatId": conversation["id"],
        "graph": graph,
        "templateStepIds": read["templateStepIds"],
    });
    let answer = resolve_update_conflict_through_record(store, &request, Value::Null, None).await?;
    let result = if answer["resolved"] != true {
        json!({
            "saved": !answer["version"].is_null(),
            "resolved": false,
            "problem": answer["problem"],
        })
    } else if published_pipelines_section(store)? {
        json!({ "saved": true, "resolved": true, "problem": null })
    } else {
        let input = with_entry_rules(
            json!({
                "pipelineId": pipeline_id,
                "steps": read["steps"],
                "routes": read["routes"],
                "entryStepId": read["entryStepId"],
            }),
            &read,
        );
        let saved = save(store, &input)?;
        if saved["saved"] == true {
            view.supervisor().notify_state_change(None);
            json!({ "saved": true, "resolved": true, "problem": null })
        } else {
            json!({
                "saved": true,
                "resolved": true,
                "problem": format!(
                    "Published on your organisation's record, and the update is resolved there; this desktop's copy could not take it: {}",
                    errors_of(&saved)
                ),
            })
        }
    };
    if result["saved"] == true {
        store.push("config:changed", json!({}));
    }
    if result["resolved"] == true {
        store.push("items:changed", json!({}));
    }
    Ok(result)
}

/// `publishedSectionRow(db, "pipelines") !== undefined`.
fn published_pipelines_section(store: &Store) -> Outcome<bool> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT 1 FROM published_sections WHERE published_sections.section = 'pipelines'",
            &[],
        )?
        .is_some())
    })
}

// ── assist:openUpdateConflict ───────────────────────────────────────

/// `followChat(db, conversation)`: the window put on the chat's project where it is live, and the
/// project the window is on after.
pub(super) fn follow_chat(store: &Store, conversation: &Value) -> Outcome<Value> {
    if let Some(project_id) = assist_chat_project_id(store, conversation)? {
        let project = store
            .read(|connection| crate::core::repo::projects::get_project(connection, &project_id))?;
        if let Some(project) = project.filter(|project| project["archivedAt"].is_null()) {
            crate::core::repo::settings::set_setting(
                store,
                super::commands::ACTIVE_PROJECT_KEY,
                &project["id"],
            )?;
        }
    }
    super::commands::active_project_id(store)
}

/// `openBriefedAssist(db, engine, { projectId, pipelineId, brief })`: a new chat whose first
/// message is EO's brief, shown and followed, its first turn nudged promptly (W8 LC-1, for
/// `gallery:openFirstItemChat`).
pub(super) fn open_briefed_assist(
    view: &AssistView,
    project_id: &str,
    pipeline_id: &str,
    brief: &str,
) -> Outcome<Value> {
    let store = view.store();
    let Some(assistant) = architect_agent(store)? else {
        return Ok(
            json!({ "conversation": null, "problem": "There is no enabled system agent to talk to." }),
        );
    };
    store.begin()?;
    let chat = crate::core::roles::briefed_chat::open_briefed_chat(
        store,
        Some(project_id),
        pipeline_id,
        brief,
        Some(&s(&assistant["id"])),
    );
    store.end(chat.is_ok())?;
    let shown = resume_assist_room(store, &s(&chat?["id"]))?;
    if let Some(problem) = shown.get("problem") {
        return Ok(json!({ "conversation": null, "problem": problem }));
    }
    let conversation = &shown["conversation"];
    follow_chat(store, conversation)?;
    // The first turn starts on the next tick, as a person's message does.
    view.supervisor().notify_state_change(Some(true));
    Ok(json!({ "conversation": view.assist_view_of(conversation)?, "problem": null }))
}

/// `openUpdateConflictAssist(db, engine, input, record)`; `items:changed` after, as its handler
/// pushes.
async fn open_update_conflict(
    view: &AssistView,
    conflict_id: &str,
    comment_id: Option<&str>,
) -> Outcome<Value> {
    let opened = opened_update_conflict(view, conflict_id, comment_id).await;
    if opened.is_ok() {
        view.store().push("items:changed", json!({}));
    }
    opened
}

async fn opened_update_conflict(
    view: &AssistView,
    conflict_id: &str,
    comment_id: Option<&str>,
) -> Outcome<Value> {
    let store = view.store();
    let refuse =
        |problem: Value| json!({ "conversation": null, "problem": problem, "projectId": null });
    let assistant = architect_agent(store)?;
    let fallback = super::commands::active_project_id(store)?;
    let answered_by = assistant
        .as_ref()
        .map(|agent| Answerer::Here(s(&agent["id"])));
    let record = crate::core::record::device_record::installed();
    let held_here = store
        .read(|connection| get_update_conflict(connection, conflict_id))?
        .is_some();
    let answer = match record {
        Some(record) if !record.is_the_record() && !held_here && record.linked() => {
            record
                .update_conflict_chat(&json!({
                    "conflictId": conflict_id,
                    "answeredBy": assistant.as_ref().map_or(Value::Null, |agent| json!({ "kind": "here", "agentId": agent["id"] })),
                    "commentId": comment_id,
                    "fallbackProjectId": fallback,
                }))
                .await?
        }
        _ => open_update_conflict_chat(
            store,
            &ChatRequest {
                conflict_id,
                answered_by,
                comment_id,
                fallback_project_id: fallback.as_str().map(str::to_owned),
            },
        )?,
    };
    if answer["ok"] != true {
        return Ok(refuse(answer["problem"].clone()));
    }
    let shown = resume_assist_room(store, &s(&answer["chat"]["id"]))?;
    if let Some(problem) = shown.get("problem") {
        return Ok(refuse(problem.clone()));
    }
    let conversation = &shown["conversation"];
    let project_id = follow_chat(store, conversation)?;
    if answer["firstTurn"] == true {
        view.supervisor().notify_state_change(Some(true));
    }
    Ok(json!({
        "conversation": view.assist_view_of(conversation)?,
        "problem": null,
        "projectId": project_id,
    }))
}
