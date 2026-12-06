//! `items:move` and `items:moveToVersion` (`ipc/domainCommands.ts`'s `moveItemChecked` and
//! `moveItemToVersion`): a person putting an item on another step, or binding it to another
//! version of its pipeline. Only `transitionItem` writes the step (invariant 1); a version move
//! writes no transition at all.

use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use super::checks::{Acting, Move, MoveToVersion};
use super::commands::{active_run, field, item_or_throw, text};
use super::live::{Doors, LiveSupervisor};
use crate::core::ids::Ids;
use crate::core::repo;
use crate::core::store::sql::{all, bound, first, js, json_column};
use crate::core::store::{Outcome, Store, Thrown, comments, transitions};

/// The writer's ids as the jobs' ports take them.
struct WriterIds<'a>(&'a crate::ported::write::Writer);

impl Ids for WriterIds<'_> {
    fn new_id(&self) -> String {
        self.0.new_id()
    }
}

use crate::core::jobs::rows::LOCAL_PERSON_ID;

/// The name of whoever asked, as `actingCaller(db, actingDeviceId).person?.name` reads it:
/// `localPerson` on a desktop (a throw where the row is missing), nobody for the operator's key,
/// and a device's person.
fn acting_person_name(store: &Store, acting: &Acting) -> Outcome<Option<String>> {
    store.read(|connection| {
        let person = |id: &Sql| -> rusqlite::Result<Option<String>> {
            Ok(first(
                connection,
                "SELECT name FROM people WHERE people.id = ?1",
                std::slice::from_ref(id),
            )?
            .map(|row| text(&js(&row[0]))))
        };
        match acting {
            Acting::Absent => match person(&bound(LOCAL_PERSON_ID))? {
                Some(name) => Ok(Some(name)),
                None => Err(crate::core::store::refuse(
                    "no local person row — migration 0077 creates it, so this database has not been migrated",
                )),
            },
            Acting::Operator => Ok(None),
            Acting::Device(device) => {
                match first(
                    connection,
                    "SELECT devices.person_id FROM devices INNER JOIN people ON people.id = devices.person_id WHERE devices.id = ?1",
                    &[bound(device)],
                )? {
                    Some(row) => person(&row[0]),
                    None => Ok(None),
                }
            }
        }
    })
}

/// A request a door stamped with who asked (`actingDeviceId`) reaches the record's judgement of a
/// group-owned step (`refusedOnGroupStep`), which is the organisation server's and not ported:
/// the core runs on a desktop, whose doors never stamp a device.
pub(crate) fn served_door(channel: &str) -> Thrown {
    Thrown(format!(
        "{channel} from a door that stamped who asked is the organisation server's (refusedOnGroupStep), which the core does not answer"
    ))
}

/// `actingCaller(db, undefined).person.id`: the local person's, whose row must be there.
pub(crate) fn local_person_id(store: &Store) -> Outcome<String> {
    acting_person_name(store, &Acting::Absent)?;
    Ok(LOCAL_PERSON_ID.to_owned())
}

// ── items:moveToVersion ─────────────────────────────────────────────

/// "1", "1 and 2", "1, 2 and 3".
fn number_list(numbers: &[Value]) -> String {
    let words: Vec<String> = numbers.iter().map(text).collect();
    match words.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `planVersionMove(db, item, number)`: the refusal (with the version the item is on, where it
/// is on one), or the move.
pub(super) enum Plan {
    Refused { from: Value, problem: String },
    Ok(VersionMove),
}

pub(super) struct VersionMove {
    pipeline_name: String,
    step_name: String,
    from: Value,
    pub(super) to_id: String,
    to_number: Value,
}

pub(super) fn plan_version_move(store: &Store, item: &Value, number: &Value) -> Outcome<Plan> {
    let key = text(field(item, "key"));
    if !field(item, "archivedAt").is_null() {
        return Ok(Plan::Refused {
            from: Value::Null,
            problem: format!(
                "{key} is archived, so there is no version for it to move to. Bring it back first."
            ),
        });
    }
    let (Value::String(pipeline_id), Value::String(step_id)) =
        (field(item, "pipelineId"), field(item, "stepId"))
    else {
        return Ok(Plan::Refused {
            from: Value::Null,
            problem: format!(
                "{key} is on no pipeline, so there is no version of one to move it to."
            ),
        });
    };
    let pipeline_name = store
        .read(|connection| repo::pipelines::get_pipeline(connection, pipeline_id))?
        .map_or_else(
            || pipeline_id.clone(),
            |pipeline| text(field(&pipeline, "name")),
        );
    // `ensureCurrentVersion`: filed here if the pipeline never had one.
    let now = store.now();
    let ids = WriterIds(store.writer());
    let current = store.write(|connection| {
        crate::core::jobs::versions::ensure_current_version(connection, &ids, now, pipeline_id)
    })?;
    let bound_version = match field(item, "pipelineVersionId") {
        Value::String(version) => {
            store.read(|connection| repo::versions::get_pipeline_version(connection, version))?
        }
        _ => None,
    };
    let (from_id, from) = match (&bound_version, &current) {
        (Some(version), _) => (
            field(version, "id").clone(),
            field(version, "number").clone(),
        ),
        (None, Some(version)) => (js(&version.id), js(&version.number)),
        (None, None) => (Value::Null, Value::Null),
    };
    let kept: Vec<Value> = store.read(|connection| {
        Ok(all(
            connection,
            "SELECT id, number FROM pipeline_versions WHERE pipeline_versions.pipeline_id = ?1 ORDER BY pipeline_versions.number ASC",
            &[bound(pipeline_id)],
        )?
        .iter()
        .map(|row| json!({ "id": js(&row[0]), "number": js(&row[1]) }))
        .collect())
    })?;
    let wanted = number.as_f64();
    let Some(to) = kept
        .iter()
        .find(|version| field(version, "number").as_f64() == wanted)
    else {
        let numbers: Vec<Value> = kept
            .iter()
            .map(|version| field(version, "number").clone())
            .collect();
        let number = text(number);
        let problem = if kept.is_empty() {
            format!(
                "\"{pipeline_name}\" keeps no versions, so there is no version {number} to move {key} to."
            )
        } else {
            format!(
                "\"{pipeline_name}\" keeps {} {}, so there is no version {number} to move {key} to.",
                if kept.len() == 1 {
                    "only version"
                } else {
                    "versions"
                },
                number_list(&numbers)
            )
        };
        return Ok(Plan::Refused { from, problem });
    };
    if !from_id.is_null() && field(to, "id") == &from_id {
        return Ok(Plan::Refused {
            problem: format!(
                "{key} is already on version {} of \"{pipeline_name}\".",
                text(number)
            ),
            from,
        });
    }
    let step_name = store
        .read(|connection| repo::versions::step_for_item(connection, item))?
        .map(|step| field(&step, "name").clone())
        .filter(|name| !name.is_null())
        .map_or_else(|| step_id.clone(), |name| text(&name));
    let to_id = text(field(to, "id"));
    let has_step = store
        .read(|connection| repo::versions::steps_of_version(connection, pipeline_id, &to_id))?
        .iter()
        .any(|step| field(step, "id") == &Value::String(step_id.clone()));
    if !has_step {
        let number = text(number);
        let either = if from.is_null() {
            number.clone()
        } else {
            text(&from)
        };
        return Ok(Plan::Refused {
            problem: format!(
                "Version {number} of \"{pipeline_name}\" has no step \"{step_name}\", which is where {key} is, so it could not \
                 be routed or dispatched there. Move it with item_move to a step both version {either} and version {number} \
                 have, then move it to version {number}."
            ),
            from,
        });
    }
    Ok(Plan::Ok(VersionMove {
        pipeline_name,
        step_name,
        from: if from.is_null() { number.clone() } else { from },
        to_id,
        to_number: field(to, "number").clone(),
    }))
}

/// `versionMoveLine(move, by, note)`.
pub(super) fn version_move_line(plan: &VersionMove, by: &str, note: &str) -> String {
    let said = format!(
        "Moved from version {} to version {} of \"{}\" by {by}. It stays on \"{}\"; from here it is routed and dispatched by version {}.",
        text(&plan.from),
        text(&plan.to_number),
        plan.pipeline_name,
        plan.step_name,
        text(&plan.to_number),
    );
    let words = crate::ported::js_trim(note);
    if words.is_empty() {
        said
    } else {
        format!("{said}\n\n{words}")
    }
}

/// `moveItemToVersion` (EO-567).
pub fn move_item_to_version(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    doors: &dyn Doors,
    input: &MoveToVersion,
) -> Outcome<Value> {
    let item_id = input.item_id.as_str();
    let item = item_or_throw(store, item_id)?;
    let answer = |moved: bool,
                  queued: bool,
                  from: Value,
                  to: Value,
                  comment: Value,
                  problem: Value| {
        json!({ "moved": moved, "queued": queued, "fromVersion": from, "toVersion": to, "commentId": comment, "problem": problem })
    };
    let plan = match plan_version_move(store, &item, &input.version)? {
        Plan::Refused { from, problem } => {
            return Ok(answer(
                false,
                false,
                from,
                Value::Null,
                Value::Null,
                json!(problem),
            ));
        }
        Plan::Ok(plan) => plan,
    };
    let active = active_run(store, item_id)?;
    if supervisor.item_lock_held(item_id) || active.is_some() {
        let problem = format!(
            "An agent is working on {} right now, and moving it to version {} would change the rules under that run. \
             Wait for it to finish, or cancel it, and ask again.",
            text(field(&item, "key")),
            text(&input.version)
        );
        return Ok(answer(
            false,
            false,
            plan.from,
            Value::Null,
            Value::Null,
            json!(problem),
        ));
    }
    if store.is_replica(Some(item_id)) {
        let comment_id = store.new_id();
        doors.version_move_asked(item_id, &input.version, &comment_id, &input.comment);
        store.push("items:changed", json!({ "itemId": item_id }));
        return Ok(answer(
            true,
            true,
            plan.from,
            plan.to_number,
            json!(comment_id),
            Value::Null,
        ));
    }
    let by = acting_person_name(store, &input.acting)?
        .unwrap_or_else(|| "the organisation's operator".to_owned());
    // `writeVersionMove`: the binding and EO's line in one transaction.
    let now = store.now();
    store.begin()?;
    // The TypeScript posts on the transaction's handle (`tx as unknown as Db`), whose buses nobody
    // listens on, so the comment announces nothing; held here to the same.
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
                "itemId": item_id,
                "author": { "type": "engine" },
                "body": version_move_line(&plan, &by, &input.comment),
                "parseBodyMentions": false,
            }),
        )
    });
    let comment = match written {
        Ok(comment) => {
            store.end(true)?;
            comment
        }
        Err(thrown) => {
            store.end(false)?;
            return Err(thrown);
        }
    };
    supervisor.notify_state_change(None);
    store.push("items:changed", json!({ "itemId": item_id }));
    Ok(answer(
        true,
        false,
        plan.from,
        plan.to_number,
        field(&comment, "id").clone(),
        Value::Null,
    ))
}

// ── items:move ──────────────────────────────────────────────────────

/// `pipelineMismatch(db, toStepId, toPipelineId)` (EO-70).
fn pipeline_mismatch(
    store: &Store,
    to_step_id: &str,
    to_pipeline_id: &str,
) -> Outcome<Option<String>> {
    let name_of = |id: &str| -> Outcome<String> {
        Ok(store
            .read(|connection| repo::pipelines::get_pipeline(connection, id))?
            .map_or_else(|| id.to_owned(), |pipeline| text(field(&pipeline, "name"))))
    };
    let destination = name_of(to_pipeline_id)?;
    let Some(step) = store.read(|connection| repo::pipelines::get_step(connection, to_step_id))?
    else {
        return Ok(Some(format!(
            "EO has no step \"{to_step_id}\", so it cannot be where a ticket enters \"{destination}\". Nothing moved."
        )));
    };
    let step_pipeline = text(field(&step, "pipelineId"));
    if step_pipeline == to_pipeline_id {
        return Ok(None);
    }
    Ok(Some(format!(
        "\"{}\" is a step of \"{}\", not of \"{destination}\". A ticket's step and its pipeline have to name the same place \
         — one written without the other leaves the ticket on a step its own pipeline does not have, where no scheduler \
         tick can see it — so nothing moved. Name a step \"{destination}\" actually has, or leave the pipeline out to move \
         the ticket within the one it is already on.",
        text(field(&step, "name")),
        name_of(&step_pipeline)?
    )))
}

/// `itemEntryRefusal(db, item, toPipelineId, toStepId)` (`db/repos/entryRulesRepo.ts`, EO-610):
/// the destination's data rules judged on the item as it stands, then its module rules, whose
/// verdict is the module's ([`Doors::module_verdict`]) at `door` (`items:move`'s `move`,
/// `items:decide`'s `route`).
pub(crate) fn item_entry_refusal(
    store: &Store,
    doors: &dyn Doors,
    door: &str,
    item: &Value,
    to_pipeline_id: &str,
    to_step_id: &str,
) -> Outcome<Option<String>> {
    if field(item, "pipelineId") == &Value::String(to_pipeline_id.to_owned()) {
        return Ok(None);
    }
    if !field(item, "trialAt").is_null() || !field(item, "previewAt").is_null() {
        return Ok(None);
    }
    let type_id = text(field(item, "typeId"));
    let Some(item_type) = store.read(|connection| {
        first(
            connection,
            "SELECT pack_slug, slug, spec_shape FROM item_types WHERE item_types.id = ?1",
            &[bound(&type_id)],
        )
    })?
    else {
        return Ok(None);
    };
    let qualified = format!(
        "{}:{}",
        match js(&item_type[0]) {
            Value::Null => "null".to_owned(),
            pack => text(&pack),
        },
        text(&js(&item_type[1]))
    );
    let shape = crate::ported::items::spec_shape_of(
        &json_column(&item_type[2], "item_types.spec_shape")
            .map_err(|error| Thrown(error.to_string()))?,
    );
    let declared: Vec<Value> = shape["properties"]
        .as_object()
        .map(|properties| properties.keys().map(|key| json!(key)).collect())
        .unwrap_or_default();
    let now = store.now();
    let ids = WriterIds(store.writer());
    let rules = store.read(|connection| {
        crate::core::jobs::item::entry_rules_for_arrival(
            connection,
            &ids,
            now,
            to_pipeline_id,
            to_step_id,
        )
    })?;
    if rules.is_empty() {
        return Ok(None);
    }
    let pipeline_name = store
        .read(|connection| repo::pipelines::get_pipeline(connection, to_pipeline_id))?
        .map_or_else(
            || "This pipeline".to_owned(),
            |pipeline| text(field(&pipeline, "name")),
        );
    let facts = json!({
        "itemType": qualified,
        "body": field(item, "body"),
        "spec": field(item, "spec"),
        "hasWorkspace": !field(item, "workspaceId").is_null(),
        "declaredFields": declared,
        "extensions": field(item, "extensions"),
    });
    let data = entryrules_rs::port::entry_refusal(
        pipeline_name,
        Value::Array(rules.clone()),
        facts,
        Some(crate::core::jobs::item::entry_rule_kinds()),
    )
    .map_err(Thrown)?;
    if let Value::String(refusal) = data {
        return Ok(Some(refusal));
    }
    let checks =
        entryrules_rs::port::module_entry_checks(Value::Array(rules), qualified).map_err(Thrown)?;
    if checks.as_array().is_none_or(Vec::is_empty) {
        return Ok(None);
    }
    // `enteringItem`: on the destination, bound to no version yet.
    let mut entering = item.clone();
    if let Value::Object(fields) = &mut entering {
        fields.insert("pipelineId".into(), json!(to_pipeline_id));
        fields.insert("stepId".into(), json!(to_step_id));
        fields.insert("pipelineVersionId".into(), Value::Null);
    }
    doors.module_verdict(door, &entering, field(item, "stepId"), &checks)
}

/// `stepNotInVersionMessage({ stepName, number })`.
fn step_not_in_version(step_name: &str, number: &Value) -> String {
    let label = format!("v{}", text(number));
    format!(
        "\"{step_name}\" is not part of {label}, and this item finishes on {label}. Move it to a step {label} has — the board \
         draws those, including any it is the last to hold — or leave it where it is."
    )
}

/// `versionRefusal(db, item, toStepId, toPipelineId)` (EO-327).
fn version_refusal(
    store: &Store,
    item: &Value,
    to_step_id: &str,
    to_pipeline_id: Option<&str>,
) -> Outcome<Option<String>> {
    if let Some(to) = to_pipeline_id
        && field(item, "pipelineId") != &Value::String(to.to_owned())
    {
        return Ok(None);
    }
    let Some(graph) =
        store.read(|connection| repo::versions::bound_graph_for_item(connection, item))?
    else {
        return Ok(None);
    };
    let has = field(&graph, "steps").as_array().is_some_and(|steps| {
        steps
            .iter()
            .any(|step| field(step, "id") == &json!(to_step_id))
    });
    if has {
        return Ok(None);
    }
    let name = store
        .read(|connection| repo::pipelines::get_step(connection, to_step_id))?
        .map_or_else(|| to_step_id.to_owned(), |step| text(field(&step, "name")));
    Ok(Some(step_not_in_version(&name, field(&graph, "number"))))
}

/// `moveItemChecked` / `moveItem` (U-02, EO-70, EO-327, EO-736): a person's override, recorded as
/// a transition the engine's one writer makes (invariant 1).
pub fn move_item(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    doors: &dyn Doors,
    input: &Move,
) -> Outcome<Value> {
    let item_id = input.item_id.as_str();
    let item = item_or_throw(store, item_id)?;
    if input.acting != Acting::Absent {
        return Err(served_door("items:move"));
    }
    // `actingCaller(db, undefined)`: the local person, whose row must be there.
    acting_person_name(store, &input.acting)?;
    let refuse = |problem: String| json!({ "moved": false, "cancelledRunId": null, "blockedByActiveRun": false, "commentId": null, "problem": problem });
    if let Some(to_pipeline) = &input.to_pipeline_id {
        let problem = match pipeline_mismatch(store, &input.to_step_id, to_pipeline)? {
            Some(problem) => Some(problem),
            None => {
                item_entry_refusal(store, doors, "move", &item, to_pipeline, &input.to_step_id)?
            }
        };
        if let Some(problem) = problem {
            return Ok(refuse(problem));
        }
    }
    if let Some(problem) = version_refusal(
        store,
        &item,
        &input.to_step_id,
        input.to_pipeline_id.as_deref(),
    )? {
        return Ok(refuse(problem));
    }
    let active = active_run(store, item_id)?;
    let busy = supervisor.item_lock_held(item_id) || active.is_some();
    if busy && !input.cancel_active_run {
        return Ok(json!({
            "moved": false, "cancelledRunId": null, "blockedByActiveRun": true, "commentId": null, "problem": null,
        }));
    }
    let name_of = |step_id: &Value| -> Outcome<String> {
        let Value::String(step_id) = step_id else {
            return Ok("no pipeline".into());
        };
        Ok(store
            .read(|connection| repo::pipelines::get_step(connection, step_id))?
            .map_or_else(|| step_id.clone(), |step| text(field(&step, "name"))))
    };
    let note = crate::ported::js_trim(&input.comment);
    let comment_id = if note.is_empty() {
        Value::Null
    } else {
        let comment = comments::post_comment(
            store,
            &json!({ "itemId": item_id, "author": { "type": "human" }, "body": note }),
        )?;
        field(&comment, "id").clone()
    };
    if let Some(run) = &active {
        supervisor.cancel_run(&text(field(run, "id")), Some("superseded"));
        let body = format!(
            "Run cancelled: you moved this ticket from \"{}\" to \"{}\" while an agent was working on it.",
            name_of(field(&item, "stepId"))?,
            name_of(&json!(input.to_step_id))?
        );
        comments::post_comment(
            store,
            &json!({ "itemId": item_id, "runId": field(run, "id"), "author": { "type": "engine" }, "body": body }),
        )?;
    }
    let mut command = json!({ "itemId": item_id, "toStepId": input.to_step_id });
    if let (Some(to_pipeline), Value::Object(fields)) = (&input.to_pipeline_id, &mut command) {
        fields.insert("toPipelineId".into(), json!(to_pipeline));
    }
    if let Value::Object(fields) = &mut command {
        fields.insert("actor".into(), json!("human"));
        fields.insert("reason".into(), json!("moved on the project"));
    }
    transitions::transition_item(store, &command)?;
    supervisor.notify_state_change(None);
    store.push("items:changed", json!({ "itemId": item_id }));
    Ok(json!({
        "moved": true,
        "cancelledRunId": active.as_ref().map_or(Value::Null, |run| field(run, "id").clone()),
        "blockedByActiveRun": false,
        "commentId": comment_id,
        "problem": null,
    }))
}
