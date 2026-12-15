//! W8 C9 (rust/W8.md): the record answering a device (`record/serveRecord.ts`, EO-324): what
//! an organisation's server answers every signed-in desktop, and what a solo desktop would answer
//! itself if anything asked it. In practice these are the server's: no renderer invokes one. They
//! are answered on the core's actor so that W9's `eo-server` serves them from here.
//!
//! - [`apply`]: `record:apply`, a device's queued commands drained onto the record.
//! - [`changes`]: `record:changes`, the record's rows since a device's cursors.
//! - here: `record:renew`, `record:release` and `record:spend` (the leases a device holds, and
//!   what its person's projects have spent), `record:messages` (a person's messages since a
//!   cursor, EO-726), `record:attachment` (a file's bytes), `record:sendMessage` (a device's
//!   message about a project the record holds), `record:memoryConsolidations` (a scope's
//!   consolidations, a page at a time) and `record:restoreSkillVersion` (EO-728).
//! - [`adopt`]: `record:adopt`, a project moved here from a device a page at a time (W8 LB-1).
//! - [`items`]: `record:createItem`, `record:changeDependencies` and `record:updateItemType`, what
//!   a device asks about an item or a type it holds as a replica (W8 LB-1).
//!
//! `record:work` is S12's ([`super::record_work`]); `record:updateConflictChat` is LB-3's, here.
//! The record's other channels are the TypeScript's still, each for what it waits on (rust/CORE.md,
//! "Where W8 stands (C9)" and "(LB-1)").
//!
//! Parity: `apps/desktop/src/main/shell/ported.record.test.ts` records `ported-record.json`
//! through the TypeScript backend's handlers, and `apps/shell/tests/ported/record.rs` replays it.

pub mod adopt;
pub mod apply;
pub mod changes;
pub mod items;
pub mod payloads;
pub mod people;
pub mod shape;

use std::rc::Rc;

use base64::Engine as _;
use serde_json::{Value, json};

use super::commands::field;
use super::live::{Doors, LiveSupervisor};
use crate::core::record::local_record::LocalRecord;
use crate::core::repo;
use crate::core::store::sql::{bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, leases, messages};
use crate::core::supervisor::budgets::person_cost_cents_since;
use crate::core::supervisor::seams::{LocalFuture, Pack};
use crate::ported::{ok, refused};

/// The channels answered here.
pub const CHANNELS: [&str; 15] = [
    "record:renew",
    "record:release",
    "record:spend",
    "record:apply",
    "record:changes",
    "record:messages",
    "record:attachment",
    "record:sendMessage",
    "record:memoryConsolidations",
    "record:restoreSkillVersion",
    "record:updateConflictChat",
    "record:adopt",
    "record:createItem",
    "record:changeDependencies",
    "record:updateItemType",
];

/// `ServeRecordContext`: the store, the running supervisor (for where files are kept), the doors
/// and the pack (for a module's entry rule on a move).
#[derive(Clone)]
pub struct Record {
    pub store: Rc<Store>,
    pub supervisor: Rc<dyn LiveSupervisor>,
    pub doors: Rc<dyn Doors>,
    pub pack: Rc<dyn Pack>,
}

/// `handleIpcRequest`'s answer to a handler that threw.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

fn text(payload: &Value, key: &str) -> String {
    field(payload, key).as_str().unwrap_or_default().to_owned()
}

/// `asWire(lease)`.
fn as_wire(lease: &Value) -> Value {
    json!({
        "itemId": field(lease, "itemId"),
        "deviceId": field(lease, "deviceId"),
        "grantedAt": field(lease, "grantedAt"),
        "expiresAt": field(lease, "expiresAt"),
    })
}

/// `serveRenew(context, payload)`: the leases still this device's, extended; with
/// `releaseOthers`, every other lease it held given back first (a device that restarted says what
/// it still runs, and the rest is free at once rather than when its lease runs out).
fn serve_renew(store: &Store, payload: &Value) -> Outcome<Value> {
    let record = LocalRecord::default();
    let device_id = text(payload, "deviceId");
    let item_ids: Vec<String> = field(payload, "itemIds")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect();
    let released = if field(payload, "releaseOthers") == true {
        record.release_leases_of(store, &device_id, &item_ids)?
    } else {
        json!([])
    };
    let held = record.renew_claims(store, &device_id, &item_ids)?;
    Ok(json!({
        "held": held.iter().map(as_wire).collect::<Vec<_>>(),
        "released": released.as_array().into_iter().flatten().map(as_wire).collect::<Vec<_>>(),
    }))
}

/// `serveRelease(context, payload)`: the item's lease given back, where it is this device's.
fn serve_release(store: &Store, payload: &Value) -> Outcome<Value> {
    let standing = leases::lease_for(store, &text(payload, "itemId"))?;
    if standing.is_null() || field(&standing, "deviceId") != field(payload, "deviceId") {
        return Ok(json!({ "released": false }));
    }
    LocalRecord::default().release_lease(store, &standing)?;
    Ok(json!({ "released": true }))
}

/// `serveSpend(context, payload)`: what the projects a person owns have spent since a moment,
/// held to the contract's `z.number().int().nonnegative()`.
fn serve_spend(store: &Store, payload: &Value) -> Outcome<Value> {
    let since = field(payload, "since").as_f64().unwrap_or_default();
    let spent = person_cost_cents_since(store, &text(payload, "personId"), since)?;
    if spent.fract() != 0.0 || spent < 0.0 {
        return Err(Thrown(format!(
            "record:spend answered {spent}, which is not a whole number of cents"
        )));
    }
    Ok(json!({ "spentCents": spent as i64 }))
}

/// `serveMessages(context, payload)` (EO-726): the messages of the device's person changed since
/// the cursor, and every one of theirs still open, so a replica drops what was handled elsewhere.
fn serve_messages(store: &Store, payload: &Value) -> Outcome<Value> {
    let given = field(payload, "cursor");
    let person = store
        .read(|connection| people::person_of_device(connection, &text(payload, "deviceId")))?;
    let Some(person) = person else {
        return Ok(json!({ "messages": [], "cursor": given, "more": false, "open": [] }));
    };
    let person_id = text(&person, "id");
    let limit = field(payload, "limit");
    let changed = messages::list_messages_changed_since(store, &person_id, given, limit)?;
    let listed = changed.as_array().cloned().unwrap_or_default();
    // `messageChangedAt(message)`: when it was handled, or else when it was sent.
    let cursor = listed.last().map_or_else(
        || given.clone(),
        |message| {
            let at = match field(message, "handledAt") {
                Value::Null => field(message, "createdAt"),
                handled => handled,
            };
            json!({ "ts": at, "id": field(message, "id") })
        },
    );
    Ok(json!({
        "messages": listed,
        "cursor": cursor,
        "more": limit.as_f64() == Some(listed.len() as f64),
        "open": messages::list_open_message_ids(store, &person_id)?,
    }))
}

/// `serveSendMessage(context, payload)` (EO-726): a message about a project this record holds,
/// written to the job's owner or else each administrator; the asking device's person is handed
/// back the ones addressed to them. Nothing is sent for a device the record does not know, a
/// project it does not hold, or one still arriving.
fn serve_send_message(store: &Store, payload: &Value) -> Outcome<Value> {
    let refuse = |problem: &str| Ok(json!({ "sent": 0, "mine": [], "problem": problem }));
    let message = field(payload, "message");
    let project_id = field(message, "projectId").as_str().map(str::to_owned);
    let (person, project) = store.read(|connection| {
        let person = people::person_of_device(connection, &text(payload, "deviceId"))?;
        let project = match &project_id {
            None => None,
            Some(project_id) => first(
                connection,
                "SELECT adopting_at FROM projects WHERE projects.id = ?1",
                &[bound(project_id)],
            )?
            .map(|row| js(&row[0])),
        };
        Ok((person, project))
    })?;
    let Some(person) = person else {
        return refuse("this record does not know the device that asked, so it sent nothing.");
    };
    let Some(adopting_at) = project else {
        return refuse("this record does not hold that project, so it sent nothing.");
    };
    if !adopting_at.is_null() {
        return refuse("that project is still arriving on the record, so nothing was sent yet.");
    }
    let sent = messages::send_message_to_admins(store, message, None, None)?;
    let sent = sent.as_array().cloned().unwrap_or_default();
    let mine: Vec<Value> = sent
        .iter()
        .filter(|message| field(message, "recipientId") == field(&person, "id"))
        .cloned()
        .collect();
    Ok(json!({ "sent": sent.len(), "mine": mine, "problem": null }))
}

/// `MAX_RECORD_CONSOLIDATIONS_PAGE` (`packages/core/src/memory.ts`).
const MAX_CONSOLIDATIONS_PAGE: usize = 200;

/// `serveMemoryConsolidations(context, payload)` (EO-545): a scope's consolidations, newest
/// first, a page at a time, and where the next page starts while there is one.
fn serve_memory_consolidations(store: &Store, payload: &Value) -> Outcome<Value> {
    let limit = field(payload, "limit")
        .as_u64()
        .map_or(MAX_CONSOLIDATIONS_PAGE, |limit| limit as usize);
    let mut page = json!({ "limit": limit + 1 });
    if let Some(before) = payload.get("before") {
        page["before"] = before.clone();
    }
    let read = store.read(|connection| {
        repo::consolidations::list_consolidations(connection, field(payload, "scope"), &page)
    })?;
    let more = read.len() > limit;
    let consolidations: Vec<Value> = read.into_iter().take(limit).collect();
    let next = match consolidations.last() {
        Some(last) if more => {
            json!({ "startedAt": field(last, "startedAt"), "id": field(last, "id") })
        }
        _ => Value::Null,
    };
    Ok(json!({ "consolidations": consolidations, "next": next }))
}

/// `RESTORE_SKILL_NOT_AN_ADMIN` (EO-728).
const RESTORE_SKILL_NOT_AN_ADMIN: &str = "Your organisation has published its packs section, so only an administrator can restore one of its skills. Nothing was restored.";

/// `RESTORE_SKILL_VERSION_NOT_HERE` (EO-728).
const RESTORE_SKILL_VERSION_NOT_HERE: &str = "that version was never this skill's on the record — it was written only on your machine — so nothing was restored. Restore a version the record sent instead.";

/// `serveRestoreSkillVersion(context, payload)` (EO-728): one of a skill's versions put back on
/// the record that holds it, by the version's id or, where the device minted the id itself, by
/// what the version held; under a published packs section, only for an administrator's device.
fn serve_restore_skill_version(store: &Store, payload: &Value) -> Outcome<Value> {
    let refuse = |problem: &str| Ok(json!({ "skill": null, "problem": problem }));
    let skill_id = text(payload, "skillId");
    let found = store.read(|connection| {
        let Some(owner) = repo::skills::skill_owner(connection, &skill_id)? else {
            return Ok(None);
        };
        // `heldHere(db, owner.projectId)`.
        let held_here = match field(&owner, "projectId").as_str() {
            None => true,
            Some(project_id) => first(
                connection,
                "SELECT adopting_at FROM projects WHERE projects.id = ?1",
                &[bound(project_id)],
            )?
            .is_some_and(|row| js(&row[0]).is_null()),
        };
        // `publishedSectionRow(db, "packs")`.
        let packs_published = first(
            connection,
            "SELECT section FROM published_sections WHERE published_sections.section = 'packs'",
            &[],
        )?
        .is_some();
        let admin = people::person_of_device(connection, &text(payload, "deviceId"))?
            .is_some_and(|person| field(&person, "isAdmin") == true);
        // `skillVersionOf`, or else `skillVersionWithContent`: the first of the skill's versions
        // holding the same description, body and files.
        let mut version =
            repo::skills::skill_version_of(connection, &skill_id, &text(payload, "versionId"))?;
        let content = field(payload, "content");
        if version.is_none() && !content.is_null() {
            version = repo::skills::list_skill_versions(connection, &skill_id)?
                .into_iter()
                .find(|version| {
                    ["description", "body", "files"]
                        .iter()
                        .all(|key| field(version, key) == field(content, key))
                });
        }
        Ok(Some((owner, held_here, packs_published, admin, version)))
    })?;
    let Some((owner, held_here, packs_published, admin, version)) = found else {
        return refuse(&format!(
            "no skill on this record has the id \"{skill_id}\"."
        ));
    };
    if !held_here {
        return refuse("this record does not hold that skill's project, so nothing was restored.");
    }
    if packs_published && !admin {
        return refuse(RESTORE_SKILL_NOT_AN_ADMIN);
    }
    let Some(version) = version else {
        return refuse(RESTORE_SKILL_VERSION_NOT_HERE);
    };
    let author = match field(payload, "agentId") {
        Value::Null => json!({ "kind": "person" }),
        agent_id => json!({ "kind": "agent", "agentId": agent_id }),
    };
    let result = repo::skills::restore_skill_version(
        store,
        &skill_id,
        &text(&version, "id"),
        &json!(store.now()),
        &author,
    )?;
    if field(&result, "ok") != true {
        return refuse(field(&result, "problem").as_str().unwrap_or_default());
    }
    store.push("config:changed", json!({}));
    store.push("items:changed", json!({}));
    // `skillCopyOf(db, getSkill(db, id) ?? result.skill)`, with the project it is on.
    let copy = store.read(|connection| {
        let mut skill = repo::skills::get_skill(connection, &skill_id)?
            .unwrap_or_else(|| field(&result, "skill").clone());
        let mut versions: Vec<Value> = repo::skills::list_skill_versions(connection, &skill_id)?
            .into_iter()
            .filter(|version| !field(version, "report").is_null())
            .collect();
        versions.reverse();
        skill["versions"] = Value::Array(versions);
        skill["projectId"] = field(&owner, "projectId").clone();
        Ok(skill)
    })?;
    Ok(json!({ "skill": copy, "problem": null }))
}

/// `serveAttachment(context, payload)`: a file's bytes, for a device that has its row and not
/// its bytes. Nothing found where the row, the store or the bytes are missing.
fn serve_attachment(context: &Record, payload: &Value) -> Outcome<Value> {
    let missing = json!({ "found": false, "name": "", "mimeType": "", "dataBase64": "" });
    let record = context.store.read(|connection| {
        repo::attachments::get_attachment(connection, &text(payload, "attachmentId"))
    })?;
    let (Some(record), Some(_)) = (record, context.supervisor.attachments()) else {
        return Ok(missing);
    };
    let Ok(bytes) = std::fs::read(text(&record, "path")) else {
        return Ok(missing);
    };
    Ok(json!({
        "found": true,
        "name": field(&record, "name"),
        "mimeType": field(&record, "mimeType"),
        "dataBase64": base64::engine::general_purpose::STANDARD.encode(bytes),
    }))
}

/// `serveUpdateConflictChat(context, payload)` (EO-533, W8 LB-3): the chat about a held update
/// this record holds, opened once, the first turn handed to the first device that asks; carried
/// as the pull would carry it, with its brief.
fn serve_update_conflict_chat(store: &Store, payload: &Value) -> Outcome<Value> {
    use crate::core::roles::update_conflict_chat::{
        Answerer, ChatRequest, open_update_conflict_chat,
    };
    let conflict_id = text(payload, "conflictId");
    let answer = open_update_conflict_chat(
        store,
        &ChatRequest {
            conflict_id: &conflict_id,
            answered_by: field(payload, "answeringDeviceId")
                .as_str()
                .map(|device| Answerer::Device(device.to_owned())),
            comment_id: field(payload, "commentId").as_str(),
            fallback_project_id: None,
        },
    )?;
    if field(&answer, "ok") != &Value::Bool(true) {
        return Ok(json!({
            "item": null, "brief": null, "started": false, "firstTurn": false, "pipelineId": null,
            "problem": field(&answer, "problem"),
        }));
    }
    let chat = field(&answer, "chat").clone();
    let chat_id = text(&chat, "id");
    let mut thread = crate::core::store::comments::list_comments_for_item(store, &chat_id)?;
    thread.sort_by(|a, b| {
        let at = |comment: &Value| field(comment, "createdAt").as_f64().unwrap_or(0.0);
        at(a)
            .partial_cmp(&at(b))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| text(a, "id").cmp(&text(b, "id")))
    });
    let brief = match thread.first() {
        None => Value::Null,
        Some(first) => changes::record_comment(store, first)?,
    };
    if field(&answer, "started") == &Value::Bool(true) {
        store.push("items:changed", json!({ "itemId": chat_id }));
    }
    let mut item = store.read(|connection| changes::record_item(connection, &chat, &[]))?;
    item["origin"] = Value::Null;
    item["waits"] = Value::Null;
    let pipeline_id = store
        .read(|connection| {
            crate::core::boot::templates::conflicts::get_update_conflict(connection, &conflict_id)
        })?
        .map_or(Value::Null, |(conflict, ..)| json!(conflict.pipeline_id));
    Ok(json!({
        "item": item,
        "brief": brief,
        "started": field(&answer, "started"),
        "firstTurn": field(&answer, "firstTurn"),
        "pipelineId": pipeline_id,
        "problem": null,
    }))
}

/// `channel`'s answer to `payload`, in the envelope; `None` for a channel not held here.
pub fn answer(
    context: &Record,
    channel: &str,
    payload: Option<&Value>,
) -> Option<LocalFuture<Value>> {
    let shape = match channel {
        "record:renew" => payloads::renew(),
        "record:release" => payloads::release(),
        "record:spend" => payloads::spend(),
        "record:apply" => payloads::apply(),
        "record:changes" => payloads::changes(),
        "record:messages" => payloads::messages(),
        "record:attachment" => payloads::attachment(),
        "record:sendMessage" => payloads::send_message(),
        "record:memoryConsolidations" => payloads::memory_consolidations(),
        "record:restoreSkillVersion" => payloads::restore_skill_version(),
        "record:updateConflictChat" => payloads::update_conflict_chat(),
        "record:adopt" => adopt::payload(),
        "record:createItem" => items::create_item_payload(),
        "record:changeDependencies" => items::change_dependencies_payload(),
        "record:updateItemType" => items::update_item_type_payload(),
        _ => return None,
    };
    let channel = channel.to_owned();
    let payload = match shape::checked(&shape, payload) {
        Ok(payload) => payload,
        Err(issues) => return Some(Box::pin(std::future::ready(refused(&channel, issues)))),
    };
    let context = context.clone();
    Some(Box::pin(async move {
        let store = context.store.as_ref();
        let answered = match channel.as_str() {
            "record:renew" => serve_renew(store, &payload),
            "record:release" => serve_release(store, &payload),
            "record:spend" => serve_spend(store, &payload),
            "record:apply" => apply::serve_apply(context.clone(), payload).await,
            "record:changes" => changes::serve_changes(store, &payload),
            "record:messages" => serve_messages(store, &payload),
            "record:sendMessage" => serve_send_message(store, &payload),
            "record:memoryConsolidations" => serve_memory_consolidations(store, &payload),
            "record:restoreSkillVersion" => serve_restore_skill_version(store, &payload),
            "record:updateConflictChat" => serve_update_conflict_chat(store, &payload),
            "record:adopt" => adopt::serve_adopt(context.clone(), payload).await,
            "record:createItem" => items::serve_create_item(&context, &payload).await,
            "record:changeDependencies" => items::serve_change_dependencies(store, &payload),
            "record:updateItemType" => items::serve_update_item_type(store, &payload),
            _ => serve_attachment(&context, &payload),
        };
        match answered {
            Ok(data) => ok(data),
            Err(error) => internal_error(&channel, &error.0),
        }
    }))
}
