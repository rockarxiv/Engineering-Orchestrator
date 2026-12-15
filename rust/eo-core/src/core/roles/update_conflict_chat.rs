//! `roles/updateConflictChat.ts` (EO-533, W8 LB-3): the assistant chat about one held template
//! update, on the tables of whichever installation holds the conflict — a desktop for its own
//! pipelines, the organisation's record for the pipelines it holds.
//!
//! The first ask makes it: a new chat whose first message is EO's brief
//! ([`update_conflict_brief`]), posted by EO and mentioning the assistant, so the mention
//! dispatches the first turn as a person's message would, with the pipeline pinned to it. The chat
//! is recorded on the conflict, and every later ask is answered with that one chat while it
//! exists. On the record the brief asks nobody, and the first turn is handed to the first device
//! to press (`handUpdateConflictTurn`). Nothing here shows the chat: the caller does.

use serde_json::{Value, json};

use super::briefed_chat::open_briefed_chat;
use super::prompts::ASSIST_STEP;
use crate::core::boot::templates::conflicts::{Conflict, get_update_conflict};
use crate::core::boot::templates::origins::template_snapshot;
use crate::core::boot::templates::updates::{conflict_step_names, describe_conflicts_to};
use crate::core::repo::pipelines::get_pipeline;
use crate::core::store::sql::{bound, first};
use crate::core::store::{Outcome, Store, items};

/// `UPDATE_CONFLICT_NOT_HELD`.
pub const UPDATE_CONFLICT_NOT_HELD: &str = "That template update is not held here any more.";

/// Who answers the brief (`ConflictChatAnswerer`): this installation's assistant, by id; a
/// device, which asks its own once it is handed the turn (on the record); or nobody.
#[derive(Debug, Clone)]
pub enum Answerer {
    Here(String),
    Device(String),
}

/// `UpdateConflictChatRequest`.
pub struct ChatRequest<'a> {
    pub conflict_id: &'a str,
    pub answered_by: Option<Answerer>,
    pub comment_id: Option<&'a str>,
    pub fallback_project_id: Option<String>,
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

/// `updateConflictBrief(db, conflict)`: what EO tells the assistant about a held update.
pub fn update_conflict_brief(store: &Store, conflict: &Conflict) -> Outcome<String> {
    let pipeline = store.read(|connection| get_pipeline(connection, &conflict.pipeline_id))?;
    let name = pipeline.as_ref().map_or_else(
        || conflict.pipeline_id.clone(),
        |pipeline| text_of(&pipeline["name"]),
    );
    let snapshot = store.read(|connection| template_snapshot(connection, &conflict.template_id))?;
    let title = snapshot
        .as_ref()
        .map(|document| &document["template"]["title"])
        .filter(|title| !title.is_null())
        .map_or_else(|| conflict.template_slug.clone(), text_of);
    let mut lines = vec![
        format!("Resolve the held template update to the pipeline \"{name}\"."),
        String::new(),
        format!("- Pipeline: {name} (id: {})", conflict.pipeline_id),
        format!(
            "- Template: {title} ({}), from version {} (the pipeline's base) to version {}",
            conflict.template_slug, conflict.from_version, conflict.to_version
        ),
    ];
    lines.push(String::new());
    lines.push("Release notes:".into());
    if conflict.notes.is_empty() {
        lines.push("- (none)".into());
    } else {
        lines.extend(conflict.notes.split('\n').map(|line| format!("- {line}")));
    }
    if !conflict.conflicts.is_empty() {
        let names = conflict_step_names(store, conflict)?;
        lines.push(String::new());
        lines.push(
            "Conflicting keys — the person and the template both changed each, differently:".into(),
        );
        lines.extend(
            describe_conflicts_to(store, &conflict.conflicts, &names, true)
                .into_iter()
                .map(|line| format!("- {line}")),
        );
    }
    if !conflict.problems.is_empty() {
        lines.push(String::new());
        lines.push("The automatic merge would not be valid:".into());
        lines.extend(
            conflict
                .problems
                .iter()
                .map(|problem| format!("- {problem}")),
        );
    }
    lines.push(String::new());
    lines.push(format!(
        "Read the details with the pipeline_update_conflict tool for pipeline id {}: the base, the person's current pipeline and the new template version, \
         every changed key with its three values, and the person's own edits since the base. \
         Then propose up to three alternative drafts of this pipeline on the ordinary draft card, the one you recommend first, \
         each saying in one line what it keeps from the person's version and from the template's. \
         Never apply anything: nothing changes until the person publishes a draft or keeps their own pipeline.",
        conflict.pipeline_id
    ));
    Ok(lines.join("\n"))
}

/// `handUpdateConflictTurn(db, id, deviceId)`: the first turn handed to the first device to ask,
/// and kept by it; whether this device holds it.
fn hand_update_conflict_turn(store: &Store, id: &str, device_id: &str) -> Outcome<bool> {
    store.write(|connection| {
        connection.execute(
            "UPDATE pipeline_update_conflicts SET chat_turn_device_id = ?1 WHERE (pipeline_update_conflicts.id = ?2 \
             AND pipeline_update_conflicts.chat_turn_device_id IS NULL)",
            rusqlite::params![device_id, id],
        )?;
        Ok(())
    })?;
    let held = store.read(|connection| {
        first(
            connection,
            "SELECT chat_turn_device_id FROM pipeline_update_conflicts WHERE pipeline_update_conflicts.id = ?1",
            &[bound(id)],
        )
    })?;
    Ok(held.is_some_and(
        |row| matches!(&row[0], rusqlite::types::Value::Text(held) if held == device_id),
    ))
}

/// The project of the notice pressed: the message's, or the thread's a comment is on.
fn notice_project(store: &Store, notice_id: Option<&str>) -> Outcome<Option<String>> {
    let Some(notice_id) = notice_id else {
        return Ok(None);
    };
    let message = store.read(|connection| {
        first(
            connection,
            "SELECT project_id FROM messages WHERE messages.id = ?1",
            &[bound(notice_id)],
        )
    })?;
    if let Some(row) = message {
        return Ok(match &row[0] {
            rusqlite::types::Value::Text(project) => Some(project.clone()),
            _ => None,
        });
    }
    let comment = store.read(|connection| {
        first(
            connection,
            "SELECT item_id FROM comments WHERE comments.id = ?1",
            &[bound(notice_id)],
        )
    })?;
    let Some(rusqlite::types::Value::Text(item_id)) = comment.map(|row| row[0].clone()) else {
        return Ok(None);
    };
    let item = store.read(|connection| items::get_item(connection, &item_id))?;
    Ok(item.and_then(|item| item["projectId"].as_str().map(str::to_owned)))
}

/// `chatProjectFor(db, pipelineId, request)`: the pipeline's project, else the pressed notice's,
/// else the fallback.
fn chat_project_for(
    store: &Store,
    pipeline: &Value,
    request: &ChatRequest<'_>,
) -> Outcome<Option<String>> {
    if let Some(owner) = pipeline["projectId"].as_str() {
        return Ok(Some(owner.to_owned()));
    }
    Ok(notice_project(store, request.comment_id)?.or_else(|| request.fallback_project_id.clone()))
}

/// `openUpdateConflictChat(db, request)`: `{ ok, chat, started, firstTurn }`, or
/// `{ ok: false, problem }`.
pub fn open_update_conflict_chat(store: &Store, request: &ChatRequest<'_>) -> Outcome<Value> {
    let refuse = |problem: &str| Ok(json!({ "ok": false, "problem": problem }));
    let Some((conflict, chat_id, resolved_at, _)) =
        store.read(|connection| get_update_conflict(connection, request.conflict_id))?
    else {
        return refuse(UPDATE_CONFLICT_NOT_HELD);
    };
    let handed = || -> Outcome<bool> {
        match &request.answered_by {
            Some(Answerer::Device(device_id)) => {
                hand_update_conflict_turn(store, &conflict.id, device_id)
            }
            _ => Ok(false),
        }
    };
    let existing = match chat_id.as_str() {
        None => None,
        Some(chat_id) => store.read(|connection| items::get_item(connection, chat_id))?,
    };
    if let Some(existing) = existing.filter(|existing| existing["stepId"] == ASSIST_STEP) {
        return Ok(
            json!({ "ok": true, "chat": existing, "started": false, "firstTurn": handed()? }),
        );
    }
    if !resolved_at.is_null() {
        return refuse("That template update has already been resolved.");
    }
    let Some(answered_by) = &request.answered_by else {
        return refuse("There is no enabled system agent to talk to.");
    };
    let Some(pipeline) =
        store.read(|connection| get_pipeline(connection, &conflict.pipeline_id))?
    else {
        return refuse("That pipeline no longer exists.");
    };
    store.begin()?;
    let made = (|| -> Outcome<Value> {
        let project = chat_project_for(store, &pipeline, request)?;
        let brief = update_conflict_brief(store, &conflict)?;
        let asking = match answered_by {
            Answerer::Here(agent_id) => Some(agent_id.as_str()),
            Answerer::Device(_) => None,
        };
        let started = open_briefed_chat(
            store,
            project.as_deref(),
            &conflict.pipeline_id,
            &brief,
            asking,
        )?;
        let started_id = text_of(&started["id"]);
        store.write(|connection| {
            connection.execute(
                "UPDATE pipeline_update_conflicts SET chat_id = ?1, chat_turn_device_id = NULL \
                 WHERE pipeline_update_conflicts.id = ?2",
                rusqlite::params![started_id, conflict.id],
            )?;
            Ok(())
        })?;
        Ok(started)
    })();
    store.end(made.is_ok())?;
    let chat = made?;
    let first_turn = matches!(answered_by, Answerer::Here(_)) || handed()?;
    Ok(json!({ "ok": true, "chat": chat, "started": true, "firstTurn": first_turn }))
}
