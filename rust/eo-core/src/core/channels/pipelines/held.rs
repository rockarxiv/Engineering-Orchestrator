//! A pipeline's held template update and its template origin (EO-534, EO-536), on whichever
//! installation holds them (W8 LA-2): `gallery/templateStatus.ts`' `describeTemplateStatus` and
//! `gallery/updateConflictDetail.ts`' `describeUpdateConflict`, `keepOwnVersion`,
//! `resolveUpdateConflictHere`, `resolveHeldUpdate` and `templateStepIdsProblem`.
//!
//! What the TypeScript's `LocalRecord` answers for `ItemRecord.updateConflict`,
//! `.templateStatus` and `.resolveUpdateConflict`, and what the record answers a device with
//! (`record:updateConflict`, `record:templateStatus`, `record:resolveUpdateConflict`). Which record
//! holds a pipeline's update (`recordHoldingUpdateOf`) is the channel's to decide ([`super::mod`]'s
//! `answer_held`): a pipeline the organisation's record holds is asked of it while there is one to
//! ask.
//!
//! The comparison is B2's (`boot/templates/updates.rs`' `compare_with_template`), so what the
//! assistant reads and what a start-up pass held are the same three graphs.

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::core::boot::templates::conflicts::{
    Conflict, open_update_conflict, resolve_update_conflict,
};
use crate::core::boot::templates::graph::bind_resting_items_to_current_version;
use crate::core::boot::templates::history::{TemplateHistory, TemplateVersion};
use crate::core::boot::templates::origins::{
    PipelineOrigin, get_pipeline_origin, record_pipeline_origin, template_board_holders,
    template_snapshot,
};
use crate::core::boot::templates::updates::{
    Comparison, compare_with_template, conflict_step_names, describe_conflicts_to, field_words,
    held_by_the_record, point_routes_waiting_on,
};
use crate::core::repo::pipelines::{get_pipeline, get_step, list_steps_for_pipeline};
use crate::core::store::sql::{all, bound, first, js, json_column, text};
use crate::core::store::{Outcome, Store, Thrown};

/// `UPDATE_CONFLICT_ON_THE_RECORD`.
pub const UPDATE_CONFLICT_ON_THE_RECORD: &str = "This pipeline is held by your organisation's record, and its template updates are compared there, not on this desktop — and this desktop is not signed in to it, so its update cannot be read or resolved from here.";

/// `TEMPLATE_UPDATE_RECENT_MS`: three days.
const TEMPLATE_UPDATE_RECENT_MS: i64 = 3 * 24 * 60 * 60 * 1000;

/// `RESOLVE_UPDATE_NOT_AN_ADMIN`.
pub const RESOLVE_UPDATE_NOT_AN_ADMIN: &str = "Only an administrator of your organisation can resolve a template update to a pipeline it holds. Nothing was changed.";

/// `NO_TEMPLATE_STATUS`, with `problem`.
pub fn no_template_status(problem: Value) -> Value {
    json!({ "origin": null, "updated": null, "waiting": null, "problem": problem })
}

fn name_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

fn steps_of(value: &Value) -> &[Value] {
    value["steps"].as_array().map_or(&[], Vec::as_slice)
}

fn routes_of(value: &Value) -> &[Value] {
    value["routes"].as_array().map_or(&[], Vec::as_slice)
}

/// `updateHeldElsewhere(db, pipelineId, place)`: on a desktop, a pipeline its organisation's
/// record holds now.
pub fn update_held_elsewhere(
    store: &Store,
    pipeline_id: &str,
    on_the_record: bool,
) -> Outcome<bool> {
    Ok(!on_the_record && held_by_the_record(store, pipeline_id)?)
}

/// Whether a pipeline's update is the organisation's record's to answer (`heldByTheRecord`).
pub fn held_by_record(store: &Store, pipeline_id: &str) -> Outcome<bool> {
    held_by_the_record(store, pipeline_id)
}

fn pipeline(store: &Store, pipeline_id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| get_pipeline(connection, pipeline_id))
}

/// `noUpdateConflict(db, pipelineId, place)`.
fn no_update_conflict(store: &Store, pipeline_id: &str, on_the_record: bool) -> Outcome<String> {
    if update_held_elsewhere(store, pipeline_id, on_the_record)? {
        return Ok(UPDATE_CONFLICT_ON_THE_RECORD.to_owned());
    }
    Ok(match pipeline(store, pipeline_id)? {
        None => format!("There is no pipeline with the ID \"{pipeline_id}\"."),
        Some(pipeline) => format!(
            "\"{}\" has no held template update: nothing is waiting to be resolved.",
            name_of(&pipeline["name"])
        ),
    })
}

fn open_conflict(store: &Store, pipeline_id: &str) -> Outcome<Option<Conflict>> {
    store.read(|connection| open_update_conflict(connection, pipeline_id))
}

/// The conflict's `chat_id` column, which B2's reading of a conflict leaves out.
fn chat_of(store: &Store, conflict_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT chat_id FROM pipeline_update_conflicts WHERE pipeline_update_conflicts.id = ?1",
            &[bound(conflict_id)],
        )?
        .map_or(Value::Null, |row| js(&row[0])))
    })
}

fn origin_of(store: &Store, pipeline_id: &str) -> Outcome<Option<PipelineOrigin>> {
    store.read(|connection| get_pipeline_origin(connection, pipeline_id))
}

/// `origin.baseMovedAt`: the column `getPipelineOrigin` reads beside the base.
fn base_moved_at(connection: &Connection, pipeline_id: &str) -> rusqlite::Result<Option<f64>> {
    Ok(first(
        connection,
        "SELECT template_base_moved_at FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?
    .and_then(|row| js(&row[0]).as_f64()))
}

// ── The template status ─────────────────────────────────────────────

/// `describeTemplateStatus(db, pipelineId, history, place)`: where a pipeline came from, and
/// whether its template has news for it. Writes nothing.
pub fn describe_template_status(
    store: &Store,
    pipeline_id: &str,
    history: &TemplateHistory,
    on_the_record: bool,
) -> Outcome<Value> {
    if update_held_elsewhere(store, pipeline_id, on_the_record)? {
        return Ok(no_template_status(json!(UPDATE_CONFLICT_ON_THE_RECORD)));
    }
    let Some(origin) = origin_of(store, pipeline_id)? else {
        return Ok(no_template_status(Value::Null));
    };
    let now = store.now();
    Ok(json!({
        "origin": { "slug": origin.slug, "title": title_of(&origin, history), "version": origin.version },
        "updated": recent_update(store, &origin, history, now)?,
        "waiting": held_update(store, pipeline_id)?,
        "problem": null,
    }))
}

fn shipped<'h>(
    history: &'h TemplateHistory,
    slug: &str,
    version: &str,
) -> Option<&'h TemplateVersion> {
    history
        .get(slug)?
        .iter()
        .find(|shipped| shipped.version == version)
}

/// `titleOf(origin, history)`.
fn title_of(origin: &PipelineOrigin, history: &TemplateHistory) -> Value {
    if let Some(title) = shipped(history, &origin.slug, &origin.version)
        .and_then(|version| version.document["template"]["title"].as_str())
    {
        return json!(title);
    }
    match origin.base["template"]["title"].as_str() {
        Some(title) => json!(title),
        None => json!(origin.slug),
    }
}

/// `recentUpdate(db, origin, history, now)`.
fn recent_update(
    store: &Store,
    origin: &PipelineOrigin,
    history: &TemplateHistory,
    now: i64,
) -> Outcome<Value> {
    let applied = store.read(|connection| {
        Ok(first(
            connection,
            "SELECT template_applied FROM pipelines WHERE pipelines.id = ?1",
            &[bound(&origin.pipeline_id)],
        )?
        .map(|row| json_column(&row[0], "pipelines.template_applied"))
        .transpose()?
        .unwrap_or(Value::Null))
    })?;
    // `getAppliedTemplateUpdate`: a record of the three, or none.
    let (Some(version), Some(pipeline_version), Some(at)) = (
        applied.get("version").and_then(Value::as_str),
        applied
            .get("pipelineVersion")
            .filter(|value| value.is_number()),
        applied.get("at").and_then(Value::as_f64),
    ) else {
        return Ok(Value::Null);
    };
    if version != origin.version || now as f64 - at > TEMPLATE_UPDATE_RECENT_MS as f64 {
        return Ok(Value::Null);
    }
    let notes =
        shipped(history, &origin.slug, version).map_or("", |shipped| shipped.notes.as_str());
    Ok(json!({
        "version": version,
        "pipelineVersion": pipeline_version,
        "at": applied["at"],
        "notes": notes,
    }))
}

/// `heldUpdate(db, pipelineId)`: the open conflict, and where pressing it goes.
fn held_update(store: &Store, pipeline_id: &str) -> Outcome<Value> {
    let Some(conflict) = open_conflict(store, pipeline_id)? else {
        return Ok(Value::Null);
    };
    let chat_id = chat_of(store, &conflict.id)?;
    let chat = match chat_id.as_str() {
        Some(chat_id) => {
            store.read(|connection| crate::core::store::items::get_item(connection, chat_id))?
        }
        None => None,
    };
    let mut notice = Value::Null;
    for id in &conflict.notice_ids {
        if let Some(comment) = crate::core::store::comments::get_comment(store, id)? {
            notice = json!({ "itemId": comment["itemId"], "commentId": comment["id"] });
            break;
        }
    }
    let chat_id = match chat {
        Some(chat) if chat["stepId"] == crate::core::channels::conversations::ASSIST_STEP => {
            chat["id"].clone()
        }
        _ => Value::Null,
    };
    Ok(json!({
        "conflictId": conflict.id,
        "fromVersion": conflict.from_version,
        "toVersion": conflict.to_version,
        "conflicts": conflict.conflicts.len(),
        "problems": conflict.problems.len(),
        "chatId": chat_id,
        "notice": notice,
    }))
}

// ── The update, read whole ──────────────────────────────────────────

/// `heldTemplate(db, conflict)`: the held template version, or none where its snapshot is gone.
fn held_template(store: &Store, conflict: &Conflict) -> Outcome<Option<TemplateVersion>> {
    let Some(document) =
        store.read(|connection| template_snapshot(connection, &conflict.template_id))?
    else {
        return Ok(None);
    };
    if document["template"].is_null() {
        return Ok(None);
    }
    Ok(Some(TemplateVersion {
        slug: conflict.template_slug.clone(),
        version: conflict.to_version.clone(),
        notes: conflict.notes.clone(),
        document,
    }))
}

/// `describeUpdateConflict(db, pipelineId, place)`: a held update read whole for the assistant,
/// compared again (the pipeline may have been edited since it was held). Writes nothing but the
/// comparison's own reading.
pub fn describe_update_conflict(
    store: &Store,
    pipeline_id: &str,
    on_the_record: bool,
) -> Outcome<Value> {
    if update_held_elsewhere(store, pipeline_id, on_the_record)? {
        return Ok(
            json!({ "conflict": null, "problem": UPDATE_CONFLICT_ON_THE_RECORD, "authoritative": false }),
        );
    }
    let Some(conflict) = open_conflict(store, pipeline_id)? else {
        let problem = no_update_conflict(store, pipeline_id, on_the_record)?;
        return Ok(json!({ "conflict": null, "problem": problem, "authoritative": true }));
    };
    let read = held_template(store, &conflict)?;
    let origin = origin_of(store, pipeline_id)?;
    let (Some(read), Some(origin)) = (read, origin) else {
        return Ok(json!({
            "conflict": null,
            "problem": format!("The template version this update holds, or the base it was compared with, can no longer be read for pipeline \"{pipeline_id}\"."),
            "authoritative": true,
        }));
    };
    let Some((compared, _)) = compare_with_template(store, pipeline_id, &read, None)? else {
        return Ok(json!({
            "conflict": null,
            "problem": format!("Pipeline \"{pipeline_id}\" no longer records the template it came from."),
            "authoritative": true,
        }));
    };
    let local = |id: &str| origin.local(id).unwrap_or(id).to_owned();
    let names = conflict_step_names(store, &conflict)?;
    let mut ordered: Vec<&Value> = compared.merge["comparison"]["changes"]
        .as_array()
        .map(|changes| changes.iter().collect())
        .unwrap_or_default();
    ordered.sort_by_key(|change| change["outcome"] != "conflict");
    let current_ids: Vec<&Value> = steps_of(&compared.current)
        .iter()
        .map(|step| &step["id"])
        .collect();
    let mut taken = Vec::new();
    for step in steps_of(&compared.next) {
        if current_ids.contains(&&step["id"]) {
            continue;
        }
        let id = step["id"].as_str().unwrap_or_default();
        if store
            .read(|connection| get_step(connection, id))?
            .is_some_and(|holder| holder["pipelineId"] != pipeline_id)
        {
            taken.push(step["id"].clone());
        }
    }
    let held = pipeline(store, pipeline_id)?;
    let entry = |board: &Value| match board["pipeline"]["entryStepId"].as_str() {
        Some(id) => json!(local(id)),
        None => Value::Null,
    };
    let mut changes = Vec::new();
    for change in ordered {
        changes.push(key_change_view(store, change, &names));
    }
    Ok(json!({
        "conflict": {
            "conflictId": conflict.id,
            "pipelineId": pipeline_id,
            "pipelineName": held.as_ref().map_or_else(|| json!(pipeline_id), |held| held["name"].clone()),
            "templateSlug": conflict.template_slug,
            "templateTitle": compared.next_board["template"]["title"],
            "fromVersion": conflict.from_version,
            "toVersion": conflict.to_version,
            "releaseNotes": conflict.notes,
            "base": graph_view(&compared.base, entry(&compared.base_board))?,
            "current": graph_view(&compared.current, held.as_ref().map_or(Value::Null, |held| held["entryStepId"].clone()))?,
            "template": graph_view(&compared.next, entry(&compared.next_board))?,
            "changes": changes,
            "problems": conflict.problems,
            "takenStepIds": taken,
            "linkedSteps": linked_steps(store, pipeline_id, &compared, held.as_ref())?,
            "chatId": chat_of(store, &conflict.id)?,
            "edits": edits_since_base(store, pipeline_id, &conflict)?,
        },
        "problem": null,
        "authoritative": true,
    }))
}

/// `graphView(graph, entryStepId)`: each step as `PipelineStepViewSchema` parses it with its
/// `ownerRole` where it is an agent step, each route as `StepRouteViewSchema` does.
fn graph_view(graph: &Value, entry_step_id: Value) -> Outcome<Value> {
    let unreadable =
        || Thrown("a step or route of the comparison fails its view's schema".to_owned());
    let mut steps = Vec::new();
    for step in steps_of(graph) {
        let mut view = crate::core::jobs::versions::snapshot_step(step).ok_or_else(unreadable)?;
        for extra in ["offBoard", "ownerPersonId", "ownerGroupId"] {
            view.shift_remove(extra);
        }
        if step["type"] == "agent" {
            if let Some(role) = step.get("ownerRole") {
                view.insert("ownerRole".into(), role.clone());
            }
        } else {
            view.insert("ownerRole".into(), Value::Null);
        }
        steps.push(Value::Object(view));
    }
    let mut routes = Vec::new();
    for route in routes_of(graph) {
        routes.push(Value::Object(
            crate::core::jobs::versions::snapshot_route(route).ok_or_else(unreadable)?,
        ));
    }
    Ok(json!({ "steps": steps, "routes": routes, "entryStepId": entry_step_id }))
}

/// `keyChangeView(change, stepName)`.
fn key_change_view(
    store: &Store,
    change: &Value,
    names: &crate::core::boot::templates::updates::Names,
) -> Value {
    let key = &change["key"];
    let name = |field: &str| names.name(store, key[field].as_str().unwrap_or_default());
    let changed_by = match change["outcome"].as_str() {
        Some("template") => "only the template",
        Some("person") => "only the person",
        _ => "the person and the template both, to the same value,",
    };
    // `presence(change)`: strict `=== null` on each side, as the TypeScript reads them.
    let presence = || {
        let after = if change["outcome"] == "template" {
            change.get("template")
        } else {
            change.get("current")
        };
        if change.get("base") == Some(&Value::Null) {
            "added it"
        } else if after == Some(&Value::Null) {
            "removed it"
        } else {
            "changed it"
        }
    };
    let description = if change["outcome"] == "conflict" {
        describe_conflicts_to(store, std::slice::from_ref(change), names, true)
            .into_iter()
            .next()
            .unwrap_or_default()
    } else {
        match key["kind"].as_str() {
            Some("step") => format!(
                "The **{}** step: {changed_by} {}.",
                name("stepId"),
                presence()
            ),
            Some("setting") => format!(
                "**{}**'s {}: {changed_by} changed it.",
                name("stepId"),
                field_words(key["field"].as_str().unwrap_or_default())
            ),
            _ => format!(
                "**{}**'s '{}' route: {changed_by} {}.",
                name("fromStepId"),
                name_of(&key["resultKey"]),
                presence()
            ),
        }
    };
    let side = |key: &str| change.get(key).cloned().unwrap_or(Value::Null);
    json!({
        "key": key,
        "changedBy": change["outcome"],
        "base": side("base"),
        "current": side("current"),
        "template": side("template"),
        "description": description,
    })
}

/// `linkedSteps(db, pipelineId, compared)` (EO-762): the steps of the template's other boards
/// the held version routes into, as this installation holds them.
fn linked_steps(
    store: &Store,
    pipeline_id: &str,
    compared: &Comparison,
    held: Option<&Value>,
) -> Outcome<Value> {
    let own: Vec<&Value> = steps_of(&compared.next_board)
        .iter()
        .map(|step| &step["id"])
        .collect();
    let every =
        core_schemas_pipelineexport_rs::port::document_steps(compared.template.document.clone())
            .map_err(Thrown)?;
    let others: Vec<&Value> = every
        .as_array()
        .map(|steps| {
            steps
                .iter()
                .filter(|step| !own.contains(&&step["id"]))
                .collect()
        })
        .unwrap_or_default();
    let targets: Vec<&Value> = routes_of(&compared.next)
        .iter()
        .map(|route| &route["target"])
        .collect();
    let project_id = held.map_or(Value::Null, |held| held["projectId"].clone());
    let holders: Vec<_> = store
        .read(|connection| template_board_holders(connection, &compared.origin.slug, &project_id))?
        .into_iter()
        .filter(|holder| holder.pipeline_id != pipeline_id)
        .collect();
    let mut linked: Vec<Value> = Vec::new();
    for step in others {
        let template_step_id = step["id"].as_str().unwrap_or_default();
        for holder in &holders {
            let Some(id) = holder
                .step_ids
                .get(template_step_id)
                .and_then(Value::as_str)
            else {
                continue;
            };
            if !targets.iter().any(|target| target.as_str() == Some(id))
                || linked.iter().any(|entry| entry["id"] == id)
            {
                continue;
            }
            let Some(found) = store.read(|connection| get_step(connection, id))? else {
                continue;
            };
            if found["pipelineId"] != holder.pipeline_id.as_str() {
                continue;
            }
            let holder_id = found["pipelineId"].as_str().unwrap_or_default().to_owned();
            let pipeline_name = pipeline(store, &holder_id)?
                .map_or_else(|| json!(holder_id), |pipeline| pipeline["name"].clone());
            linked.push(json!({
                "id": id,
                "name": found["name"],
                "templateStepId": step["id"],
                "pipelineId": found["pipelineId"],
                "pipelineName": pipeline_name,
            }));
        }
    }
    Ok(Value::Array(linked))
}

/// One `pipeline_versions` row as the edit history reads it.
struct VersionRow {
    id: String,
    number: f64,
    number_value: Value,
    created_at: f64,
    created_at_value: Value,
    created_by: Value,
}

fn versions_of(connection: &Connection, pipeline_id: &str) -> rusqlite::Result<Vec<VersionRow>> {
    Ok(all(
        connection,
        "SELECT id, number, created_at, created_by FROM pipeline_versions WHERE pipeline_versions.pipeline_id = ?1 \
         ORDER BY pipeline_versions.number ASC",
        &[bound(pipeline_id)],
    )?
    .iter()
    .map(|row| VersionRow {
        id: text(&row[0]).unwrap_or_default(),
        number: js(&row[1]).as_f64().unwrap_or(0.0),
        number_value: js(&row[1]),
        created_at: js(&row[2]).as_f64().unwrap_or(0.0),
        created_at_value: js(&row[2]),
        created_by: js(&row[3]),
    })
    .collect())
}

/// `editsSinceBase(db, pipelineId, conflict)`: the versions the person filed since the base
/// last moved, oldest first, each with what it changed from the one before.
pub fn edits_since_base(store: &Store, pipeline_id: &str, conflict: &Conflict) -> Outcome<Value> {
    store.read(|connection| {
        let versions = versions_of(connection, pipeline_id)?;
        let (since_at, after_number) = base_moved_since(connection, pipeline_id, conflict, &versions)?;
        let mut edits = Vec::new();
        for (index, version) in versions.iter().enumerate() {
            if version.created_at <= since_at || version.number <= after_number {
                continue;
            }
            if version
                .created_by
                .as_str()
                .is_some_and(|author| author.starts_with("template:"))
            {
                continue;
            }
            let previous = index.checked_sub(1).and_then(|previous| versions.get(previous));
            let before = match previous {
                Some(previous) => crate::core::repo::versions::version_snapshot(connection, &previous.id)?,
                None => None,
            };
            let after = crate::core::repo::versions::version_snapshot(connection, &version.id)?;
            let author_name = match &version.created_by {
                Value::String(author) => {
                    crate::ported::pipelines::step_views::version_author_name(connection, author)
                        .map_err(crate::core::store::refuse)?
                }
                _ => Value::Null,
            };
            edits.push(json!({
                "version": version.number_value,
                "previousVersion": previous.map_or(Value::Null, |previous| previous.number_value.clone()),
                "createdAt": version.created_at_value,
                "createdBy": version.created_by,
                "createdByName": author_name,
                "changes": match (before, after) {
                    (Some(before), Some(after)) => snapshot_changes(&before, &after),
                    _ => Vec::new(),
                },
            }));
        }
        Ok(Value::Array(edits))
    })
}

/// `baseMovedSince(db, pipelineId, conflict, versions)`: a moment, and a version number at or
/// below which nothing counts.
fn base_moved_since(
    connection: &Connection,
    pipeline_id: &str,
    conflict: &Conflict,
    versions: &[VersionRow],
) -> rusqlite::Result<(f64, f64)> {
    if get_pipeline_origin(connection, pipeline_id)?.is_some()
        && let Some(kept) = base_moved_at(connection, pipeline_id)?
    {
        return Ok((kept, 0.0));
    }
    let moved = core_templatestatus_rs::port::template_update_author(
        conflict.template_slug.clone(),
        conflict.from_version.clone(),
    )
    .unwrap_or_default();
    let applied_at = versions
        .iter()
        .rfind(|version| version.created_by == moved.as_str())
        .map_or(0.0, |version| version.number);
    let mut resolved_at = 0.0_f64;
    for row in all(
        connection,
        "SELECT id, to_version, resolved_at, resolution FROM pipeline_update_conflicts \
         WHERE pipeline_update_conflicts.pipeline_id = ?1 ORDER BY pipeline_update_conflicts.created_at ASC",
        &[bound(pipeline_id)],
    )? {
        let earlier_id = text(&row[0]).unwrap_or_default();
        let resolved = js(&row[2]);
        if earlier_id == conflict.id
            || text(&row[1]).as_deref() != Some(conflict.from_version.as_str())
            || resolved.is_null()
            || text(&row[3]).as_deref() == Some("superseded")
        {
            continue;
        }
        resolved_at = resolved_at.max(resolved.as_f64().unwrap_or(0.0));
    }
    Ok((resolved_at, applied_at))
}

/// `EDITED_STEP_FIELDS`.
const EDITED_STEP_FIELDS: [&str; 14] = [
    "name",
    "type",
    "agentId",
    "entryAction",
    "instructionsSummary",
    "isTerminal",
    "planMode",
    "offBoard",
    "position",
    "inputs",
    "timeoutMs",
    "watch",
    "workspaceMode",
    "results",
];
/// `EDITED_ROUTE_FIELDS`.
const EDITED_ROUTE_FIELDS: [&str; 4] = ["target", "label", "tone", "position"];

/// `JSON.stringify(value ?? null)`.
fn stringified(value: Option<&Value>) -> String {
    crate::core::memory::js::stringify(value.unwrap_or(&Value::Null))
}

/// `shown(value)`.
fn shown(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "(none)".into(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => crate::core::memory::js::stringify(other),
    }
}

/// `snapshotChanges(before, after)`: one line per change between two versions' documents.
fn snapshot_changes(before: &Value, after: &Value) -> Vec<String> {
    let same = |a: Option<&Value>, b: Option<&Value>| stringified(a) == stringified(b);
    let mut names: Vec<(String, Value)> = Vec::new();
    for step in steps_of(before).iter().chain(steps_of(after)) {
        let id = name_of(&step["id"]);
        let name = step["name"].clone();
        match names.iter_mut().find(|(held, _)| *held == id) {
            Some(entry) => entry.1 = name,
            None => names.push((id, name)),
        }
    }
    let name_for = |id: &str| {
        names
            .iter()
            .find(|(held, _)| held == id)
            .map(|(_, name)| name.clone())
    };
    let mut lines = Vec::new();
    for step in steps_of(after) {
        let Some(old) = steps_of(before).iter().find(|old| old["id"] == step["id"]) else {
            lines.push(format!("Added **{}**", name_of(&step["name"])));
            continue;
        };
        let fields: Vec<String> = EDITED_STEP_FIELDS
            .iter()
            .filter(|field| !same(old.get(**field), step.get(**field)))
            .map(|field| {
                format!(
                    "{field} {} → {}",
                    shown(old.get(*field)),
                    shown(step.get(*field))
                )
            })
            .collect();
        if !fields.is_empty() {
            lines.push(format!(
                "Changed **{}**: {}",
                name_of(&step["name"]),
                fields.join("; ")
            ));
        }
    }
    for step in steps_of(before) {
        if !steps_of(after).iter().any(|now| now["id"] == step["id"]) {
            lines.push(format!("Removed **{}**", name_of(&step["name"])));
        }
    }
    // Keyed by `JSON.stringify([fromStepId, resultKey])`, a later route of the same key
    // replacing an earlier one in its place, as a `Map` does.
    let keyed = |routes: &[Value]| -> Vec<(String, Value)> {
        let mut out: Vec<(String, Value)> = Vec::new();
        for route in routes {
            let key = crate::core::memory::js::stringify(&json!([
                route["fromStepId"],
                route["resultKey"]
            ]));
            match out.iter_mut().find(|(held, _)| *held == key) {
                Some(entry) => entry.1 = route.clone(),
                None => out.push((key, route.clone())),
            }
        }
        out
    };
    let old_routes = keyed(routes_of(before));
    let new_routes = keyed(routes_of(after));
    let route_name = |route: &Value| {
        let from = name_of(&route["fromStepId"]);
        let step = name_for(&from).map_or(from, |name| name_of(&name));
        format!("**{step}**'s '{}' route", name_of(&route["resultKey"]))
    };
    for (key, route) in &new_routes {
        let old = old_routes
            .iter()
            .find(|(held, _)| held == key)
            .map(|(_, old)| old);
        let fields: Vec<String> = EDITED_ROUTE_FIELDS
            .iter()
            .filter(|field| !same(old.and_then(|old| old.get(**field)), route.get(**field)))
            .map(|field| {
                format!(
                    "{field} {} → {}",
                    shown(old.and_then(|old| old.get(*field))),
                    shown(route.get(*field))
                )
            })
            .collect();
        if !fields.is_empty() {
            lines.push(format!(
                "{} {}: {}",
                if old.is_none() { "Added" } else { "Changed" },
                route_name(route),
                fields.join("; ")
            ));
        }
    }
    for (key, route) in &old_routes {
        if !new_routes.iter().any(|(held, _)| held == key) {
            lines.push(format!("Removed {}", route_name(route)));
        }
    }
    if !same(before.get("entryStepId"), after.get("entryStepId")) {
        let entry = |graph: &Value| -> Option<Value> {
            let id = graph.get("entryStepId").cloned().unwrap_or(Value::Null);
            let looked = name_for(id.as_str().unwrap_or(""));
            looked.or(Some(id))
        };
        lines.push(format!(
            "Work enters at {} (it entered at {})",
            shown(entry(after).as_ref()),
            shown(entry(before).as_ref())
        ));
    }
    lines
}

// ── Resolving ───────────────────────────────────────────────────────

/// `boardDocument(snapshot, sameBoard(origin.base, keys(origin.stepIds), snapshot) ?? 0)`: this
/// pipeline's board of a template version (EO-762).
fn board_of(origin: Option<&PipelineOrigin>, document: &Value) -> Outcome<Value> {
    let index = match origin {
        None => 0.0,
        Some(origin) => core_schemas_pipelineexport_rs::port::same_board(
            origin.base.clone(),
            origin.held(),
            document.clone(),
        )
        .map_err(Thrown)?
        .unwrap_or(0.0),
    };
    core_schemas_pipelineexport_rs::port::board_document(document.clone(), index).map_err(Thrown)
}

/// `templateStepIdsProblem(db, conflict, steps, map)` (EO-534): why a draft's `templateStepIds`
/// cannot be believed, or none where it can.
pub fn template_step_ids_problem(
    store: &Store,
    conflict: &Conflict,
    steps: &[Value],
    map: &Map<String, Value>,
) -> Outcome<Option<String>> {
    if map.is_empty() {
        return Ok(None);
    }
    let Some(snapshot) =
        store.read(|connection| template_snapshot(connection, &conflict.template_id))?
    else {
        return Ok(Some("The template version this update holds can no longer be read, so the draft's template step ids cannot be checked.".to_owned()));
    };
    let origin = origin_of(store, &conflict.pipeline_id)?;
    let document = board_of(origin.as_ref(), &snapshot)?;
    let mut named: Vec<&str> = Vec::new();
    for (template_step_id, step_id) in map {
        let step_id = step_id.as_str().unwrap_or_default();
        let Some(template) = steps_of(&document)
            .iter()
            .find(|step| step["id"] == template_step_id.as_str())
        else {
            return Ok(Some(format!(
                "`templateStepIds` names \"{template_step_id}\", which is not a step of the template's {}.",
                conflict.to_version
            )));
        };
        let Some(step) = steps.iter().find(|step| step["id"] == step_id) else {
            return Ok(Some(format!(
                "`templateStepIds` maps the template's \"{template_step_id}\" to \"{step_id}\", which is not a step of the draft."
            )));
        };
        let own = origin
            .as_ref()
            .and_then(|origin| origin.local(template_step_id))
            .unwrap_or(template_step_id);
        if own != step_id && steps.iter().any(|step| step["id"] == own) {
            return Ok(Some(format!(
                "`templateStepIds` maps the template's \"{template_step_id}\" to \"{step_id}\", but the draft already has it as \"{own}\"."
            )));
        }
        if named.contains(&step_id) {
            return Ok(Some(format!(
                "`templateStepIds` maps two template steps to \"{step_id}\"."
            )));
        }
        named.push(step_id);
        let runs = match (template["type"].as_str(), template["entryAction"].as_str()) {
            (Some("module"), Some(slug)) => {
                json!(
                    crate::core::roles::assist_output::get_module_by_slug(store, slug)?
                        .and_then(|module| module["id"].as_str().map(str::to_owned))
                        .unwrap_or_else(|| slug.to_owned())
                )
            }
            _ => template["entryAction"].clone(),
        };
        if template["type"] != step["type"] || runs != step["entryAction"] {
            let or_empty = |value: &Value| value.as_str().unwrap_or("").to_owned();
            return Ok(Some(format!(
                "`templateStepIds` maps the template's \"{template_step_id}\" ({} {}) to \"{step_id}\", which is a different kind of step ({} {}).",
                name_of(&template["type"]),
                or_empty(&template["entryAction"]),
                name_of(&step["type"]),
                or_empty(&step["entryAction"])
            )));
        }
    }
    Ok(None)
}

/// `stepMapFor(db, pipelineId, template, published)`.
fn step_map_for(
    store: &Store,
    pipeline_id: &str,
    template: &Value,
    published: &Map<String, Value>,
) -> Outcome<Map<String, Value>> {
    let origin = origin_of(store, pipeline_id)?;
    let previous = origin
        .as_ref()
        .map(|origin| origin.step_ids.clone())
        .unwrap_or_default();
    let document = board_of(origin.as_ref(), template)?;
    let held: Vec<Value> = store
        .read(|connection| list_steps_for_pipeline(connection, pipeline_id))?
        .into_iter()
        .filter(|step| step["offBoard"] != true)
        .map(|step| step["id"].clone())
        .collect();
    let mut map = Map::new();
    for step in steps_of(&document) {
        let template_id = step["id"].as_str().unwrap_or_default();
        let id = published
            .get(template_id)
            .or_else(|| previous.get(template_id))
            .cloned()
            .unwrap_or_else(|| step["id"].clone());
        if held.contains(&id) {
            map.insert(template_id.to_owned(), id);
        }
    }
    Ok(map)
}

/// `resolveHeldUpdate(db, conflict, resolution, options)` (EO-534): the conflict resolved and the
/// pipeline's base moved to its template version, in one write; the problem where its snapshot
/// can no longer be read.
pub fn resolve_held_update(
    store: &Store,
    conflict: &Conflict,
    resolution: &str,
    template_step_ids: &Map<String, Value>,
) -> Outcome<Result<(), String>> {
    let document = store.read(|connection| template_snapshot(connection, &conflict.template_id))?;
    let Some(document) = document.filter(|document| !document["template"].is_null()) else {
        return Ok(Err("The template version this update holds can no longer be read, so the pipeline's base cannot be moved to it.".to_owned()));
    };
    let now = store.now();
    let previous = origin_of(store, &conflict.pipeline_id)?
        .map(|origin| origin.step_ids)
        .unwrap_or_default();
    let step_ids = step_map_for(store, &conflict.pipeline_id, &document, template_step_ids)?;
    store.begin()?;
    let done = (|| -> Outcome<()> {
        let writer = store.writer().clone();
        store.write(|connection| {
            record_pipeline_origin(
                connection,
                &writer,
                &conflict.pipeline_id,
                &document,
                &step_ids,
                Some(json!(now)),
            )
        })?;
        let author = core_templatestatus_rs::port::template_update_author(
            conflict.template_slug.clone(),
            conflict.to_version.clone(),
        )
        .unwrap_or_default();
        point_routes_waiting_on(
            store,
            &conflict.pipeline_id,
            &conflict.template_slug,
            &previous,
            &step_ids,
            &author,
        )?;
        store.write(|connection| {
            bind_resting_items_to_current_version(connection, &writer, &conflict.pipeline_id)
        })?;
        resolve_update_conflict(store, &conflict.id, resolution, now)
    })();
    store.end(done.is_ok())?;
    done?;
    Ok(Ok(()))
}

/// `keepOwnVersion(db, pipelineId, place)`: `{ kept, toVersion, problem }`.
pub fn keep_own_version(store: &Store, pipeline_id: &str, on_the_record: bool) -> Outcome<Value> {
    let refuse = |problem: String| json!({ "kept": false, "toVersion": null, "problem": problem });
    if update_held_elsewhere(store, pipeline_id, on_the_record)? {
        return Ok(refuse(UPDATE_CONFLICT_ON_THE_RECORD.to_owned()));
    }
    let Some(conflict) = open_conflict(store, pipeline_id)? else {
        return Ok(refuse(no_update_conflict(
            store,
            pipeline_id,
            on_the_record,
        )?));
    };
    if let Err(problem) = resolve_held_update(store, &conflict, "kept", &Map::new())? {
        return Ok(refuse(problem));
    }
    Ok(json!({ "kept": true, "toVersion": conflict.to_version, "problem": null }))
}

/// `resolveUpdateConflictHere(db, request, createdBy, place)`: `kept` is [`keep_own_version`];
/// `published` saves the draft's graph through the one save (judged here, filed under
/// `created_by`), then resolves with its `templateStepIds`. Nothing is written where a check
/// fails.
pub fn resolve_update_conflict_here(
    store: &Store,
    request: &Value,
    created_by: Value,
    on_the_record: bool,
    module_host: Option<bool>,
) -> Outcome<Value> {
    let refuse = |problem: String| json!({ "resolved": false, "toVersion": null, "version": null, "problem": problem });
    let pipeline_id = request["pipelineId"].as_str().unwrap_or_default();
    if request["resolution"] == "kept" {
        let kept = keep_own_version(store, pipeline_id, on_the_record)?;
        return Ok(if kept["kept"] == true {
            json!({ "resolved": true, "toVersion": kept["toVersion"], "version": null, "problem": null })
        } else {
            refuse(
                kept["problem"]
                    .as_str()
                    .unwrap_or("The update could not be kept.")
                    .to_owned(),
            )
        });
    }
    if update_held_elsewhere(store, pipeline_id, on_the_record)? {
        return Ok(refuse(UPDATE_CONFLICT_ON_THE_RECORD.to_owned()));
    }
    let Some(conflict) = open_conflict(store, pipeline_id)? else {
        return Ok(refuse(no_update_conflict(
            store,
            pipeline_id,
            on_the_record,
        )?));
    };
    let chat = chat_of(store, &conflict.id)?;
    if request["chatId"].is_null() || chat != request["chatId"] {
        return Ok(refuse("That draft was not raised in the chat about this template update, so publishing it does not resolve the update.".to_owned()));
    }
    let graph = &request["graph"];
    if graph.is_null() {
        return Ok(refuse(
            "A published draft comes with its graph, and this one came with none.".to_owned(),
        ));
    }
    let map = request["templateStepIds"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if let Some(problem) = template_step_ids_problem(store, &conflict, steps_of(graph), &map)? {
        return Ok(refuse(problem));
    }
    let mut input = json!({
        "pipelineId": pipeline_id,
        "steps": graph["steps"],
        "routes": graph["routes"],
        "entryStepId": graph["entryStepId"],
    });
    if let Some(rules) = graph.get("entryRules") {
        input["entryRules"] = rules.clone();
    }
    let active = super::super::commands::active_project_id(store)?;
    let saved = match super::save::save_pipeline(
        store,
        &active,
        &input,
        &super::save::SaveOptions {
            created_by: Some(created_by),
            judge_actions_only: false,
            module_host,
        },
        None,
    )? {
        super::save::Saved::Answer(saved) => saved,
        super::save::Saved::HandBack(what) => {
            return Err(Thrown(format!(
                "the draft's save reaches {what}, which is the backend's"
            )));
        }
    };
    if saved["saved"] != true {
        let reasons: Vec<String> = saved["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|problem| problem["severity"] == "error")
            .map(|problem| name_of(&problem["message"]))
            .collect();
        return Ok(refuse(format!(
            "The draft was not published: {}",
            if reasons.is_empty() {
                "it was refused.".to_owned()
            } else {
                reasons.join(" ")
            }
        )));
    }
    let version = saved.get("version").cloned().unwrap_or(Value::Null);
    if let Err(problem) = resolve_held_update(store, &conflict, "published", &map)? {
        return Ok(json!({
            "resolved": false, "toVersion": null, "version": version,
            "problem": format!("The draft was published, and the update is still held: {problem}"),
        }));
    }
    Ok(
        json!({ "resolved": true, "toVersion": conflict.to_version, "version": version, "problem": null }),
    )
}

/// The open conflict on a pipeline, for the assistant's chat about it (LA-3): B2's reading.
pub fn open_conflict_of(store: &Store, pipeline_id: &str) -> Outcome<Option<Conflict>> {
    open_conflict(store, pipeline_id)
}
