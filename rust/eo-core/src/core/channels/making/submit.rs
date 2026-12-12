//! `work:submitItem` and `work:submitPlan` (`ipc/itemCommands.ts`, `ipc/planCommands.ts`, KAN-147,
//! EO-123, EO-124, EO-205, EO-704): work handed over whole by an agent or an outside client, filed
//! through the creation door ([`super::door`]) with the files it names by path stored first and
//! written in the transaction that files it.
//!
//! The judging is `applyNewItem`'s and `applyNewFeature`'s ([`crate::core::roles::discussion_apply`],
//! as `assist:approve` files a proposal), so the two routes in share one implementation. What is
//! here is the channel's own: the project it lands on, the type it names (a container is
//! `work_submit_plan`'s), the flat payload read as its type's spec, the note on what the type has
//! nowhere to put (invariant 8), the files, and the pushes and the engine's nudge after.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::Making;
use super::door::with_creation_checks;
use crate::core::channels::comments::{PathsFrom, check_upload_paths_led, store_uploads_led};
use crate::core::channels::identity::people::{Acting, acting_caller};
use crate::core::jobs::rows::LOCAL_PERSON_ID;
use crate::core::roles::discussion_apply::{apply_new_feature, apply_new_item};
use crate::core::roles::item_create::{resolve_type, type_label};
use crate::core::store::sql::{bind, bound};
use crate::core::store::{Fired, Outcome, Store, Thrown, comments};
use crate::core::supervisor::run_attachments::{MAX_COMMENT_ATTACHMENTS, RunFileStore};

/// `NO_GRANT_PROBLEM`.
const NO_GRANT_PROBLEM: &str = "Files can be named by path only through EO's MCP servers. Add them on the item page in the app instead.";

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|each| each.as_str().map(str::to_owned))
        .collect()
}

/// The `actingDeviceId` zod handed the handler: absent, `null` (the operator's key) or a device.
fn acting_of(input: &Value) -> Acting {
    match input.get("actingDeviceId") {
        None => Acting::Absent,
        Some(Value::String(device)) => Acting::Device(device.clone()),
        Some(_) => Acting::Operator,
    }
}

/// `PathsFromSchema` as zod handed it.
pub(crate) fn paths_from_of(input: &Value) -> Option<PathsFrom> {
    let grant = input.get("pathsFrom")?;
    match grant.get("kind").and_then(Value::as_str) {
        Some("anywhere") => Some(PathsFrom::Anywhere),
        Some("directory") => Some(PathsFrom::Directory(
            grant
                .get("directory")
                .and_then(Value::as_str)
                .map(str::to_owned),
        )),
        _ => None,
    }
}

/// `input.projectId ?? activeProjectId(db)`.
fn project_of(store: &Store, input: &Value) -> Outcome<Value> {
    match input.get("projectId") {
        Some(Value::String(id)) => Ok(json!(id)),
        _ => Ok(store
            .read(|connection| {
                crate::ported::items::active_project_id(connection)
                    .map_err(crate::core::store::refuse)
            })?
            .map_or(Value::Null, Value::String)),
    }
}

/// `actingPersonId(db, actingDeviceId)`: the caller's person, or the local person.
fn acting_person_id(store: &Store, acting: &Acting) -> Outcome<Value> {
    let caller = store.read(|connection| acting_caller(connection, acting))?;
    Ok(caller
        .person
        .and_then(|person| person.get("id").cloned())
        .unwrap_or_else(|| json!(LOCAL_PERSON_ID)))
}

// ── Files named by path (EO-704) ────────────────────────────────────

/// `checkItemUploads(from, lists, storage)`: the grant, somewhere to keep them, the count across
/// every list, and each path, every reason said at once.
pub(crate) fn check_item_uploads<'a>(
    from: Option<&'a PathsFrom>,
    lists: &[Vec<String>],
    files: Option<&Rc<RunFileStore>>,
) -> Result<(&'a PathsFrom, Rc<RunFileStore>), String> {
    let Some(from) = from else {
        return Err(NO_GRANT_PROBLEM.to_owned());
    };
    let Some(files) = files else {
        return Err("This installation has nowhere to keep a file.".to_owned());
    };
    let named: usize = lists.iter().map(Vec::len).sum();
    if named > MAX_COMMENT_ATTACHMENTS {
        return Err(format!(
            "One call may name at most {MAX_COMMENT_ATTACHMENTS} files by path, and this one names {named}{}.",
            if lists.len() > 1 {
                " across the feature and its stories"
            } else {
                ""
            }
        ));
    }
    let mut problems = Vec::new();
    for paths in lists {
        if paths.is_empty() {
            continue;
        }
        if let Err(problem) = check_upload_paths_led(from, paths, None) {
            problems.push(problem);
            if from == &PathsFrom::Directory(None) {
                break;
            }
        }
    }
    if problems.is_empty() {
        Ok((from, Rc::clone(files)))
    } else {
        Err(problems.join(" "))
    }
}

/// `storeItemUploads(granted, lists)`: each list stored, or everything stored taken back.
pub(crate) fn store_item_uploads(
    store: &Store,
    files: &RunFileStore,
    from: &PathsFrom,
    lists: &[Vec<String>],
) -> Result<Vec<Vec<Value>>, String> {
    let mut records: Vec<Vec<Value>> = Vec::new();
    for paths in lists {
        if paths.is_empty() {
            records.push(Vec::new());
            continue;
        }
        match store_uploads_led(store, files, from, paths, None) {
            Ok(stored) => records.push(stored),
            Err(problem) => {
                files.rollback(&records.concat());
                return Err(problem);
            }
        }
    }
    Ok(records)
}

/// `addItemAttachments(db, itemId, records)`: on the item, on no comment, queued for the record
/// where the item is this database's own, and told on the bus.
pub(crate) fn add_item_attachments(
    store: &Store,
    ours: bool,
    item_id: &str,
    records: &[Value],
) -> Outcome<()> {
    let now = store.now();
    let added = store.write(|connection| {
        for record in records {
            connection.execute(
                "INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, jira_sync_error, created_at) \
                 VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, NULL, ?8)",
                rusqlite::params_from_iter([
                    bind(&record["id"]),
                    bound(item_id),
                    bind(&record["storagePath"]),
                    bind(&record["name"]),
                    bind(&record["mimeType"]),
                    bind(&record["size"]),
                    bind(&record["managed"]),
                    bind(&record["createdAt"]),
                ]),
            )?;
        }
        if ours {
            for record in records {
                comments::queue_attachment_upload(store, connection, now, &record["id"])?;
            }
        }
        let mut added = Vec::new();
        for record in records {
            let id = record["id"].as_str().unwrap_or_default();
            if let Some(view) = crate::core::repo::attachments::get_attachment(connection, id)? {
                added.push(view);
            }
        }
        Ok(added)
    })?;
    store.fire([Fired::ItemAttachmentsAdded {
        item_id: item_id.to_owned(),
        attachments: added,
    }]);
    Ok(())
}

// ── `work:submitItem` ───────────────────────────────────────────────

/// `{ created: false, key: null, problem }`.
fn item_refused(problem: impl Into<String>) -> Value {
    json!({ "created": false, "key": null, "problem": problem.into() })
}

/// `payloadKey(name)`: `steps_to_reproduce` → `stepsToReproduce`.
fn payload_key(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '_' && chars.peek().is_some_and(char::is_ascii_lowercase) {
            if let Some(next) = chars.next() {
                out.push(next.to_ascii_uppercase());
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `specFromPayload(shape, input)`: each field the shape declares, read from the payload key that
/// spells it in camelCase (a blank string and an empty list not sent), the paths it touches, and
/// the shape's defaults.
fn spec_from_payload(shape: &Value, input: &Value) -> Outcome<Value> {
    let thrown = |error: String| Thrown(error);
    let mut spec = Map::new();
    for spec_field in core_schemas_specshape_rs::port::spec_fields(shape.clone()).map_err(thrown)? {
        let name = spec_field
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match input.get(payload_key(name)) {
            Some(Value::String(value)) => {
                let trimmed = crate::ported::js_trim(value);
                if !trimmed.is_empty() {
                    spec.insert(name.to_owned(), json!(trimmed));
                }
            }
            Some(Value::Array(values)) if !values.is_empty() => {
                spec.insert(name.to_owned(), Value::Array(values.clone()));
            }
            Some(value @ (Value::Number(_) | Value::Bool(_))) => {
                spec.insert(name.to_owned(), value.clone());
            }
            _ => {}
        }
    }
    if let Some(Value::Array(touches)) = input.get("touches")
        && !touches.is_empty()
    {
        spec.insert("touches".into(), Value::Array(touches.clone()));
    }
    core_schemas_specshape_rs::port::with_shape_defaults(shape.clone(), Value::Object(spec))
        .map_err(thrown)
}

/// `REPRO_ELSEWHERE`.
const REPRO_ELSEWHERE: &str = "This type does not carry the bug repro fields, so this sentence is here and nowhere else on the ticket.";

/// `UNCARRIED`: the channel's field, the spec field it spells, and what not carrying it means.
const UNCARRIED: [(&str, &str, &str); 5] = [
    ("stepsToReproduce", "steps_to_reproduce", REPRO_ELSEWHERE),
    ("expected", "expected", REPRO_ELSEWHERE),
    ("actual", "actual", REPRO_ELSEWHERE),
    ("environment", "environment", REPRO_ELSEWHERE),
    (
        "acceptanceCriteria",
        "acceptance_criteria",
        "This type declares no criteria field, so there is nothing on it for a reviewer to judge the work against.",
    ),
];

/// What was sent in one of [`UNCARRIED`]'s fields, rendered, or `None` for nothing sent.
fn sent(input: &Value, field_name: &str) -> Option<String> {
    match input.get(field_name) {
        Some(Value::String(value)) => {
            let trimmed = crate::ported::js_trim(value);
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Some(Value::Array(values)) if !values.is_empty() => {
            Some(strings(&json!(values)).join("; "))
        }
        _ => None,
    }
}

/// `noteUncarriedFields(db, item, shape, input)` (EO-205): what the submission said that the
/// created item does not hold, on the item rather than dropped.
fn note_uncarried_fields(store: &Store, item: &Value, shape: &Value, input: &Value) -> Outcome<()> {
    let declared = shape.get("properties").and_then(Value::as_object);
    let dropped: Vec<String> = UNCARRIED
        .iter()
        .filter(|(_, spec, _)| !declared.is_some_and(|declared| declared.contains_key(*spec)))
        .filter_map(|(name, _, consequence)| {
            sent(input, name).map(|said| format!("- **{name}** — {said}. {consequence}"))
        })
        .collect();
    if dropped.is_empty() {
        return Ok(());
    }
    let kind = field(item, "type").as_str().unwrap_or_default();
    let mut body = vec![
        format!(
            "This {kind} was submitted with {} EO accepted and does not store on a {kind}. Recorded here rather than dropped:",
            if dropped.len() == 1 {
                "a field"
            } else {
                "fields"
            }
        ),
        String::new(),
    ];
    body.extend(dropped);
    body.push(String::new());
    body.push("Everything else the submission carried is on the ticket itself.".to_owned());
    comments::post_comment(
        store,
        &json!({
            "itemId": field(item, "id"),
            "author": { "type": "engine" },
            "kind": "note",
            "body": body.join("\n"),
        }),
    )?;
    Ok(())
}

/// The items `applyNewItem` and `applyNewFeature` answered with, where they made any.
fn created_of(applied: &Value) -> Vec<Value> {
    field(applied, "created")
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// `reachedGateWarning` as the pack gives it.
fn warn(store: &Store, item: &Value, dependency: &Value, step_id: &str) -> Outcome<Option<String>> {
    crate::pack::reached_gate_warning(store, item, dependency, step_id)
}

/// `db.transaction(() => { … })` over a body that answers rather than throws: committed with
/// whatever the body wrote however it answered, rolled back where it threw.
fn in_transaction<T>(store: &Store, body: impl FnOnce() -> Outcome<T>) -> Outcome<T> {
    store.begin()?;
    match body() {
        Ok(done) => {
            store.end(true)?;
            Ok(done)
        }
        Err(thrown) => {
            let _ = store.end(false);
            Err(thrown)
        }
    }
}

/// What filing work sets going once it is written: each item pushed, the engine nudged, and a
/// pack loop kicked where the items arrived with something for it (`requestJiraPullDrain`).
fn after_filing(making: &Making, created: &[Value]) {
    for item in created {
        making
            .store
            .push("items:changed", json!({ "itemId": field(item, "id") }));
    }
    making.supervisor.notify_state_change(None);
    crate::pack::kick_after_filing(&making.store);
}

/// `submitItem(db, engine, input, files)`: one run of the door's body.
fn submit_item_once(making: &Making, input: &Value, files: &[Value]) -> Outcome<Value> {
    let store = making.store.as_ref();
    let project_id = project_of(store, input)?;
    if !strings(field(input, "paths")).is_empty() && files.is_empty() {
        return Ok(item_refused(
            "The files this names by path were not uploaded, so nothing was created.",
        ));
    }
    let item_type = match resolve_type(store, &project_id, field(input, "type"))? {
        Ok(found) => found,
        Err(problem) => return Ok(item_refused(problem)),
    };
    if item_type.container {
        return Ok(item_refused(format!(
            "A {} holds work rather than being work, so there is nothing to file on its own — work_submit_plan is how one arrives, together with the work under it.",
            type_label(store, &item_type.id)?
        )));
    }

    let mut spec = spec_from_payload(&item_type.spec_shape, input)?;
    if let (Value::Object(spec), Some(Value::Object(said))) = (&mut spec, input.get("spec")) {
        for (key, value) in said {
            spec.insert(key.clone(), value.clone());
        }
    }
    let mut handed = json!({
        "type": { "packSlug": item_type.pack_slug, "slug": item_type.slug },
        "title": field(input, "title"),
        "body": field(input, "body"),
        "spec": spec,
        "depends_on": field(input, "dependsOn"),
        "createdBy": acting_person_id(store, &acting_of(input))?,
    });
    for key in [
        "parent",
        "pipeline",
        "repository",
        "priority",
        "reference",
        "reviewers",
    ] {
        if let Some(value) = input.get(key) {
            handed[key] = value.clone();
        }
    }
    let mut jira = Map::new();
    if let Some(key) = input.get("jiraKey") {
        jira.insert("key".into(), key.clone());
    }
    if let Some(sync) = input.get("jiraSync") {
        jira.insert("sync".into(), sync.clone());
    }
    let jira = Value::Object(jira);

    let applied = in_transaction(store, || {
        let made = apply_new_item(
            store,
            &|item, dependency, step| warn(store, item, dependency, step),
            &project_id,
            &handed,
            None,
            &jira,
        )?;
        if field(&made, "ok") == &Value::Bool(true)
            && !files.is_empty()
            && let Some(item_id) = created_of(&made)
                .first()
                .and_then(|item| item["id"].as_str())
        {
            let ours = !store.is_replica(Some(item_id));
            add_item_attachments(store, ours, item_id, files)?;
        }
        Ok(made)
    })?;
    if field(&applied, "ok") != &Value::Bool(true) {
        return Ok(item_refused(
            field(&applied, "reason").as_str().unwrap_or_default(),
        ));
    }

    let created = created_of(&applied);
    if let Some(first) = created.first() {
        note_uncarried_fields(store, first, &item_type.spec_shape, input)?;
    }
    after_filing(making, &created);
    let mut answer = json!({
        "created": true,
        "key": created.first().map_or(Value::Null, |item| field(item, "key").clone()),
        "problem": null,
    });
    if let Some(warnings) = applied.get("warnings") {
        answer["warnings"] = warnings.clone();
    }
    Ok(answer)
}

/// `submitItemCommand(db, engine, input, attachmentStorage)`: the files it names checked and
/// stored first, then the item filed through the creation door; a refused item's files taken back.
pub async fn submit_item(making: Making, input: Value) -> Outcome<Value> {
    let paths = strings(field(&input, "paths"));
    if paths.is_empty() {
        return with_creation_checks(making.checker.as_ref(), || {
            submit_item_once(&making, &input, &[])
        })
        .await;
    }
    let lists = vec![paths];
    let from = paths_from_of(&input);
    let files = making.supervisor.attachments();
    let (from, files) = match check_item_uploads(from.as_ref(), &lists, files.as_ref()) {
        Ok(granted) => granted,
        Err(problem) => return Ok(item_refused(problem)),
    };
    let stored = match store_item_uploads(&making.store, &files, from, &lists) {
        Ok(stored) => stored,
        Err(problem) => return Ok(item_refused(problem)),
    };
    let own = stored.first().cloned().unwrap_or_default();
    let answer = with_creation_checks(making.checker.as_ref(), || {
        submit_item_once(&making, &input, &own)
    })
    .await;
    match &answer {
        Err(_) => files.rollback(&stored.concat()),
        Ok(answer) if answer["created"] != true => files.rollback(&stored.concat()),
        Ok(_) => {}
    }
    answer
}

// ── `work:submitPlan` ───────────────────────────────────────────────

/// `{ created: false, featureKey: null, storyKeys: [], problem }`.
fn plan_refused(problem: impl Into<String>) -> Value {
    json!({ "created": false, "featureKey": null, "storyKeys": [], "problem": problem.into() })
}

/// `submitPlan(db, engine, input, files)`: one run of the door's body.
fn submit_plan_once(making: &Making, input: &Value, files: &[Vec<Value>]) -> Outcome<Value> {
    let store = making.store.as_ref();
    let project_id = project_of(store, input)?;
    let stories = field(input, "stories")
        .as_array()
        .cloned()
        .unwrap_or_default();
    let proposed: Vec<Value> = stories
        .iter()
        .map(|story| {
            let mut story = story.clone();
            if let Value::Object(fields) = &mut story {
                fields.remove("paths");
            }
            story
        })
        .collect();
    let mut proposal = json!({
        "action": "new_feature",
        "title": field(input, "title"),
        "understanding": field(input, "understanding"),
        "decisions": field(input, "decisions"),
        "stories": proposed,
    });
    for key in ["pipeline", "priority", "reference", "reviewers"] {
        if let Some(value) = input.get(key) {
            proposal[key] = value.clone();
        }
    }
    let mut jira = Map::new();
    if let Some(key) = input.get("jiraKey") {
        jira.insert("key".into(), key.clone());
    }
    if let Some(sync) = input.get("jiraSync") {
        jira.insert("sync".into(), sync.clone());
    }
    jira.insert(
        "stories".into(),
        Value::Array(
            stories
                .iter()
                .map(|story| {
                    let mut own = Map::new();
                    if let Some(key) = story.get("jira_key") {
                        own.insert("key".into(), key.clone());
                    }
                    if let Some(sync) = story.get("jira_sync") {
                        own.insert("sync".into(), sync.clone());
                    }
                    Value::Object(own)
                })
                .collect(),
        ),
    );
    let jira = Value::Object(jira);

    let applied = in_transaction(store, || {
        let made = apply_new_feature(
            store,
            &|item, dependency, step| warn(store, item, dependency, step),
            &project_id,
            &proposal,
            None,
            &jira,
        )?;
        if field(&made, "ok") == &Value::Bool(true) {
            for (index, item) in created_of(&made).iter().enumerate() {
                let own = files.get(index).map_or(&[][..], Vec::as_slice);
                if let (false, Some(item_id)) = (own.is_empty(), item["id"].as_str()) {
                    let ours = !store.is_replica(Some(item_id));
                    add_item_attachments(store, ours, item_id, own)?;
                }
            }
        }
        Ok(made)
    })?;
    if field(&applied, "ok") != &Value::Bool(true) {
        return Ok(plan_refused(
            field(&applied, "reason").as_str().unwrap_or_default(),
        ));
    }
    let created = created_of(&applied);
    after_filing(making, &created);
    let mut answer = json!({
        "created": true,
        "featureKey": created.first().map_or(Value::Null, |item| field(item, "key").clone()),
        "storyKeys": created.iter().skip(1).map(|item| field(item, "key").clone()).collect::<Vec<_>>(),
        "problem": null,
    });
    if let Some(warnings) = applied.get("warnings") {
        answer["warnings"] = warnings.clone();
    }
    Ok(answer)
}

/// `submitPlanCommand(db, engine, input, attachmentStorage)`: the feature's files and each
/// story's checked and stored first, then the plan filed through the creation door.
pub async fn submit_plan(making: Making, input: Value) -> Outcome<Value> {
    let mut lists = vec![strings(field(&input, "paths"))];
    lists.extend(
        field(&input, "stories")
            .as_array()
            .into_iter()
            .flatten()
            .map(|story| strings(field(story, "paths"))),
    );
    if lists.iter().all(Vec::is_empty) {
        return with_creation_checks(making.checker.as_ref(), || {
            submit_plan_once(&making, &input, &[])
        })
        .await;
    }
    let from = paths_from_of(&input);
    let files = making.supervisor.attachments();
    let (from, files) = match check_item_uploads(from.as_ref(), &lists, files.as_ref()) {
        Ok(granted) => granted,
        Err(problem) => return Ok(plan_refused(problem)),
    };
    let stored = match store_item_uploads(&making.store, &files, from, &lists) {
        Ok(stored) => stored,
        Err(problem) => return Ok(plan_refused(problem)),
    };
    let answer = with_creation_checks(making.checker.as_ref(), || {
        submit_plan_once(&making, &input, &stored)
    })
    .await;
    match &answer {
        Err(_) => files.rollback(&stored.concat()),
        Ok(answer) if answer["created"] != true => files.rollback(&stored.concat()),
        Ok(_) => {}
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::payload_key;

    #[test]
    fn a_spec_field_is_spelled_in_camel_case_on_the_payload() {
        assert_eq!(payload_key("steps_to_reproduce"), "stepsToReproduce");
        assert_eq!(payload_key("expected"), "expected");
        assert_eq!(payload_key("a_1"), "a_1");
    }
}
