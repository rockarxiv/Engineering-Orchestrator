//! `record:adopt` (`serveAdopt`, `record/serveRecord.ts`, EO-325; rust/W8.md LB-1): a project
//! handed to the record a page at a time by the machine moving it. The owner is the person the
//! asking device belongs to and nobody the payload names; nothing is live until the page that
//! says `final`; and an abandoned move takes back exactly what half arrived.
//!
//! The writers are `db/repos/projectMoveRepo.ts`' (`writeAdoptedProject`, `writeAdoptedPage`,
//! `abandonAdoptedProject`, `carryKeyCounter`, the tools a move did not carry), each row checked
//! against what this record holds, where the TypeScript checks it. The request is held to its
//! schema's outer shape and its lists' lengths; a row inside a list is taken as the moving
//! machine's reads wrote it (rust/CORE.md, "Where W8 stands (LB-1)").

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use super::Record;
use super::shape::{Least, Shape, or};
use crate::core::channels::commands::field;
use crate::core::channels::projects::moving::empty_counts;
use crate::core::record::local_record::LocalRecord;
use crate::core::repo;
use crate::core::store::sql::{bind, bound, first, js, json_text};
use crate::core::store::{Outcome, Store, Thrown, messages};

/// `LOCAL_PERSON_ID`: the recipient `sendMessageToAdmins` falls back to.
use crate::core::channels::identity::people::LOCAL_PERSON_ID;

/// `STEP_AGENT_BOUND_ON_MOVE`.
pub const STEP_AGENT_BOUND_ON_MOVE: &str = "step_agent_bound_on_move";

/// `UNCARRIED_TOOLS_SOURCE`.
pub const UNCARRIED_TOOLS_SOURCE: &str = "uncarried_tools";

/// `SYSTEM_ROLE`.
const SYSTEM_ROLE: &str = "system";

/// `UNBOUND_BACKEND`.
const UNBOUND_BACKEND: &str = "";

fn empty_list() -> Value {
    json!([])
}

fn listed(most: usize) -> Shape {
    or(
        Shape::List(Box::new(Shape::Unknown), Some(most)),
        empty_list,
    )
}

/// The `record:adopt` request (`ipc.ts`): its outer shape and its lists' lengths.
pub fn payload() -> Shape {
    Shape::Object(vec![
        ("deviceId", Shape::Filled),
        (
            "project",
            Shape::Object(vec![
                ("id", Shape::Text),
                ("name", Shape::Text),
                ("keyPrefix", Shape::Text),
                ("ownerId", super::shape::or_null(Shape::Text)),
                (
                    "managedAt",
                    super::shape::or_null(Shape::Number(Least::Any)),
                ),
                ("createdAt", Shape::Number(Least::Any)),
                ("updatedAt", Shape::Number(Least::Any)),
            ]),
        ),
        (
            "keyNextValue",
            or(Shape::Int(Least::Zero, None), || json!(0)),
        ),
        ("final", or(Shape::Flag, || json!(false))),
        ("abandon", or(Shape::Flag, || json!(false))),
        (
            "page",
            Shape::Object(vec![
                ("itemTypes", listed(200)),
                ("pipelines", listed(50)),
                ("skills", listed(200)),
                ("agents", listed(200)),
                ("jobs", listed(200)),
                ("occurrences", listed(1000)),
                ("items", listed(200)),
                ("runs", listed(200)),
                ("runEvents", listed(50)),
                ("transitions", listed(500)),
                ("comments", listed(200)),
                ("mentions", listed(500)),
                ("deps", listed(1000)),
                ("graph", or(Shape::Flag, || json!(false))),
                ("extensions", listed(500)),
                ("attachments", listed(1)),
                ("memories", listed(500)),
            ]),
        ),
    ])
}

fn text(value: &Value, key: &str) -> String {
    match field(value, key) {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn rows<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    field(value, key).as_array().map_or(&[], Vec::as_slice)
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::NAN)
}

/// `{ accepted, problem }`.
fn answered(accepted: Value, problem: Option<String>) -> Value {
    json!({ "accepted": accepted, "problem": problem })
}

/// `serveAdopt(context, payload)`.
pub async fn serve_adopt(context: Record, payload: Value) -> Outcome<Value> {
    let store = context.store.as_ref();
    let empty = Value::Object(empty_counts());
    let device_id = text(&payload, "deviceId");
    let device =
        store.read(|c| crate::core::channels::identity::people::get_device(c, &device_id))?;
    let Some(device) = device else {
        return Ok(answered(
            empty,
            Some("This record does not know the machine asking to move that project, so it has nobody to give it to.".into()),
        ));
    };
    let owner_id = text(&device, "personId");
    if store
        .read(|c| crate::core::channels::identity::people::get_person(c, &owner_id))?
        .is_none()
    {
        return Ok(answered(
            empty,
            Some("This record has no row for the person that machine belongs to, so it has nobody to own that project.".into()),
        ));
    }
    let project = field(&payload, "project").clone();
    let page = field(&payload, "page").clone();

    if field(&payload, "abandon") == true {
        return match abandon_adopted_project(store, &text(&project, "id"), &owner_id)? {
            Err(problem) => Ok(answered(empty, Some(problem))),
            Ok(_) => {
                store.push("items:changed", json!({}));
                store.push("config:changed", json!({}));
                Ok(answered(empty, None))
            }
        };
    }

    let last = field(&payload, "final") == true;
    if let Err(problem) = write_adopted_project(store, &project, &owner_id, store.now(), last)? {
        return Ok(answered(empty, Some(problem)));
    }
    carry_key_counter(
        store,
        &text(&project, "keyPrefix"),
        field(&payload, "keyNextValue"),
    )?;
    let mut accepted = write_adopted_page(store, &project, &page, &device_id)?;
    catch_up_steps(store, &page, &device_id)?;
    for file in rows(&page, "attachments") {
        match keep_adopted_file(&context, file)? {
            None => {
                let held = number(&accepted["attachments"]);
                accepted["attachments"] = crate::ported::js::number(held + 1.0);
            }
            Some(said) => {
                if let Some(skipped) = accepted["skipped"].as_array_mut() {
                    skipped.push(Value::String(said));
                }
            }
        }
    }
    tell_of_uncarried_tools(store, &text(&project, "id"))?;
    store.push("items:changed", json!({}));
    store.push("config:changed", json!({}));
    Ok(answered(accepted, None))
}

/// `catchUpSteps(context, payload)`: where an item moved on the machine after the page that
/// carried it was read, the move made here as a person's.
fn catch_up_steps(store: &Store, page: &Value, device_id: &str) -> Outcome<()> {
    for sent in rows(page, "items") {
        let Some(step_id) = field(sent, "stepId").as_str() else {
            continue;
        };
        let item_id = text(sent, "id");
        let held = store.read(|c| {
            Ok(first(
                c,
                "SELECT step_id FROM items WHERE items.id = ?1",
                &[bound(&item_id)],
            )?
            .map(|row| js(&row[0])))
        })?;
        let Some(held) = held else {
            continue;
        };
        if held.as_str() == Some(step_id) {
            continue;
        }
        if store
            .read(|c| repo::pipelines::get_step(c, step_id))?
            .is_none()
        {
            continue;
        }
        LocalRecord::default().apply_transition(
            store,
            &json!({
                "itemId": item_id,
                "toStepId": step_id,
                "toPipelineId": field(sent, "pipelineId"),
                "actor": "human",
                "deviceId": device_id,
                "reason": "Caught up with a move made while this project was being handed over.",
            }),
        )?;
    }
    Ok(())
}

/// `keepAdoptedFile(context, file)`: `None` where it is kept (or already was), else why not.
fn keep_adopted_file(context: &Record, file: &Value) -> Outcome<Option<String>> {
    let store = context.store.as_ref();
    let name = text(file, "name");
    let Some(files) = context.supervisor.attachments() else {
        return Ok(Some(format!(
            "{name}: this EO server was started without anywhere to keep attachments"
        )));
    };
    let comment_id = field(file, "commentId").as_str();
    if let Some(comment_id) = comment_id {
        if crate::core::store::comments::get_comment(store, comment_id)?.is_none() {
            return Ok(Some(format!(
                "{name}: this record has no comment for it to hang off"
            )));
        }
    } else if !store.read(|c| exists(c, "items", &text(file, "itemId")))? {
        return Ok(Some(format!(
            "{name}: this record has no item for it to belong to"
        )));
    }
    if store
        .read(|c| repo::attachments::get_attachment(c, &text(file, "id")))?
        .is_some()
    {
        return Ok(None);
    }
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD
        .decode(text(file, "dataBase64"))
        .unwrap_or_default();
    let stored = match files.store_imported(store, &name, field(file, "mimeType").as_str(), &data) {
        Ok(stored) => stored,
        Err(error) => {
            return Ok(Some(format!(
                "{name}: this record could not keep it ({error})"
            )));
        }
    };
    let mut record = stored.as_object().cloned().unwrap_or_default();
    record.insert("id".into(), field(file, "id").clone());
    record.insert("itemId".into(), field(file, "itemId").clone());
    record.insert("commentId".into(), field(file, "commentId").clone());
    crate::core::record::replica::insert_attachments(store, &json!([record]))?;
    Ok(None)
}

/// `tellOfUncarriedTools(context, projectId)`.
fn tell_of_uncarried_tools(store: &Store, project_id: &str) -> Outcome<()> {
    say_uncarried_tools(store, project_id, |uncarried| {
        messages::send_message_to_admins(
            store,
            &json!({
                "recipientId": LOCAL_PERSON_ID,
                "projectId": project_id,
                "source": UNCARRIED_TOOLS_SOURCE,
                "body": uncarried_tools_sentence(uncarried),
            }),
            None,
            None,
        )?;
        Ok(true)
    })
}

/// `uncarriedToolsSentence(uncarried)`.
pub fn uncarried_tools_sentence(uncarried: &[Value]) -> String {
    let mut lines = vec![
        "Some of this project's agents are attached to tools that did not move to the organisation's record with it, so they run without them here and on every desktop:".to_owned(),
        String::new(),
    ];
    for agent in uncarried {
        let mut tools: Vec<String> = rows(agent, "skills")
            .iter()
            .map(|skill| format!("the skill \"{}\"", text(skill, "name")))
            .collect();
        tools.extend(
            rows(agent, "mcpServers")
                .iter()
                .map(|server| format!("the MCP server \"{}\"", text(server, "name"))),
        );
        lines.push(format!(
            "- {}: {}",
            text(agent, "agentName"),
            tools.join(", ")
        ));
    }
    lines.push(String::new());
    lines.push(
        "A move carries the project's own skills and its workspaces'. A global skill or an MCP server reaches the record when the organisation publishes it; then attach it to the agent again."
            .to_owned(),
    );
    lines.join("\n")
}

// ── The tools a move did not carry ───────────────────────────────────

/// `uncarriedKey(projectId)`.
fn uncarried_key(project_id: &str) -> String {
    format!("record.move.uncarriedTools:{project_id}")
}

/// `{ id: string, name: string }[]`.
fn named_list(value: &Value) -> bool {
    value.as_array().is_some_and(|list| {
        list.iter().all(|one| {
            one.is_object() && field(one, "id").is_string() && field(one, "name").is_string()
        })
    })
}

/// `readUncarried(db, projectId)`: `UncarriedSchema`'s parse, `{}` where it fails.
fn read_uncarried(store: &Store, project_id: &str) -> Outcome<Map<String, Value>> {
    let held =
        store.read(|c| repo::settings::get_setting(c, &uncarried_key(project_id), &json!({})))?;
    let Value::Object(held) = held else {
        return Ok(Map::new());
    };
    let mut parsed = Map::new();
    for (agent_id, kept) in held {
        if !kept.is_object()
            || !field(&kept, "agentName").is_string()
            || !named_list(field(&kept, "mcpServers"))
            || !named_list(field(&kept, "skills"))
        {
            return Ok(Map::new());
        }
        // Unknown keys dropped, as zod drops them.
        parsed.insert(
            agent_id,
            json!({
                "agentName": field(&kept, "agentName"),
                "mcpServers": field(&kept, "mcpServers"),
                "skills": field(&kept, "skills"),
            }),
        );
    }
    Ok(parsed)
}

/// `writeUncarried(db, projectId, uncarried)`.
fn write_uncarried(store: &Store, project_id: &str, uncarried: Map<String, Value>) -> Outcome<()> {
    if uncarried.is_empty() {
        repo::settings::clear_setting(store, &uncarried_key(project_id))
    } else {
        repo::settings::set_setting(store, &uncarried_key(project_id), &Value::Object(uncarried))
    }
}

/// `keepUncarried(db, projectId, agent, unarrived)`.
fn keep_uncarried(
    store: &Store,
    project_id: &str,
    agent: &Value,
    unarrived: &Value,
) -> Outcome<()> {
    let mut uncarried = read_uncarried(store, project_id)?;
    let agent_id = text(agent, "id");
    if number(field(unarrived, "missing")) == 0.0 {
        uncarried.remove(&agent_id);
    } else {
        let names = field(agent, "toolNames");
        let named = |id: &Value| {
            let id = id.as_str().unwrap_or_default();
            let name = names
                .get(id)
                .filter(|name| !name.is_null())
                .cloned()
                .unwrap_or_else(|| json!(id));
            json!({ "id": id, "name": name })
        };
        uncarried.insert(
            agent_id,
            json!({
                "agentName": field(agent, "name"),
                "mcpServers": rows(unarrived, "missingMcpServerIds").iter().map(named).collect::<Vec<_>>(),
                "skills": rows(unarrived, "missingSkillIds").iter().map(named).collect::<Vec<_>>(),
            }),
        );
    }
    write_uncarried(store, project_id, uncarried)
}

/// `attachLateTools(db, projectId)`: each tool kept as missing that has since arrived, attached.
fn attach_late_tools(store: &Store, project_id: &str) -> Outcome<()> {
    let mut uncarried = read_uncarried(store, project_id)?;
    let agents: Vec<(String, Value)> = uncarried
        .iter()
        .map(|(id, kept)| (id.clone(), kept.clone()))
        .collect();
    for (agent_id, kept) in agents {
        let ids = |list: &str| -> Value {
            Value::Array(
                rows(&kept, list)
                    .iter()
                    .map(|one| field(one, "id").clone())
                    .collect(),
            )
        };
        let still = crate::core::record::configuration::attach_arrived_tools(
            store,
            &agent_id,
            &ids("mcpServers"),
            &ids("skills"),
        )?;
        let missing: HashSet<String> = rows(&still, "missingMcpServerIds")
            .iter()
            .chain(rows(&still, "missingSkillIds"))
            .filter_map(|id| id.as_str().map(str::to_owned))
            .collect();
        if missing.is_empty() {
            uncarried.remove(&agent_id);
            continue;
        }
        let kept_of = |list: &str| -> Vec<Value> {
            rows(&kept, list)
                .iter()
                .filter(|one| missing.contains(&text(one, "id")))
                .cloned()
                .collect()
        };
        uncarried.insert(
            agent_id,
            json!({
                "agentName": field(&kept, "agentName"),
                "mcpServers": kept_of("mcpServers"),
                "skills": kept_of("skills"),
            }),
        );
    }
    write_uncarried(store, project_id, uncarried)
}

/// `sayUncarriedTools(db, projectId, say)`: once the project is live here, what it still lacks
/// said, and forgotten once said.
pub fn say_uncarried_tools(
    store: &Store,
    project_id: &str,
    say: impl FnOnce(&[Value]) -> Outcome<bool>,
) -> Outcome<()> {
    in_transaction(store, || {
        let project = store.read(|c| {
            first(
                c,
                "SELECT managed_at, adopting_at FROM projects WHERE projects.id = ?1",
                &[bound(project_id)],
            )
        })?;
        let Some(project) = project else {
            return Ok(());
        };
        if js(&project[0]).is_null() || !js(&project[1]).is_null() {
            return Ok(());
        }
        attach_late_tools(store, project_id)?;
        let uncarried: Vec<Value> = read_uncarried(store, project_id)?
            .into_iter()
            .map(|(agent_id, kept)| {
                let mut one = Map::new();
                one.insert("agentId".into(), Value::String(agent_id));
                if let Value::Object(kept) = kept {
                    one.extend(kept);
                }
                Value::Object(one)
            })
            .collect();
        if uncarried.is_empty() {
            return Ok(());
        }
        if say(&uncarried)? {
            repo::settings::clear_setting(store, &uncarried_key(project_id))?;
        }
        Ok(())
    })
}

/// `db.transaction(work)` over calls of the store's own: committed when `work` answers, rolled
/// back when it throws.
fn in_transaction<T>(store: &Store, work: impl FnOnce() -> Outcome<T>) -> Outcome<T> {
    store.begin()?;
    match work() {
        Ok(done) => {
            store.end(true)?;
            Ok(done)
        }
        Err(error) => {
            store.end(false)?;
            Err(error)
        }
    }
}

// ── What the record holds ────────────────────────────────────────────

fn exists(connection: &rusqlite::Connection, table: &str, id: &str) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        &format!("SELECT id FROM {table} WHERE {table}.id = ?1"),
        &[bound(id)],
    )?
    .is_some())
}

/// `hasItem`, `hasRun`, `hasComment`, `hasPipeline`, `hasAgent`, `knownPerson`: the id where this
/// record has the row, else null.
fn held(store: &Store, table: &str, id: &Value) -> Outcome<Value> {
    let Some(id) = id.as_str() else {
        return Ok(Value::Null);
    };
    Ok(if store.read(|c| exists(c, table, id))? {
        json!(id)
    } else {
        Value::Null
    })
}

fn known_person(store: &Store, id: &Value) -> Outcome<Value> {
    held(store, "people", id)
}

fn skip(counts: &mut Value, what: String) {
    if let Some(skipped) = counts["skipped"].as_array_mut() {
        skipped.push(Value::String(what));
    }
}

fn bump(counts: &mut Value, list: &str) {
    let held = number(&counts[list]);
    counts[list] = crate::ported::js::number(held + 1.0);
}

// ── writeAdoptedProject, abandonAdoptedProject, carryKeyCounter ──────

/// `writeAdoptedProject(db, project, ownerId, at, final)`: the project row, live only on the
/// final page; `Err` with the sentence where it is not this owner's to write.
pub fn write_adopted_project(
    store: &Store,
    project: &Value,
    owner_id: &str,
    at: i64,
    last: bool,
) -> Outcome<Result<bool, String>> {
    let project_id = text(project, "id");
    let existing = store.read(|c| {
        first(
            c,
            "SELECT owner_id, managed_at, adopting_at, updated_at FROM projects WHERE projects.id = ?1",
            &[bound(&project_id)],
        )
    })?;
    if let Some(existing) = existing {
        let (owner, managed_at, adopting_at, updated_at) = (
            js(&existing[0]),
            js(&existing[1]),
            js(&existing[2]),
            js(&existing[3]),
        );
        if owner.as_str() != Some(owner_id) {
            return Ok(Err(if owner.is_null() {
                "This record already has a project with that id, and it is not one anybody moved here.".into()
            } else {
                "That project belongs to somebody else on this record.".into()
            }));
        }
        let live = !managed_at.is_null() || last;
        let named = number(field(project, "updatedAt")) >= number(&updated_at);
        store.write(|c| {
            if last && managed_at.is_null() {
                c.execute("UPDATE pipelines SET updated_at = ?1 WHERE pipelines.project_id = ?2", rusqlite::params![at, project_id])?;
                c.execute("UPDATE agents SET updated_at = ?1 WHERE agents.project_id = ?2", rusqlite::params![at, project_id])?;
                c.execute("UPDATE memories SET updated_at = ?1 WHERE memories.project_id = ?2", rusqlite::params![at, project_id])?;
                c.execute("UPDATE skills SET local_changed_at = ?1 WHERE skills.project_id = ?2", rusqlite::params![at, project_id])?;
            }
            let name = if named { Some(text(project, "name")) } else { None };
            if live {
                let managed = if managed_at.is_null() { json!(at) } else { managed_at.clone() };
                c.execute(
                    "UPDATE projects SET name = coalesce(?1, name), managed_at = ?2, adopting_at = NULL, owner_id = ?3, \
                     updated_at = ?4 WHERE projects.id = ?5",
                    rusqlite::params_from_iter([
                        name.map_or(rusqlite::types::Value::Null, rusqlite::types::Value::Text),
                        bind(&managed),
                        bound(owner_id),
                        rusqlite::types::Value::Integer(at),
                        bound(&project_id),
                    ]),
                )?;
            } else {
                let adopting = if adopting_at.is_null() { json!(at) } else { adopting_at.clone() };
                c.execute(
                    "UPDATE projects SET name = coalesce(?1, name), adopting_at = ?2, owner_id = ?3, updated_at = ?4 \
                     WHERE projects.id = ?5",
                    rusqlite::params_from_iter([
                        name.map_or(rusqlite::types::Value::Null, rusqlite::types::Value::Text),
                        bind(&adopting),
                        bound(owner_id),
                        rusqlite::types::Value::Integer(at),
                        bound(&project_id),
                    ]),
                )?;
            }
            Ok(())
        })?;
        return Ok(Ok(false));
    }
    let key_prefix = text(project, "keyPrefix");
    let clash = store.read(|c| {
        first(
            c,
            "SELECT id FROM projects WHERE projects.key_prefix = ?1",
            &[bound(&key_prefix)],
        )
    })?;
    if clash.is_some() {
        return Ok(Err(format!(
            "This record already has a project using the key prefix \"{key_prefix}\", and two projects cannot share one — \
             their item numbering would interleave. Rename the prefix on one of them and move the project again."
        )));
    }
    store.write(|c| {
        c.execute(
            "INSERT INTO projects (id, name, key_prefix, managed_at, kept_local_at, adopting_at, owner_id, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8)",
            rusqlite::params_from_iter([
                bound(&project_id),
                bind(field(project, "name")),
                bound(&key_prefix),
                if last { rusqlite::types::Value::Integer(at) } else { rusqlite::types::Value::Null },
                if last { rusqlite::types::Value::Null } else { rusqlite::types::Value::Integer(at) },
                bound(owner_id),
                bind(field(project, "createdAt")),
                rusqlite::types::Value::Integer(at),
            ]),
        )?;
        Ok(())
    })?;
    Ok(Ok(true))
}

/// `abandonAdoptedProject(db, projectId, ownerId)`: how many items it removed, or why not.
pub fn abandon_adopted_project(
    store: &Store,
    project_id: &str,
    owner_id: &str,
) -> Outcome<Result<usize, String>> {
    let existing = store.read(|c| {
        first(
            c,
            "SELECT owner_id, adopting_at FROM projects WHERE projects.id = ?1",
            &[bound(project_id)],
        )
    })?;
    let Some(existing) = existing else {
        return Ok(Ok(0));
    };
    if js(&existing[0]).as_str() != Some(owner_id) {
        return Ok(Err(
            "That project belongs to somebody else on this record.".into()
        ));
    }
    if js(&existing[1]).is_null() {
        return Ok(Err(
            "That project finished moving here, so there is nothing half-written to take back."
                .into(),
        ));
    }
    let mut removed = 0;
    loop {
        let next = store.read(|c| {
            first(
                c,
                "SELECT id FROM items WHERE items.project_id = ?1",
                &[bound(project_id)],
            )
        })?;
        let Some(next) = next else {
            break;
        };
        let id = crate::core::store::sql::text(&next[0]).unwrap_or_default();
        let replica = store.is_replica(Some(&id));
        let now = store.now();
        removed += store
            .write(|c| crate::core::channels::removals::delete_item_rows(c, replica, now, &id))?
            .len();
    }
    // Each statement on its own, as the TypeScript runs them outside a transaction: one refused
    // by a foreign key leaves what went before it gone. The steps go before `entry_step_id` is
    // cleared, which references them, so a pipeline that arrived refuses here, as the
    // TypeScript's does (a ticket; rust/CORE.md, "Where W8 stands (LB-1)").
    let at = store.now();
    store.write(|c| c.execute("DELETE FROM jobs WHERE jobs.project_id = ?1", [project_id]))?;
    store.write(|c| drop_webhook_waivers(c, at))?;
    for statement in [
        "DELETE FROM step_routes WHERE step_routes.pipeline_id IN (SELECT pipelines.id FROM pipelines WHERE pipelines.project_id = ?1)",
        "DELETE FROM pipeline_steps WHERE pipeline_steps.pipeline_id IN (SELECT pipelines.id FROM pipelines WHERE pipelines.project_id = ?1)",
        "UPDATE pipelines SET entry_step_id = NULL WHERE pipelines.project_id = ?1",
        "DELETE FROM pipelines WHERE pipelines.project_id = ?1",
        "DELETE FROM item_types WHERE item_types.project_id = ?1",
        "DELETE FROM agents WHERE agents.project_id = ?1",
        "DELETE FROM memories WHERE memories.project_id = ?1",
        "DELETE FROM skills WHERE (skills.project_id = ?1 AND skills.scope <> 'global')",
    ] {
        store.write(|c| c.execute(statement, [project_id]))?;
    }
    repo::settings::clear_setting(store, &uncarried_key(project_id))?;
    store.write(|c| c.execute("DELETE FROM projects WHERE projects.id = ?1", [project_id]))?;
    Ok(Ok(removed))
}

/// `dropWebhookWaiversWithoutEntry(db, at)`: a pipeline no longer named by a live webhook job
/// stops waiving the person's watch over what arrives on it.
fn drop_webhook_waivers(connection: &rusqlite::Connection, at: i64) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE pipelines SET webhook_unattended = 0, updated_at = ?1 WHERE pipelines.webhook_unattended = 1 \
         AND NOT EXISTS (SELECT 1 FROM jobs WHERE jobs.pipeline_id = pipelines.id AND jobs.deleted_at IS NULL \
         AND json_extract(jobs.trigger, '$.kind') = 'webhook')",
        [at],
    )?;
    Ok(())
}

/// `carryKeyCounter(db, keyPrefix, nextValue)`: the record's counter for the prefix, never set back.
pub fn carry_key_counter(store: &Store, key_prefix: &str, next_value: &Value) -> Outcome<()> {
    store.write(|c| {
        c.execute(
            "INSERT INTO key_counters (prefix, next_value) VALUES (?1, ?2) ON CONFLICT (prefix) DO UPDATE SET \
             next_value = max(key_counters.next_value, excluded.next_value)",
            rusqlite::params_from_iter([bound(key_prefix), bind(next_value)]),
        )?;
        Ok(())
    })
}

// ── writeAdoptedPage ────────────────────────────────────────────────

/// `writeAdoptedPage(db, project, page, deviceId)`: one page, in one transaction, in the schema's
/// dependency order; what it took, counted as the moving machine counts what it sent.
pub fn write_adopted_page(
    store: &Store,
    project: &Value,
    page: &Value,
    device_id: &str,
) -> Outcome<Value> {
    let mut counts = Value::Object(empty_counts());
    in_transaction(store, || {
        let project_id = text(project, "id");
        write_item_types(store, &project_id, page, &mut counts)?;
        write_pipelines(store, project, page, device_id, &mut counts)?;
        write_skills(store, &project_id, page, &mut counts)?;
        write_agents(store, &project_id, page, &mut counts)?;
        write_items(store, &project_id, page, &mut counts)?;
        write_runs(store, page, device_id, &mut counts)?;
        write_threads(store, page, device_id, &mut counts)?;
        write_jobs(store, &project_id, page, &mut counts)?;
        write_extensions(store, page, &mut counts)?;
        write_memories(store, &project_id, page, &mut counts)?;
        write_graph(store, &project_id, page, &mut counts)?;
        Ok(())
    })?;
    Ok(counts)
}

fn write_item_types(
    store: &Store,
    project_id: &str,
    page: &Value,
    counts: &mut Value,
) -> Outcome<()> {
    for kind in rows(page, "itemTypes") {
        bump(counts, "itemTypes");
        store.write(|c| {
            c.execute(
                "INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, \
                 created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) ON CONFLICT (id) DO UPDATE SET \
                 label = ?5, plural = ?6, container = ?7, spec_shape = ?8, action_overrides = ?9",
                rusqlite::params_from_iter([
                    bind(field(kind, "id")),
                    bound(project_id),
                    bind(field(kind, "packSlug")),
                    bind(field(kind, "slug")),
                    bind(field(kind, "label")),
                    bind(field(kind, "plural")),
                    bind(field(kind, "container")),
                    json_text(field(kind, "specShape")),
                    json_text(field(kind, "actionOverrides")),
                    bind(field(kind, "createdAt")),
                    bind(field(kind, "updatedAt")),
                ]),
            )?;
            Ok(())
        })?;
    }
    Ok(())
}

fn write_pipelines(
    store: &Store,
    project: &Value,
    page: &Value,
    device_id: &str,
    counts: &mut Value,
) -> Outcome<()> {
    let project_id = text(project, "id");
    for pipeline in rows(page, "pipelines") {
        let pipeline_id = text(pipeline, "id");
        let name = text(pipeline, "name");
        let here = store
            .read(|c| {
                first(
                    c,
                    "SELECT project_id FROM pipelines WHERE pipelines.id = ?1",
                    &[bound(&pipeline_id)],
                )
            })?
            .map(|row| js(&row[0]));
        if let Some(here) = &here
            && !here.is_null()
            && here.as_str() != Some(project_id.as_str())
        {
            skip(
                counts,
                format!("\"{name}\" is another project's graph on this record"),
            );
            continue;
        }
        let shared = match &here {
            None => field(pipeline, "projectId").is_null(),
            Some(here) => here.is_null(),
        };
        if shared && here.is_some() {
            bump(counts, "pipelines");
            for step in rows(pipeline, "steps") {
                if store.read(|c| exists(c, "pipeline_steps", &text(step, "id")))? {
                    bump(counts, "steps");
                } else {
                    skip(
                        counts,
                        format!(
                            "this record's shared \"{name}\" has no step \"{}\", and a move may not change a shared graph",
                            text(step, "id")
                        ),
                    );
                }
            }
            for route in rows(pipeline, "routes") {
                if store.read(|c| exists(c, "step_routes", &text(route, "id")))? {
                    bump(counts, "routes");
                } else {
                    skip(
                        counts,
                        format!(
                            "this record's shared \"{name}\" does not have one of its routes, and a move may not change a shared graph"
                        ),
                    );
                }
            }
            continue;
        }

        bump(counts, "pipelines");
        let trial = crate::core::record::replica::trial_columns(field(pipeline, "trial"));
        store.write(|c| {
            let mut parameters = vec![
                bound(&pipeline_id),
                if shared { rusqlite::types::Value::Null } else { bound(&project_id) },
                bind(field(pipeline, "name")),
                bind(field(pipeline, "icon")),
                bind(field(pipeline, "position")),
                json_text(field(pipeline, "previewItem")),
            ];
            parameters.extend(trial.iter().cloned());
            parameters.extend([
                json_text(field(pipeline, "entryRules")),
                bind(field(pipeline, "archivedAt")),
                bind(field(pipeline, "updatedAt")),
            ]);
            c.execute(
                "INSERT INTO pipelines (id, project_id, name, icon, entry_step_id, position, preview_item, trial_at, \
                 trial_conversation_id, trial_target_pipeline_id, trial_plan, trial_step_sources, trial_actions, entry_rules, \
                 archived_at, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?15) \
                 ON CONFLICT (id) DO UPDATE SET \
                 name = case when excluded.updated_at >= pipelines.updated_at then excluded.name else pipelines.name end, \
                 icon = case when excluded.updated_at >= pipelines.updated_at then excluded.icon else pipelines.icon end, \
                 position = case when excluded.updated_at >= pipelines.updated_at then excluded.position else pipelines.position end, \
                 archived_at = case when excluded.updated_at >= pipelines.updated_at then excluded.archived_at else pipelines.archived_at end, \
                 trial_plan = case when excluded.updated_at >= pipelines.updated_at then excluded.trial_plan else pipelines.trial_plan end, \
                 trial_actions = case when excluded.updated_at >= pipelines.updated_at then excluded.trial_actions else pipelines.trial_actions end, \
                 entry_rules = case when excluded.updated_at >= pipelines.updated_at then excluded.entry_rules else pipelines.entry_rules end, \
                 updated_at = max(excluded.updated_at, pipelines.updated_at)",
                rusqlite::params_from_iter(parameters),
            )?;
            Ok(())
        })?;

        let moved_agents = bind_moved_steps(store, project, pipeline, device_id)?;
        for step in rows(pipeline, "steps") {
            bump(counts, "steps");
            let step_id = text(step, "id");
            let agent_id = moved_agents
                .iter()
                .find(|(id, _)| *id == step_id)
                .map_or_else(
                    || field(step, "agentId").clone(),
                    |(_, agent)| agent.clone(),
                );
            let owner = known_person(store, field(step, "ownerPersonId"))?;
            let watch = crate::core::record::replica::watch_columns(field(step, "watch"));
            store.write(|c| {
                let mut parameters = vec![
                    bound(&step_id),
                    bound(&pipeline_id),
                    bind(field(step, "position")),
                    bind(field(step, "name")),
                    bind(field(step, "type")),
                    bind(&agent_id),
                    bind(field(step, "entryAction")),
                    bind(field(step, "instructionsSummary")),
                    bind(field(step, "isTerminal")),
                    bind(field(step, "planMode")),
                    bind(field(step, "workspaceMode")),
                    bind(field(step, "offBoard")),
                    json_text(field(step, "inputs")),
                    bind(field(step, "timeoutMs")),
                ];
                parameters.extend(watch.iter().cloned());
                parameters.extend([
                    bind(&owner),
                    bind(field(step, "ownerGroupId")),
                    json_text(field(step, "results")),
                    bind(field(step, "moduleVersion")),
                    json_text(field(step, "brief")),
                ]);
                c.execute(
                    "INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, instructions_summary, \
                     is_terminal, plan_mode, workspace_mode, workspace_id, off_board, inputs, timeout_ms, watch_every_minutes, \
                     watch_give_up_hours, watch_never_gives_up, owner_person_id, owner_group_id, results, module_version, brief) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22) \
                     ON CONFLICT (id) DO UPDATE SET position = ?3, name = ?4, type = ?5, agent_id = ?6, entry_action = ?7, \
                     instructions_summary = ?8, is_terminal = ?9, plan_mode = ?10, workspace_mode = ?11, off_board = ?12, inputs = ?13, \
                     timeout_ms = ?14, watch_every_minutes = ?15, watch_give_up_hours = ?16, watch_never_gives_up = ?17, \
                     owner_person_id = ?18, owner_group_id = ?19, results = ?20, module_version = ?21, brief = ?22",
                    rusqlite::params_from_iter(parameters),
                )?;
                Ok(())
            })?;
        }

        let kept_routes: HashSet<String> = rows(pipeline, "routes")
            .iter()
            .map(|route| text(route, "id"))
            .collect();
        store.write(|c| {
            let here = crate::core::store::sql::all(
                c,
                "SELECT id FROM step_routes WHERE step_routes.pipeline_id = ?1",
                &[bound(&pipeline_id)],
            )?;
            for row in here {
                let id = crate::core::store::sql::text(&row[0]).unwrap_or_default();
                if !kept_routes.contains(&id) {
                    c.execute("DELETE FROM step_routes WHERE step_routes.id = ?1", [&id])?;
                }
            }
            Ok(())
        })?;
        for route in rows(pipeline, "routes") {
            bump(counts, "routes");
            store.write(|c| {
                c.execute(
                    "INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT (id) DO UPDATE SET result_key = ?4, label = ?5, \
                     tone = ?6, target = ?7, position = ?8, traversal_limit = ?9",
                    rusqlite::params_from_iter([
                        bind(field(route, "id")),
                        bound(&pipeline_id),
                        bind(field(route, "fromStepId")),
                        bind(field(route, "resultKey")),
                        bind(field(route, "label")),
                        bind(field(route, "tone")),
                        bind(field(route, "target")),
                        bind(field(route, "position")),
                        bind(field(route, "traversalLimit")),
                    ]),
                )?;
                Ok(())
            })?;
        }

        let kept_steps: HashSet<String> = rows(pipeline, "steps")
            .iter()
            .map(|step| text(step, "id"))
            .collect();
        let here_steps = store.read(|c| {
            crate::core::store::sql::all(
                c,
                "SELECT id FROM pipeline_steps WHERE pipeline_steps.pipeline_id = ?1",
                &[bound(&pipeline_id)],
            )
        })?;
        for row in here_steps {
            let id = crate::core::store::sql::text(&row[0]).unwrap_or_default();
            if kept_steps.contains(&id) {
                continue;
            }
            let occupied = store.read(|c| {
                first(
                    c,
                    "SELECT id FROM items WHERE items.step_id = ?1",
                    &[bound(&id)],
                )
            })?;
            if occupied.is_some() {
                skip(
                    counts,
                    format!(
                        "the step \"{id}\" is no longer on \"{name}\" but this record still has work sitting on it"
                    ),
                );
                continue;
            }
            store.write(|c| {
                c.execute(
                    "DELETE FROM step_routes WHERE step_routes.from_step_id = ?1",
                    [&id],
                )?;
                c.execute(
                    "DELETE FROM pipeline_steps WHERE pipeline_steps.id = ?1",
                    [&id],
                )?;
                Ok(())
            })?;
        }

        if !field(pipeline, "entryStepId").is_null() {
            store.write(|c| {
                c.execute(
                    "UPDATE pipelines SET entry_step_id = ?1 WHERE pipelines.id = ?2",
                    rusqlite::params_from_iter([
                        bind(field(pipeline, "entryStepId")),
                        bound(&pipeline_id),
                    ]),
                )
            })?;
        }

        write_arrived_origin(store, &pipeline_id, field(pipeline, "origin"))?;
    }
    Ok(())
}

/// `bindMovedSteps(db, project, pipeline, deviceId)`: each agent step that named an agent of
/// another project's, or none this record has, bound to the record's agent of the same kind for
/// this project, and the person moving it told so, once per step.
fn bind_moved_steps(
    store: &Store,
    project: &Value,
    pipeline: &Value,
    device_id: &str,
) -> Outcome<Vec<(String, Value)>> {
    let mut bound_steps = Vec::new();
    let agents_here = store.read(repo::agents::list_agents)?;
    let recipient = store
        .read(|c| crate::core::channels::identity::people::get_device(c, device_id))?
        .map_or(Value::Null, |device| field(&device, "personId").clone());
    let project_id = text(project, "id");
    let project_name = text(project, "name");
    let pipeline_name = text(pipeline, "name");
    for step in rows(pipeline, "steps") {
        let Some(agent_id) = field(step, "agentId").as_str() else {
            continue;
        };
        if field(step, "type") != "agent" {
            continue;
        }
        let Some(sent) = field(pipeline, "stepAgents").get(agent_id) else {
            continue;
        };
        if !field(sent, "projectId").is_null() {
            continue;
        }
        let here = agents_here
            .iter()
            .find(|agent| field(agent, "id") == agent_id);
        if here.is_some_and(|agent| field(agent, "projectId").is_null()) {
            continue;
        }
        let chosen = desktop_stepagents_rs::port::agent_for_kind(
            Value::Array(agents_here.clone()),
            field(sent, "kind").clone(),
            json!(project_id),
            eo_js::undefined_value(),
        )
        .map_err(Thrown)?;
        let step_id = text(step, "id");
        bound_steps.push((
            step_id.clone(),
            chosen
                .as_ref()
                .map_or(Value::Null, |agent| field(agent, "id").clone()),
        ));
        if recipient.is_null()
            || messages::open_message_about(store, STEP_AGENT_BOUND_ON_MOVE, &step_id)?.is_some()
        {
            continue;
        }
        let step_name = text(step, "name");
        let sent_name = text(sent, "name");
        let kind = text(sent, "kind");
        let body = match &chosen {
            None => format!(
                "\"{step_name}\" on the \"{pipeline_name}\" pipeline named {sent_name}, a \"{kind}\" agent this record does not have, \
                 and the record has no \"{kind}\" agent for {project_name}. So the step names no agent, and its work waits there: \
                 choose an agent on the step."
            ),
            Some(chosen) => format!(
                "\"{step_name}\" on the \"{pipeline_name}\" pipeline named {sent_name}, a \"{kind}\" agent this record does not have, \
                 so it now runs **{}**, the record's \"{kind}\" agent for {project_name}. To have another agent run it, choose that \
                 agent on the step.",
                text(chosen, "name")
            ),
        };
        messages::insert_message(
            store,
            &json!({
                "recipientId": recipient,
                "projectId": project_id,
                "source": STEP_AGENT_BOUND_ON_MOVE,
                "subject": step_id,
                "body": body,
            }),
            None,
            None,
        )?;
    }
    Ok(bound_steps)
}

/// `writeArrivedOrigin(db, pipelineId, origin)`: the template a pipeline came from, where the
/// base it carries is that template's document.
fn write_arrived_origin(store: &Store, pipeline_id: &str, origin: &Value) -> Outcome<()> {
    if origin.is_null() {
        return Ok(());
    }
    let Some(base) = crate::core::boot::templates::export::pipeline_export(field(origin, "base"))
    else {
        return Ok(());
    };
    let template = field(&base, "template");
    if !template.is_object() {
        return Ok(());
    }
    if field(template, "slug") != field(origin, "slug")
        || field(template, "version") != field(origin, "version")
    {
        return Ok(());
    }
    let step_ids = field(origin, "stepIds")
        .as_object()
        .cloned()
        .unwrap_or_default();
    let writer = std::sync::Arc::clone(store.writer());
    store.write(|c| {
        crate::core::boot::templates::origins::record_pipeline_origin(
            c,
            &writer,
            pipeline_id,
            &base,
            &step_ids,
            Some(field(origin, "baseMovedAt").clone()),
        )?;
        let applied = field(origin, "applied");
        if !applied.is_null() {
            c.execute(
                "UPDATE pipelines SET template_applied = ?2 WHERE pipelines.id = ?1",
                rusqlite::params_from_iter([bound(pipeline_id), json_text(applied)]),
            )?;
        }
        Ok(())
    })
}

fn write_skills(store: &Store, project_id: &str, page: &Value, counts: &mut Value) -> Outcome<()> {
    let skills = rows(page, "skills");
    for skill in skills {
        let slug = text(skill, "slug");
        let scope = field(skill, "scope");
        let scope_kind = field(scope, "kind").as_str().unwrap_or_default();
        if scope_kind == "global" {
            skip(
                counts,
                format!(
                    "the skill \"{slug}\" is global, and a move carries only a project's own skills"
                ),
            );
            continue;
        }
        if field(skill, "projectId").as_str() != Some(project_id)
            || (scope_kind == "project" && field(scope, "projectId").as_str() != Some(project_id))
        {
            skip(counts, format!("the skill \"{slug}\" is another project's"));
            continue;
        }
        let id = text(skill, "id");
        let here = store.read(|c| repo::skills::skill_owner(c, &id))?;
        if let Some(here) = &here
            && (field(here, "scope") == "global"
                || field(here, "projectId").as_str() != Some(project_id))
        {
            let whose = if field(here, "scope") == "global" {
                "a global skill"
            } else {
                "another project's skill"
            };
            skip(
                counts,
                format!("the skill \"{slug}\" is {whose} on this record"),
            );
            continue;
        }
        let named = store.read(|c| repo::skills::get_skill_by_slug(c, &slug))?;
        if named.is_some_and(|named| field(&named, "id").as_str() != Some(id.as_str())) {
            skip(
                counts,
                format!(
                    "this record already has a skill called \"{slug}\"; rename the project's skill and move it again"
                ),
            );
            continue;
        }
        if let Some(here) = &here
            && number(field(here, "updatedAt")) > number(field(skill, "updatedAt"))
        {
            bump(counts, "skills");
            continue;
        }
        let writer = std::sync::Arc::clone(store.writer());
        let now = store.now();
        let written = store.write(|c| {
            crate::core::record::replica_catalogues::write_moved_skill(
                &writer, c, skill, project_id, now,
            )
        })?;
        if let Err(problem) = written {
            skip(counts, problem);
            continue;
        }
        bump(counts, "skills");
    }
    if !skills.is_empty() {
        attach_late_tools(store, project_id)?;
    }
    Ok(())
}

fn write_agents(store: &Store, project_id: &str, page: &Value, counts: &mut Value) -> Outcome<()> {
    for agent in rows(page, "agents") {
        let name = text(agent, "name");
        if field(agent, "role") == SYSTEM_ROLE {
            skip(
                counts,
                format!(
                    "the agent \"{name}\" is a system agent, and a system agent cannot belong to a project"
                ),
            );
            continue;
        }
        let id = text(agent, "id");
        let here = store.read(|c| {
            first(
                c,
                "SELECT project_id, updated_at FROM agents WHERE agents.id = ?1",
                &[bound(&id)],
            )
        })?;
        if let Some(here) = &here
            && js(&here[0]).as_str() != Some(project_id)
        {
            let whose = if js(&here[0]).is_null() {
                "a global agent"
            } else {
                "another project's agent"
            };
            skip(
                counts,
                format!("the agent \"{name}\" is {whose} on this record"),
            );
            continue;
        }
        bump(counts, "agents");
        if let Some(here) = &here
            && number(&js(&here[1])) > number(field(agent, "updatedAt"))
        {
            continue;
        }
        let provider = match field(agent, "recommendedProvider") {
            Value::Null => json!(UNBOUND_BACKEND),
            provider => provider.clone(),
        };
        let at = store.now();
        let unarrived = store.write(|c| {
            c.execute(
                "INSERT INTO agents (id, name, role, provider, model, instructions, prompt_hash, config, enabled, archived_at, \
                 deleted_at, project_id, updated_at, revision) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
                 ON CONFLICT (id) DO UPDATE SET name = ?2, role = ?3, provider = ?4, model = ?5, instructions = ?6, \
                 prompt_hash = NULL, config = ?7, enabled = ?8, archived_at = ?9, deleted_at = ?10, project_id = ?11, \
                 updated_at = ?12, revision = ?13",
                rusqlite::params_from_iter([
                    bound(&id),
                    bind(field(agent, "name")),
                    bind(field(agent, "role")),
                    bind(&provider),
                    bind(field(agent, "recommendedModel")),
                    bind(field(agent, "instructions")),
                    json_text(field(agent, "config")),
                    bind(field(agent, "enabled")),
                    bind(field(agent, "archivedAt")),
                    bind(field(agent, "deletedAt")),
                    bound(project_id),
                    bind(field(agent, "updatedAt")),
                    bind(field(agent, "revision")),
                ]),
            )?;
            crate::core::record::configuration::replace_replica_attachments(c, agent, at)
        })?;
        let unarrived = if field(agent, "deletedAt").is_null() {
            unarrived
        } else {
            json!({ "missingMcpServerIds": [], "missingSkillIds": [], "missing": 0 })
        };
        keep_uncarried(store, project_id, agent, &unarrived)?;
    }
    Ok(())
}

fn write_items(store: &Store, project_id: &str, page: &Value, counts: &mut Value) -> Outcome<()> {
    for item in rows(page, "items") {
        let key = text(item, "key");
        if !store.read(|c| exists(c, "item_types", &text(item, "typeId")))? {
            skip(
                counts,
                format!(
                    "{key}: this record has no item type \"{}\"",
                    text(item, "typeSlug")
                ),
            );
            continue;
        }
        if let Some(step_id) = field(item, "stepId").as_str()
            && !store.read(|c| exists(c, "pipeline_steps", step_id))?
        {
            skip(
                counts,
                format!("{key}: this record has no step \"{step_id}\""),
            );
            continue;
        }
        bump(counts, "items");
        let parent = held(store, "items", field(item, "parentId"))?;
        let created_by = known_person(store, field(item, "createdBy"))?;
        let assignee = known_person(store, field(item, "assigneeId"))?;
        store.write(|c| {
            c.execute(
                "INSERT INTO items (id, key, type_id, parent_id, workspace_id, project_id, title, body, spec, pipeline_id, step_id, \
                 priority, archived_at, held_at, preview_at, trial_at, created_by, assignee_id, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19) \
                 ON CONFLICT DO NOTHING",
                rusqlite::params_from_iter([
                    bind(field(item, "id")),
                    bind(field(item, "key")),
                    bind(field(item, "typeId")),
                    bind(&parent),
                    bound(project_id),
                    bind(field(item, "title")),
                    bind(field(item, "body")),
                    json_text(field(item, "spec")),
                    bind(field(item, "pipelineId")),
                    bind(field(item, "stepId")),
                    bind(field(item, "priority")),
                    bind(field(item, "archivedAt")),
                    bind(field(item, "heldAt")),
                    bind(field(item, "previewAt")),
                    bind(field(item, "trialAt")),
                    bind(&created_by),
                    bind(&assignee),
                    bind(field(item, "createdAt")),
                    bind(field(item, "updatedAt")),
                ]),
            )?;
            // `updateAdoptedItem`: a row already here takes the moved one's fields where the
            // moved one is newer. The spec goes in as `JSON.stringify(spec ?? null)`.
            c.execute(
                "UPDATE items SET \
                 key = case when ?1 >= items.updated_at then ?2 else items.key end, \
                 title = case when ?1 >= items.updated_at then ?3 else items.title end, \
                 body = case when ?1 >= items.updated_at then ?4 else items.body end, \
                 spec = case when ?1 >= items.updated_at then ?5 else items.spec end, \
                 priority = case when ?1 >= items.updated_at then ?6 else items.priority end, \
                 archived_at = case when ?1 >= items.updated_at then ?7 else items.archived_at end, \
                 held_at = case when ?1 >= items.updated_at then ?8 else items.held_at end, \
                 preview_at = case when ?1 >= items.updated_at then ?9 else items.preview_at end, \
                 trial_at = case when ?1 >= items.updated_at then ?10 else items.trial_at end, \
                 parent_id = case when ?1 >= items.updated_at then ?11 else items.parent_id end, \
                 created_by = case when ?1 >= items.updated_at then ?12 else items.created_by end, \
                 assignee_id = case when ?1 >= items.updated_at then ?13 else items.assignee_id end, \
                 updated_at = max(?1, items.updated_at) WHERE items.id = ?14",
                rusqlite::params_from_iter([
                    bind(field(item, "updatedAt")),
                    bind(field(item, "key")),
                    bind(field(item, "title")),
                    bind(field(item, "body")),
                    rusqlite::types::Value::Text(crate::ported::agents_writes::js_stringify(field(item, "spec"))),
                    bind(field(item, "priority")),
                    bind(field(item, "archivedAt")),
                    bind(field(item, "heldAt")),
                    bind(field(item, "previewAt")),
                    bind(field(item, "trialAt")),
                    bind(&parent),
                    bind(&created_by),
                    bind(&assignee),
                    bind(field(item, "id")),
                ]),
            )?;
            crate::core::record::replica::keep_arrived_origin(c, field(item, "id"), field(item, "origin"))
        })?;
    }
    Ok(())
}

fn write_runs(store: &Store, page: &Value, device_id: &str, counts: &mut Value) -> Outcome<()> {
    for run in rows(page, "runs") {
        if held(store, "items", field(run, "itemId"))?.is_null() {
            skip(
                counts,
                format!("run {}: this record has no such item", text(run, "runId")),
            );
            continue;
        }
        bump(counts, "runs");
        let agent = held(store, "agents", field(run, "agentId"))?;
        store.write(|c| {
            c.execute(
                "INSERT INTO runs (id, item_id, agent_id, action, step_id, status, attempt, initiation_id, interruption, result, \
                 verification, checks, error, tokens_in, tokens_out, cache_read_tokens, cache_write_tokens, turns, turns_scope, \
                 cost_cents, started_at, ended_at, dry_run, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, \
                 ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24) ON CONFLICT (id) DO UPDATE SET \
                 status = case when excluded.updated_at >= runs.updated_at then excluded.status else runs.status end, \
                 result = case when excluded.updated_at >= runs.updated_at then excluded.result else runs.result end, \
                 checks = case when excluded.updated_at >= runs.updated_at then excluded.checks else runs.checks end, \
                 verification = case when excluded.updated_at >= runs.updated_at then excluded.verification else runs.verification end, \
                 error = case when excluded.updated_at >= runs.updated_at then excluded.error else runs.error end, \
                 ended_at = case when excluded.updated_at >= runs.updated_at then excluded.ended_at else runs.ended_at end, \
                 cost_cents = case when excluded.updated_at >= runs.updated_at then excluded.cost_cents else runs.cost_cents end, \
                 updated_at = max(excluded.updated_at, runs.updated_at)",
                rusqlite::params_from_iter([
                    bind(field(run, "runId")),
                    bind(field(run, "itemId")),
                    bind(&agent),
                    bind(field(run, "action")),
                    bind(field(run, "stepId")),
                    bind(field(run, "status")),
                    bind(field(run, "attempt")),
                    bind(field(run, "initiationId")),
                    bind(field(run, "interruption")),
                    json_text(field(run, "result")),
                    json_text(field(run, "verification")),
                    json_text(field(run, "checks")),
                    bind(field(run, "error")),
                    bind(field(run, "tokensIn")),
                    bind(field(run, "tokensOut")),
                    bind(field(run, "cacheReadTokens")),
                    bind(field(run, "cacheWriteTokens")),
                    bind(field(run, "turns")),
                    bind(field(run, "turnsScope")),
                    bind(field(run, "costCents")),
                    bind(field(run, "startedAt")),
                    bind(field(run, "endedAt")),
                    bind(field(run, "dryRun")),
                    bind(field(run, "updatedAt")),
                ]),
            )?;
            Ok(())
        })?;
    }
    for batch in rows(page, "runEvents") {
        let run_id = text(batch, "runId");
        if !store.read(|c| exists(c, "runs", &run_id))? {
            skip(
                counts,
                format!("transcript of run {run_id}: this record has no such run"),
            );
            continue;
        }
        for event in rows(batch, "events") {
            bump(counts, "runEvents");
            store.write(|c| {
                c.execute(
                    "INSERT INTO run_events (run_id, seq, ts, type, payload, device_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                     ON CONFLICT DO NOTHING",
                    rusqlite::params_from_iter([
                        bound(&run_id),
                        bind(field(event, "seq")),
                        bind(field(event, "ts")),
                        bind(field(event, "type")),
                        json_text(field(event, "payload")),
                        bound(device_id),
                    ]),
                )?;
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// The moves, the thread and its mentions.
fn write_threads(store: &Store, page: &Value, device_id: &str, counts: &mut Value) -> Outcome<()> {
    for one in rows(page, "transitions") {
        if held(store, "items", field(one, "itemId"))?.is_null() {
            skip(
                counts,
                format!("move {}: this record has no such item", text(one, "id")),
            );
            continue;
        }
        bump(counts, "transitions");
        let run = held(store, "runs", field(one, "runId"))?;
        let device = match field(one, "deviceId") {
            Value::Null => json!(device_id),
            device => device.clone(),
        };
        store.write(|c| {
            c.execute(
                "INSERT INTO transitions (id, device_id, item_id, from_step_id, to_step_id, actor, run_id, reason, result_key, \
                 from_pipeline_version_id, ts) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) ON CONFLICT DO NOTHING",
                rusqlite::params_from_iter([
                    bind(field(one, "id")),
                    bind(&device),
                    bind(field(one, "itemId")),
                    bind(field(one, "fromStepId")),
                    bind(field(one, "toStepId")),
                    bind(field(one, "actor")),
                    bind(&run),
                    bind(field(one, "reason")),
                    bind(field(one, "resultKey")),
                    bind(field(one, "fromPipelineVersionId")),
                    bind(field(one, "ts")),
                ]),
            )?;
            Ok(())
        })?;
    }

    for comment in rows(page, "comments") {
        if held(store, "items", field(comment, "itemId"))?.is_null() {
            skip(
                counts,
                format!(
                    "comment {}: this record has no such item",
                    text(comment, "commentId")
                ),
            );
            continue;
        }
        bump(counts, "comments");
        let run = held(store, "runs", field(comment, "runId"))?;
        let parent = held(store, "comments", field(comment, "parentId"))?;
        store.write(|c| {
            c.execute(
                "INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, \
                 pinned, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) ON CONFLICT (id) DO UPDATE SET \
                 pinned = ?11",
                rusqlite::params_from_iter([
                    bind(field(comment, "commentId")),
                    bind(field(comment, "itemId")),
                    bind(field(comment, "authorType")),
                    bind(field(comment, "authorId")),
                    bind(&run),
                    bind(&parent),
                    bind(field(comment, "body")),
                    bind(field(comment, "kindOfComment")),
                    json_text(field(comment, "options")),
                    json_text(field(comment, "attachments")),
                    bind(field(comment, "pinned")),
                    bind(field(comment, "createdAt")),
                ]),
            )?;
            Ok(())
        })?;
    }

    for mention in rows(page, "mentions") {
        if held(store, "comments", field(mention, "commentId"))?.is_null() {
            skip(
                counts,
                "a mention on a comment this record does not have".into(),
            );
            continue;
        }
        let addressed_by = field(mention, "addressedBy");
        if !addressed_by.is_null() && held(store, "comments", addressed_by)?.is_null() {
            skip(
                counts,
                "a mention answered by a comment this record does not have".into(),
            );
            continue;
        }
        bump(counts, "mentions");
        let target = if field(mention, "targetType") == "agent" {
            field(mention, "targetId").clone()
        } else {
            known_person(store, field(mention, "targetId"))?
        };
        store.write(|c| {
            c.execute(
                "INSERT INTO comment_mentions (comment_id, target_type, target_id, status, addressed_by) VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (comment_id, target_type, target_id) DO UPDATE SET status = ?4, addressed_by = ?5",
                rusqlite::params_from_iter([
                    bind(field(mention, "commentId")),
                    bind(field(mention, "targetType")),
                    bind(&target),
                    bind(field(mention, "status")),
                    bind(addressed_by),
                ]),
            )?;
            Ok(())
        })?;
    }
    Ok(())
}

fn write_jobs(store: &Store, project_id: &str, page: &Value, counts: &mut Value) -> Outcome<()> {
    let jobs = rows(page, "jobs");
    for job in jobs {
        let owner = known_person(store, field(job, "ownerId"))?;
        if owner.is_null() {
            skip(
                counts,
                format!(
                    "job \"{}\": this record has no row for its owner",
                    text(job, "name")
                ),
            );
            continue;
        }
        bump(counts, "jobs");
        let pipeline = held(store, "pipelines", field(job, "pipelineId"))?;
        store.write(|c| {
            c.execute(
                "INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, template, owner_id, paused_at, paused_reason, \
                 budget_per_occurrence_cents, max_items_per_hour, deleted_at, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) ON CONFLICT (id) DO UPDATE SET \
                 name = case when excluded.updated_at >= jobs.updated_at then excluded.name else jobs.name end, \
                 trigger = case when excluded.updated_at >= jobs.updated_at then excluded.trigger else jobs.trigger end, \
                 pipeline_id = case when excluded.updated_at >= jobs.updated_at then excluded.pipeline_id else jobs.pipeline_id end, \
                 template = case when excluded.updated_at >= jobs.updated_at then excluded.template else jobs.template end, \
                 paused_at = case when excluded.updated_at >= jobs.updated_at then excluded.paused_at else jobs.paused_at end, \
                 paused_reason = case when excluded.updated_at >= jobs.updated_at then excluded.paused_reason else jobs.paused_reason end, \
                 budget_per_occurrence_cents = case when excluded.updated_at >= jobs.updated_at then excluded.budget_per_occurrence_cents \
                 else jobs.budget_per_occurrence_cents end, \
                 max_items_per_hour = case when excluded.updated_at >= jobs.updated_at then excluded.max_items_per_hour \
                 else jobs.max_items_per_hour end, \
                 deleted_at = case when excluded.updated_at >= jobs.updated_at then excluded.deleted_at else jobs.deleted_at end, \
                 updated_at = max(excluded.updated_at, jobs.updated_at)",
                rusqlite::params_from_iter([
                    bind(field(job, "id")),
                    bound(project_id),
                    bind(field(job, "name")),
                    json_text(field(job, "trigger")),
                    bind(&pipeline),
                    json_text(field(job, "template")),
                    bind(&owner),
                    bind(field(job, "pausedAt")),
                    bind(field(job, "pausedReason")),
                    bind(field(job, "budgetPerOccurrenceCents")),
                    bind(field(job, "maxItemsPerHour")),
                    bind(field(job, "deletedAt")),
                    bind(field(job, "createdAt")),
                    bind(field(job, "updatedAt")),
                ]),
            )?;
            Ok(())
        })?;
    }
    if !jobs.is_empty() {
        let at = store.now();
        store.write(|c| drop_webhook_waivers(c, at))?;
    }
    for occurrence in rows(page, "occurrences") {
        if !store.read(|c| exists(c, "jobs", &text(occurrence, "jobId")))? {
            skip(
                counts,
                "an occurrence of a job this record does not have".into(),
            );
            continue;
        }
        bump(counts, "occurrences");
        store.write(|c| {
            c.execute(
                "INSERT INTO job_occurrences (id, job_id, due_at, fired_at, status, reason, item_id, offer_comment_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT DO NOTHING",
                rusqlite::params_from_iter([
                    bind(field(occurrence, "id")),
                    bind(field(occurrence, "jobId")),
                    bind(field(occurrence, "dueAt")),
                    bind(field(occurrence, "firedAt")),
                    bind(field(occurrence, "status")),
                    bind(field(occurrence, "reason")),
                    bind(field(occurrence, "itemId")),
                    bind(field(occurrence, "offerCommentId")),
                ]),
            )?;
            Ok(())
        })?;
    }
    Ok(())
}

fn write_extensions(store: &Store, page: &Value, counts: &mut Value) -> Outcome<()> {
    for extension in rows(page, "extensions") {
        if held(store, "items", field(extension, "itemId"))?.is_null() {
            skip(
                counts,
                format!(
                    "the {} state of an item this record does not have",
                    text(extension, "extension")
                ),
            );
            continue;
        }
        bump(counts, "extensions");
        store.write(|c| {
            c.execute(
                "INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (item_id, extension) DO UPDATE SET \
                 data = case when excluded.updated_at >= item_extensions.updated_at then excluded.data else item_extensions.data end, \
                 updated_at = max(excluded.updated_at, item_extensions.updated_at)",
                rusqlite::params_from_iter([
                    bind(field(extension, "itemId")),
                    bind(field(extension, "extension")),
                    json_text(field(extension, "data")),
                    bind(field(extension, "updatedAt")),
                ]),
            )?;
            Ok(())
        })?;
    }
    Ok(())
}

fn write_memories(
    store: &Store,
    project_id: &str,
    page: &Value,
    counts: &mut Value,
) -> Outcome<()> {
    for entry in rows(page, "memories") {
        let id = text(entry, "id");
        let here = store.read(|c| {
            first(
                c,
                "SELECT project_id FROM memories WHERE memories.id = ?1",
                &[bound(&id)],
            )
        })?;
        if let Some(here) = &here
            && js(&here[0]).as_str() != Some(project_id)
        {
            skip(
                counts,
                format!("memory entry {id} belongs to another project on this record"),
            );
            continue;
        }
        let scope = field(entry, "scope");
        if field(scope, "kind") == "project" && field(scope, "id").as_str() != Some(project_id) {
            skip(counts, format!("memory entry {id} is another project's"));
            continue;
        }
        bump(counts, "memories");
        let mut arrived = entry.clone();
        let source = field(entry, "source");
        if field(source, "type") == "run" {
            let mut source = source.clone();
            source["runId"] = held(store, "runs", field(&source, "runId"))?;
            source["itemId"] = held(store, "items", field(&source, "itemId"))?;
            arrived["source"] = source;
        }
        arrived["projectId"] = json!(project_id);
        store.write(|c| repo::memories::write_arrived_memory(c, &arrived))?;
    }
    Ok(())
}

fn write_graph(store: &Store, project_id: &str, page: &Value, counts: &mut Value) -> Outcome<()> {
    if field(page, "graph") != true {
        return Ok(());
    }
    store.write(|c| {
        c.execute(
            "DELETE FROM item_deps WHERE item_deps.item_id IN (SELECT items.id FROM items WHERE items.project_id = ?1)",
            [project_id],
        )
    })?;
    for edge in rows(page, "deps") {
        if held(store, "items", field(edge, "itemId"))?.is_null()
            || held(store, "items", field(edge, "dependsOnId"))?.is_null()
        {
            skip(
                counts,
                "a dependency between items this record does not both have".into(),
            );
            continue;
        }
        bump(counts, "deps");
        store.write(|c| {
            c.execute(
                "INSERT INTO item_deps (item_id, depends_on_id) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                rusqlite::params_from_iter([bind(field(edge, "itemId")), bind(field(edge, "dependsOnId"))]),
            )?;
            Ok(())
        })?;
    }
    Ok(())
}
