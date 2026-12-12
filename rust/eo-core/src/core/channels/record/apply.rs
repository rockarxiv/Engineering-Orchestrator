//! `record:apply` (`record/serveRecord.ts`'s `serveApply` and `applyOne`, EO-324): a device's
//! queue drained here, one command at a time, each judged on the record as it stands now.
//!
//! Every write is one the record's own doors make. A move goes through `transitionItem`, the only
//! writer of `items.step_id` (invariant 1), after the checks a person's own move would meet; a
//! run's lines are appended, never rewritten (invariant 3); what an agent or a person said is a
//! comment on its item (invariant 4); and a command the record does not apply is answered with
//! why, for the device to say on the item (invariant 8).

use std::rc::Rc;

use rusqlite::Connection;
use serde_json::{Value, json};

use super::Record;
use super::people::{SOMEONE_ELSE, holder_of, holder_view, judge_on_group_step, person_of_device};
use crate::core::channels::commands::{field, text};
use crate::core::channels::entry::with_module_entry_checks;
use crate::core::channels::live::Doors;
use crate::core::channels::moves::{
    Plan, item_entry_refusal, plan_version_move, version_move_line,
};
use crate::core::record::gated::{record_lines, run_command};
use crate::core::record::local_record::LocalRecord;
use crate::core::record::replica;
use crate::core::repo;
use crate::core::store::items::get_item;
use crate::core::store::sql::{bind, bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, comments, leases, messages, run_events, runs};

/// `SKILLS_SETTLED_EVENT` (`packages/core/src/schemas/skills.ts`).
const SKILLS_SETTLED_EVENT: &str = "skills_settled";

fn result(command: &Value, applied: bool) -> Value {
    json!({
        "id": field(command, "id"),
        "applied": applied,
        "superseded": null,
        "problem": null,
        "heldBy": null,
        "holder": null,
        "notPermitted": null,
    })
}

fn ok(command: &Value) -> Value {
    result(command, true)
}

fn refused(command: &Value, problem: impl Into<String>) -> Value {
    let mut refused = result(command, false);
    refused["problem"] = json!(problem.into());
    refused
}

fn string(command: &Value, key: &str) -> String {
    field(command, key).as_str().unwrap_or_default().to_owned()
}

fn item_of(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| get_item(connection, id))
}

fn comment_exists(store: &Store, id: &Value) -> Outcome<bool> {
    match id.as_str() {
        Some(id) => Ok(comments::get_comment(store, id)?.is_some()),
        None => Ok(false),
    }
}

/// `isDecision(reason)` (`record/stepAuthority.ts`).
fn is_decision(reason: &Value) -> bool {
    reason
        .as_str()
        .is_some_and(|reason| reason.starts_with("decided "))
}

/// `isStepClearance(reason)`: a move EO makes of an item off a step that is being removed.
fn is_step_clearance(reason: &Value) -> bool {
    reason.as_str().is_some_and(|reason| {
        reason.starts_with("moved off ") && reason.ends_with(" before it is removed")
    })
}

/// `whoMovedIt(db, itemId)`: who a superseded move lost to, by a name its sender would know.
fn who_moved_it(connection: &Connection, item_id: &str) -> rusqlite::Result<String> {
    let latest = repo::transitions::last_mover(connection, item_id)?;
    if latest.is_null() {
        return Ok(SOMEONE_ELSE.to_owned());
    }
    if let Some(actor) = field(&latest, "actor").as_str()
        && actor != "human"
        && let Some(agent) = repo::agents::get_agent(connection, actor)?
    {
        return Ok(text(field(&agent, "name")));
    }
    let Some(device_id) = field(&latest, "deviceId").as_str() else {
        return Ok(SOMEONE_ELSE.to_owned());
    };
    // `getDevice`: the device with its person's name.
    let Some(device) = first(
        connection,
        "SELECT people.name, devices.name FROM devices INNER JOIN people ON people.id = devices.person_id WHERE devices.id = ?1",
        &[bound(device_id)],
    )?
    else {
        return Ok(SOMEONE_ELSE.to_owned());
    };
    let named = |value: &rusqlite::types::Value| match js(value) {
        Value::String(name) if !name.is_empty() => Some(name),
        _ => None,
    };
    Ok(named(&device[0])
        .or_else(|| named(&device[1]))
        .unwrap_or_else(|| SOMEONE_ELSE.to_owned()))
}

fn not_permitted(store: &Store, command: &Value, item: &Value, refusal: Value) -> Outcome<Value> {
    let mut answer = result(command, false);
    answer["holder"] = store.read(|connection| holder_of(connection, field(item, "assigneeId")))?;
    answer["notPermitted"] = refusal;
    Ok(answer)
}

fn refused_holding(store: &Store, command: &Value, item: &Value, problem: &str) -> Outcome<Value> {
    let mut answer = refused(command, problem);
    answer["holder"] = store.read(|connection| holder_of(connection, field(item, "assigneeId")))?;
    Ok(answer)
}

/// What a person may not do on a group-owned human step (EO-368), asked of the device's person.
fn judged(
    store: &Store,
    item: &Value,
    device_id: &str,
    act: &str,
    warned_about: Option<&str>,
) -> Outcome<Option<Value>> {
    store.read(|connection| {
        let person = person_of_device(connection, device_id)?;
        let person_id = person
            .as_ref()
            .and_then(|person| field(person, "id").as_str());
        judge_on_group_step(connection, item, person_id, act, warned_about)
    })
}

/// A move, settled against the item as it stands (`settle` in `applyOne`).
fn settle(
    context: &Record,
    doors: &dyn Doors,
    device_id: &str,
    command: &Value,
    current: &Value,
    judge_entry: bool,
) -> Outcome<Value> {
    let store = context.store.as_ref();
    let item_id = string(command, "itemId");
    let to_step = string(command, "toStepId");
    if store.read(|connection| {
        repo::transitions::has_transition(connection, &string(command, "transitionId"))
    })? {
        return Ok(ok(command));
    }
    if store
        .read(|connection| repo::pipelines::get_step(connection, &to_step))?
        .is_none()
    {
        return Ok(refused(
            command,
            format!("This record has no step \"{to_step}\"."),
        ));
    }
    let from = field(command, "fromStepId");
    if !from.is_null() && field(current, "stepId") != from {
        let mut answer = result(command, false);
        answer["superseded"] = json!({
            "stepId": field(current, "stepId").as_str().unwrap_or_default(),
            "by": store.read(|connection| who_moved_it(connection, &item_id))?,
        });
        return Ok(answer);
    }
    let actor = field(command, "actor");
    let judged_here = actor == "human"
        || (is_decision(field(command, "reason")) && field(current, "trialAt").is_null());
    if judged_here && let Some(refusal) = judged(store, current, device_id, "change", None)? {
        return not_permitted(store, command, current, refusal);
    }
    if judge_entry && let Some(to_pipeline) = field(command, "toPipelineId").as_str() {
        let door = if actor == "human" { "move" } else { "route" };
        if let Some(sentence) =
            item_entry_refusal(store, doors, door, current, to_pipeline, &to_step)?
        {
            let holder =
                store.read(|connection| holder_view(connection, field(current, "assigneeId")))?;
            return not_permitted(
                store,
                command,
                current,
                json!({
                    "why": "entryRules",
                    "groupName": "",
                    "holder": holder,
                    "stepId": field(current, "stepId"),
                    "pipelineId": field(current, "pipelineId"),
                    "sentence": sentence,
                }),
            );
        }
    }
    LocalRecord::default().apply_transition(
        store,
        &json!({
            "id": field(command, "transitionId"),
            "itemId": item_id,
            "toStepId": to_step,
            "toPipelineId": field(command, "toPipelineId"),
            "actor": actor,
            "deviceId": device_id,
            "runId": field(command, "runId"),
            "reason": field(command, "reason"),
            "resultKey": field(command, "resultKey"),
        }),
    )?;
    Ok(ok(command))
}

/// `authorOf(type, id)`.
fn author_of(kind: &Value, id: &Value) -> Value {
    match (kind.as_str(), id.as_str()) {
        (Some("agent"), Some(id)) => json!({ "type": "agent", "agentId": id }),
        (Some(kind @ ("human" | "engine" | "module")), _) => json!({ "type": kind }),
        _ => json!({ "type": "engine" }),
    }
}

/// The comment a mention says answered it, where this record has that comment.
fn answered_by(store: &Store, addressed_by: &Value) -> Outcome<Value> {
    Ok(if comment_exists(store, addressed_by)? {
        addressed_by.clone()
    } else {
        Value::Null
    })
}

fn comment(store: &Store, command: &Value) -> Outcome<Value> {
    if comment_exists(store, field(command, "commentId"))? {
        return Ok(ok(command));
    }
    let sent = field(command, "mentions")
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mentions: Vec<Value> = sent
        .iter()
        .map(|mention| {
            if field(mention, "type") == "agent" {
                json!({ "type": "agent", "agentId": field(mention, "agentId") })
            } else if field(mention, "personId").is_null() {
                json!({ "type": "human" })
            } else {
                json!({ "type": "human", "personId": field(mention, "personId") })
            }
        })
        .collect();
    comments::post_comment(
        store,
        &json!({
            "id": field(command, "commentId"),
            "itemId": field(command, "itemId"),
            "author": author_of(field(command, "authorType"), field(command, "authorId")),
            "body": field(command, "body"),
            "kind": field(command, "kindOfComment"),
            "options": field(command, "options"),
            "runId": field(command, "runId"),
            "parentId": field(command, "parentId"),
            "createdAt": field(command, "createdAt"),
            "mentions": mentions,
            "parseBodyMentions": false,
            "pinned": field(command, "pinned"),
        }),
    )?;
    for mention in &sent {
        if field(mention, "status") == "open" {
            continue;
        }
        let agent = field(mention, "type") == "agent";
        comments::settle_mention(
            store,
            &json!({
                "commentId": field(command, "commentId"),
                "targetType": field(mention, "type"),
                "targetId": if agent { field(mention, "agentId") } else { field(mention, "personId") },
                "status": field(mention, "status"),
                "addressedBy": answered_by(store, field(mention, "addressedBy"))?,
            }),
        )?;
    }
    Ok(ok(command))
}

/// Node's `Buffer.from(text, "base64")`: what decodes, with anything that is not of the alphabet
/// skipped, the URL-safe alphabet read as the standard one, and the padding where it stops.
fn from_base64(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0u8);
    for c in text.chars() {
        let six = match c {
            'A'..='Z' => c as u32 - 'A' as u32,
            'a'..='z' => c as u32 - 'a' as u32 + 26,
            '0'..='9' => c as u32 - '0' as u32 + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            '=' => break,
            _ => continue,
        };
        held = (held << 6) | six;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push(((held >> bits) & 0xff) as u8);
        }
    }
    bytes
}

/// `storeAttachment(context, command)`: the bytes where every other attachment is kept, then the
/// row; an item's own file queued for Jira as one added here would be.
fn store_attachment(context: &Record, command: &Value) -> Outcome<Value> {
    let store = context.store.as_ref();
    let Some(files) = context.supervisor.attachments() else {
        return Ok(refused(command, "No attachment store."));
    };
    let stored = match files.store_imported(
        store,
        &string(command, "name"),
        field(command, "mimeType").as_str(),
        &from_base64(&string(command, "dataBase64")),
    ) {
        Ok(stored) => stored,
        Err(error) => {
            return Ok(refused(
                command,
                format!("This record could not keep that file: Error: {error}"),
            ));
        }
    };
    let mut record = stored;
    record["id"] = field(command, "attachmentId").clone();
    record["itemId"] = field(command, "itemId").clone();
    record["commentId"] = field(command, "commentId").clone();
    store.begin()?;
    let written = (|| -> Outcome<()> {
        replica::insert_attachments(store, &json!([record]))?;
        if field(command, "commentId").is_null() {
            let now = store.now();
            store.write(|connection| {
                comments::queue_attachment_upload(
                    store,
                    connection,
                    now,
                    field(command, "attachmentId"),
                )
            })?;
        }
        Ok(())
    })();
    store.end(written.is_ok())?;
    written?;
    Ok(ok(command))
}

fn attachment(context: &Record, device_id: &str, command: &Value, item: &Value) -> Outcome<Value> {
    let store = context.store.as_ref();
    if context.supervisor.attachments().is_none() {
        return Ok(refused(
            command,
            "This EO server was started without anywhere to keep attachments.",
        ));
    }
    let comment_id = field(command, "commentId");
    if !comment_id.is_null() && !comment_exists(store, comment_id)? {
        return Ok(refused(
            command,
            "This record has no such comment — send the comment before its files.",
        ));
    }
    let id = string(command, "attachmentId");
    let known = store.read(|connection| {
        Ok(
            repo::attachments::get_attachment(connection, &id)?.is_some()
                || replica::attachment_was_removed(connection, &id)?,
        )
    })?;
    if known {
        return Ok(ok(command));
    }
    if comment_id.is_null()
        && let Some(refusal) = judged(store, item, device_id, "change", None)?
    {
        return not_permitted(store, command, item, refusal);
    }
    store_attachment(context, command)
}

fn attachment_removal(
    context: &Record,
    device_id: &str,
    command: &Value,
    item: &Value,
) -> Outcome<Value> {
    let store = context.store.as_ref();
    let id = string(command, "attachmentId");
    let item_id = string(command, "itemId");
    let held = store.read(|connection| repo::attachments::get_attachment(connection, &id))?;
    if let Some(held) = &held {
        if field(held, "itemId") != &json!(item_id) {
            return Ok(refused(
                command,
                "That file belongs to another item, so this record removed nothing.",
            ));
        }
        if !field(held, "commentId").is_null() {
            return Ok(refused(
                command,
                format!(
                    "{} is on a comment, and goes only with that comment.",
                    text(field(held, "name"))
                ),
            ));
        }
    }
    if let Some(refusal) = judged(store, item, device_id, "change", None)? {
        return not_permitted(store, command, item, refusal);
    }
    // `removeItemAttachment(db, id, { announce: false, itemId })`.
    let tell_jira = !store.is_replica(Some(&item_id));
    let now = store.now();
    let new_id = || store.new_id();
    let removed = store.write(|connection| {
        let Some(record) = repo::attachments::get_attachment(connection, &id)? else {
            return Ok(None);
        };
        if !field(&record, "commentId").is_null() || field(&record, "itemId") != &json!(item_id) {
            return Ok(None);
        }
        repo::attachments::remove_item_file(connection, &record, tell_jira, &new_id, now)?;
        Ok(Some(record))
    })?;
    match removed {
        None => {
            replica::note_attachment_removed(store, &json!(id), &json!(item_id), &json!(now))?;
        }
        // `removeManaged(removed)`: the stored bytes of a file EO keeps.
        Some(removed) => {
            if field(&removed, "managed") == true
                && let Some(path) = field(&removed, "path").as_str()
            {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    Ok(ok(command))
}

/// `setItemAssignee`, then EO's line about it (`writeAssignment`, `writeTakeover`).
fn assign(store: &Store, item_id: &str, person_id: &Value, line: Value) -> Outcome<()> {
    let now = store.now();
    store.write(|connection| {
        connection.execute(
            "UPDATE items SET assignee_id = ?1, updated_at = ?2 WHERE items.id = ?3",
            rusqlite::params_from_iter([bind(person_id), bind(&json!(now)), bound(item_id)]),
        )?;
        Ok(())
    })?;
    comments::post_comment(store, &line)?;
    Ok(())
}

fn claim(store: &Store, device_id: &str, command: &Value, item: &Value) -> Outcome<Value> {
    if comment_exists(store, field(command, "commentId"))? {
        return Ok(ok(command));
    }
    let Some(claimant) = store.read(|connection| person_of_device(connection, device_id))? else {
        return refused_holding(
            store,
            command,
            item,
            "This record cannot say whose machine that claim came from, so it cannot say who is claiming.",
        );
    };
    let claimant_id = field(&claimant, "id");
    if let Some(outsider) = store.read(|connection| {
        judge_on_group_step(connection, item, claimant_id.as_str(), "claim", None)
    })? {
        return not_permitted(store, command, item, outsider);
    }
    // `arbitrateClaim(item, claimant.id)`.
    let holder = field(item, "assigneeId");
    if holder == claimant_id {
        return Ok(ok(command));
    }
    if let Some(holder_id) = holder.as_str() {
        let name = store
            .read(|connection| holder_view(connection, holder))?
            .get("name")
            .cloned()
            .unwrap_or_else(|| json!(SOMEONE_ELSE));
        let mut answer = result(command, false);
        answer["heldBy"] = json!({ "personId": holder_id, "name": name });
        return Ok(answer);
    }
    assign(
        store,
        &string(command, "itemId"),
        claimant_id,
        json!({
            "id": field(command, "commentId"),
            "itemId": field(command, "itemId"),
            "author": { "type": "engine" },
            "body": format!("Claimed by {}.", text(field(&claimant, "name"))),
        }),
    )?;
    Ok(ok(command))
}

fn assign_to(store: &Store, device_id: &str, command: &Value, item: &Value) -> Outcome<Value> {
    if comment_exists(store, field(command, "commentId"))? {
        return Ok(ok(command));
    }
    let (person, by) = store.read(|connection| {
        Ok((
            crate::core::channels::identity::people::get_person(
                connection,
                &string(command, "personId"),
            )?,
            person_of_device(connection, device_id)?,
        ))
    })?;
    let Some(person) = person else {
        return refused_holding(
            store,
            command,
            item,
            "This record has no such person to give that item to.",
        );
    };
    let name = text(field(&person, "name"));
    let body = match by {
        Some(by) => format!("Assigned to {name} by {}.", text(field(&by, "name"))),
        None => format!("Assigned to {name}."),
    };
    assign(
        store,
        &string(command, "itemId"),
        field(&person, "id"),
        json!({
            "id": field(command, "commentId"),
            "itemId": field(command, "itemId"),
            "author": { "type": "engine" },
            "body": body,
        }),
    )?;
    Ok(ok(command))
}

fn takeover(store: &Store, device_id: &str, command: &Value, item: &Value) -> Outcome<Value> {
    if comment_exists(store, field(command, "commentId"))? {
        return Ok(ok(command));
    }
    let Some(taker) = store.read(|connection| person_of_device(connection, device_id))? else {
        return refused_holding(
            store,
            command,
            item,
            "This record cannot say whose machine that takeover came from, so it cannot say who is taking the item.",
        );
    };
    let from = string(command, "fromPersonId");
    if let Some(refusal) = store.read(|connection| {
        judge_on_group_step(
            connection,
            item,
            field(&taker, "id").as_str(),
            "takeover",
            Some(&from),
        )
    })? {
        return not_permitted(store, command, item, refusal);
    }
    let (previous, gated) = store.read(|connection| {
        Ok((
            holder_view(connection, field(item, "assigneeId"))?,
            super::people::group_step_of(connection, item)?.is_some(),
        ))
    })?;
    if !gated || previous.is_null() || field(&previous, "id") != &json!(from) {
        return refused_holding(
            store,
            command,
            item,
            "Only an item on a step that waits on a group can be taken over, and only from the person holding it.",
        );
    }
    let line =
        record_lines::takeover_line(text(field(&taker, "name")), text(field(&previous, "name")))
            .map_err(Thrown)?;
    assign(
        store,
        &string(command, "itemId"),
        field(&taker, "id"),
        json!({
            "id": field(command, "commentId"),
            "itemId": field(command, "itemId"),
            "author": { "type": "engine" },
            "body": line,
            "mentions": [{ "type": "human", "personId": field(&previous, "id") }],
            "parseBodyMentions": false,
        }),
    )?;
    Ok(ok(command))
}

fn rebind(store: &Store, device_id: &str, command: &Value, item: &Value) -> Outcome<Value> {
    if comment_exists(store, field(command, "commentId"))? {
        return Ok(ok(command));
    }
    let version = field(command, "version");
    let plan = match plan_version_move(store, item, version)? {
        Plan::Refused { problem, .. } => return Ok(refused(command, problem)),
        Plan::Ok(plan) => plan,
    };
    let item_id = string(command, "itemId");
    let lease = leases::lease_for(store, &item_id)?;
    let leased = field(&lease, "expiresAt")
        .as_f64()
        .is_some_and(|expires| expires > store.now() as f64);
    let live = runs::list_runs_for_item(store, &item_id)?
        .iter()
        .any(|run| matches!(field(run, "status").as_str(), Some("running" | "queued")));
    if leased || live {
        return Ok(refused(
            command,
            format!(
                "An agent is working on {}, so it was not moved to version {}. Try again once the run has finished.",
                text(field(item, "key")),
                text(version)
            ),
        ));
    }
    let by = store
        .read(|connection| person_of_device(connection, device_id))?
        .map(|person| text(field(&person, "name")))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| SOMEONE_ELSE.to_owned());
    // `writeVersionMove`: the binding and EO's line in one transaction, on the transaction's
    // handle, whose buses nobody listens on, so the comment announces nothing.
    let now = store.now();
    store.begin()?;
    let written = store.hold(|| {
        store.write(|connection| {
            connection.execute(
                "UPDATE items SET pipeline_version_id = ?1, updated_at = ?2 WHERE items.id = ?3",
                rusqlite::params![plan.to_id, now, item_id],
            )?;
            Ok(())
        })?;
        comments::post_comment(
            store,
            &json!({
                "id": field(command, "commentId"),
                "itemId": item_id,
                "author": { "type": "engine" },
                "body": version_move_line(&plan, &by, &string(command, "note")),
                "parseBodyMentions": false,
            }),
        )
    });
    store.end(written.is_ok())?;
    written?;
    Ok(ok(command))
}

/// `upsertReportedRun(db, command)`: the run a device reports, made here where it is new, then
/// brought to what the device says of it, stamped with when the record heard.
pub(super) fn upsert_reported_run(store: &Store, command: &Value) -> Outcome<()> {
    let run_id = string(command, "runId");
    if runs::get_run(store, &run_id)?.is_none() {
        runs::create_run(
            store,
            &json!({
                "id": run_id,
                "itemId": field(command, "itemId"),
                "agentId": field(command, "agentId"),
                "action": field(command, "action"),
                "stepId": field(command, "stepId"),
                "status": field(command, "status"),
                "attempt": field(command, "attempt"),
                "initiationId": field(command, "initiationId"),
                "dryRun": field(command, "dryRun"),
            }),
        )?;
    }
    let mut patch = run_command::run_patch_from(command.clone()).map_err(Thrown)?;
    patch["updatedAt"] = json!(store.now());
    runs::update_run(store, &run_id, &patch)?;
    Ok(())
}

/// `mirrorItemWatch(db, command, Date.now())`: where a watch stands on a device, written here at
/// the record's stamp, unless the report is of another stay on the step or an older check.
fn mirror_watch(store: &Store, command: &Value) -> Outcome<()> {
    let item_id = string(command, "itemId");
    let stale = store.read(|connection| {
        let Some(row) = first(
            connection,
            "SELECT step_id FROM items WHERE items.id = ?1",
            &[bound(&item_id)],
        )?
        else {
            return Ok(true);
        };
        let step_id = js(&row[0]);
        let stay =
            repo::watches::watch_stay_of(connection, &json!({ "id": item_id, "stepId": step_id }))?;
        if field(command, "stepId") != &step_id || field(command, "initiationId") != &json!(stay) {
            return Ok(true);
        }
        let existing = repo::watches::watches(
            connection,
            "FROM item_watches WHERE (item_watches.item_id = ?1 AND item_watches.step_id = ?2)",
            &[bound(&item_id), bind(field(command, "stepId"))],
        )?;
        Ok(existing.first().is_some_and(|existing| {
            field(existing, "initiationId") == field(command, "initiationId")
                && field(command, "checks").as_f64() < field(existing, "checks").as_f64()
        }))
    })?;
    if stale {
        return Ok(());
    }
    let mut stamped = command.clone();
    stamped["updatedAt"] = json!(store.now());
    replica::mirror_item_watch(store, &stamped)?;
    Ok(())
}

/// `mirrorReportedSideCall(db, row)`: the one row a device's side call left, once.
fn mirror_side_call(store: &Store, command: &Value, item: &Value) -> Outcome<()> {
    let row = [
        field(command, "sideCallId"),
        field(command, "purpose"),
        field(item, "projectId"),
        field(item, "id"),
        field(command, "runId"),
        field(command, "backend"),
        field(command, "model"),
        field(command, "tokensIn"),
        field(command, "tokensOut"),
        field(command, "costMicrocents"),
        field(command, "startedAt"),
        field(command, "durationMs"),
        field(command, "outcome"),
        field(command, "reason"),
        field(command, "cacheReadTokens"),
        field(command, "cacheWriteTokens"),
        field(command, "forkMode"),
        field(command, "forkFallbackReason"),
    ];
    store.write(|connection| {
        connection.execute(
            "INSERT INTO side_calls (id, purpose, project_id, item_id, run_id, backend, model, tokens_in, tokens_out, cost_microcents, \
             started_at, duration_ms, outcome, reason, cache_read_tokens, cache_write_tokens, fork_mode, fork_fallback_reason) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18) ON CONFLICT (id) DO NOTHING",
            rusqlite::params_from_iter(row.iter().map(|value| bind(value))),
        )?;
        Ok(())
    })
}

/// A message a run's module sent while its desktop was away from the record (EO-729): written
/// once, to the record's administrators, whatever the replays.
fn send_message(store: &Store, command: &Value) -> Outcome<()> {
    let message_id = string(command, "messageId");
    let received = store.read(|connection| {
        Ok(first(
            connection,
            "SELECT message_id FROM queued_message_receipts WHERE queued_message_receipts.message_id = ?1",
            &[bound(&message_id)],
        )?
        .is_some())
    })?;
    if received {
        return Ok(());
    }
    let now = store.now();
    store.begin()?;
    let written = (|| -> Outcome<()> {
        store.write(|connection| {
            connection.execute(
                "INSERT INTO queued_message_receipts (message_id, received_at) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                rusqlite::params![message_id, now],
            )?;
            Ok(())
        })?;
        messages::send_message_to_admins(
            store,
            field(command, "message"),
            Some(&json!(now)),
            Some(&message_id),
        )?;
        Ok(())
    })();
    store.end(written.is_ok())?;
    written
}

/// `applyOne(context, deviceId, command)`.
async fn apply_one(context: &Record, device_id: &str, command: &Value) -> Outcome<Value> {
    let store = context.store.as_ref();
    let kind = field(command, "kind").as_str().unwrap_or_default();
    let item_id = string(command, "itemId");
    let Some(item) = item_of(store, &item_id)? else {
        return Ok(refused(command, "This record no longer has that item."));
    };

    // What a run produced arrives after the run: its comment, its move and its side calls name a
    // row this record must already hold.
    if matches!(kind, "comment" | "transition" | "sideCall")
        && let Some(run_id) = field(command, "runId").as_str()
        && runs::get_run(store, run_id)?.is_none()
    {
        return Ok(refused(
            command,
            "This record has no such run — send the run before what it produced.",
        ));
    }

    match kind {
        "transition" => {
            if is_step_clearance(field(command, "reason")) {
                return settle(
                    context,
                    context.doors.as_ref(),
                    device_id,
                    command,
                    &item,
                    false,
                );
            }
            with_module_entry_checks(
                Rc::clone(&context.store),
                Rc::clone(&context.doors),
                Rc::clone(&context.pack),
                |doors| {
                    let settled = (|| {
                        let Some(current) = item_of(store, &item_id)? else {
                            return Ok(refused(command, "This record no longer has that item."));
                        };
                        settle(context, doors.as_ref(), device_id, command, &current, true)
                    })();
                    std::future::ready(settled)
                },
            )
            .await
        }
        "comment" => comment(store, command),
        "mention" => {
            if !comment_exists(store, field(command, "commentId"))? {
                return Ok(refused(command, "This record has no such comment."));
            }
            comments::settle_mention(
                store,
                &json!({
                    "commentId": field(command, "commentId"),
                    "targetType": field(command, "targetType"),
                    "targetId": field(command, "targetId"),
                    "status": field(command, "status"),
                    "addressedBy": answered_by(store, field(command, "addressedBy"))?,
                }),
            )?;
            Ok(ok(command))
        }
        "pin" => {
            if !comment_exists(store, field(command, "commentId"))? {
                return Ok(refused(command, "This record has no such comment."));
            }
            comments::set_comment_pinned(
                store,
                &string(command, "commentId"),
                field(command, "pinned") == true,
                &json!({}),
            )?;
            Ok(ok(command))
        }
        "attachment" => attachment(context, device_id, command, &item),
        "attachmentRemoval" => attachment_removal(context, device_id, command, &item),
        "claim" => claim(store, device_id, command, &item),
        "assign" => assign_to(store, device_id, command, &item),
        "takeover" => takeover(store, device_id, command, &item),
        "rebind" => rebind(store, device_id, command, &item),
        "run" => {
            upsert_reported_run(store, command)?;
            Ok(ok(command))
        }
        "watch" => {
            mirror_watch(store, command)?;
            Ok(ok(command))
        }
        "sideCall" => {
            mirror_side_call(store, command, &item)?;
            Ok(ok(command))
        }
        "runEvents" => {
            let run_id = string(command, "runId");
            if runs::get_run(store, &run_id)?.is_none() {
                return Ok(refused(
                    command,
                    "This record has no such run — send the run before its events.",
                ));
            }
            run_events::append_synced_run_events(
                store,
                &run_id,
                device_id,
                field(command, "events"),
            )?;
            Ok(ok(command))
        }
        "sendMessage" => {
            send_message(store, command)?;
            Ok(ok(command))
        }
        _ => Ok(refused(
            command,
            "This record does not understand that command.",
        )),
    }
}

/// `heldHere(db, projectId)`: a project this record holds, and not one still arriving.
fn held_here(connection: &Connection, project_id: &str) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        "SELECT adopting_at FROM projects WHERE projects.id = ?1",
        &[bound(project_id)],
    )?
    .is_some_and(|row| js(&row[0]).is_null()))
}

/// `archiveSettledSkills(context, projects)` (EO-720): the pass a run's settled skills set off, on
/// the record that holds the project, under its guardrails as they stand. A pass that fails is
/// reported and the drain goes on.
fn archive_settled_skills(store: &Store, projects: &[String]) {
    for project_id in projects {
        let passed = (|| -> Outcome<Value> {
            let guards = crate::core::store::guards::read_guards(store)?;
            repo::skills::archive_unused_skills(
                store,
                project_id,
                false,
                &json!({
                    "staleAfterRuns": guards["skillStaleAfterRuns"],
                    "archiveAfterRuns": guards["skillArchiveAfterRuns"],
                }),
                &|message: &Value| repo::skills::send_here(store, message),
            )
        })();
        if let Err(error) = passed {
            eprintln!(
                "[eo] the pass archiving unused agent skills of project {project_id} failed: {}",
                error.0
            );
        }
    }
}

/// `serveApply(context, payload)`.
pub async fn serve_apply(context: Record, payload: Value) -> Outcome<Value> {
    let store = context.store.as_ref();
    let device_id = string(&payload, "deviceId");
    let commands = field(&payload, "commands")
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut results = Vec::with_capacity(commands.len());
    let mut settled: Vec<String> = Vec::new();
    for command in &commands {
        let result = apply_one(&context, &device_id, command).await?;
        let skills_settled = field(&result, "applied") == true
            && field(command, "kind") == "runEvents"
            && field(command, "events").as_array().is_some_and(|events| {
                events
                    .iter()
                    .any(|event| field(event, "type") == SKILLS_SETTLED_EVENT)
            });
        if skills_settled {
            let project = store.read(|connection| {
                let Some(item) = get_item(connection, &string(command, "itemId"))? else {
                    return Ok(None);
                };
                match field(&item, "projectId").as_str() {
                    Some(project) if held_here(connection, project)? => {
                        Ok(Some(project.to_owned()))
                    }
                    _ => Ok(None),
                }
            })?;
            if let Some(project) = project
                && !settled.contains(&project)
            {
                settled.push(project);
            }
        }
        results.push(result);
    }
    archive_settled_skills(store, &settled);
    if results.iter().any(|one| field(one, "applied") == true) {
        store.push("items:changed", json!({}));
    }
    Ok(json!({ "results": results }))
}
