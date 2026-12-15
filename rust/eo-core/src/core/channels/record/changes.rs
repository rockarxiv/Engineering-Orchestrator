//! `record:changes` (`record/serveRecord.ts`'s `serveChanges`, EO-324): what a device pulls. The
//! record's rows changed since the device's cursors, a page of each list at a time, each list
//! paged strictly forwards on when its rows were written and then by id, so a page boundary never
//! loses a row or hands one over twice.
//!
//! A project still arriving (EO-325) is not handed on: its items, types, pipelines, agents and
//! memories are held back until the move has landed whole.
//!
//! Each row is written as the contract's response schema parses it. Two things a pipeline may
//! carry are not written here yet and fail loudly where a page meets them, since a page that left
//! them out would tell a replica they were gone: a trial's draft definitions
//! (`TrialActionsSchema`), and nothing else.

use std::collections::HashSet;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::payloads::LISTS;
use crate::core::channels::commands::{field, text};
use crate::core::channels::identity::people::get_person;
use crate::core::jobs::versions::{entry_rules_of, to_step};
use crate::core::record::gated::run_command;
use crate::core::record::{configuration, replica};
use crate::core::repo;
use crate::core::store::items::get_item;
use crate::core::store::sql::{all, bind, boolean, bound, first, js, json_column};
use crate::core::store::{Outcome, Store, Thrown, comments, refuse, runs};

/// One list's cursor, limit and scope, bound as a query's first parameters: `?1` the cursor's
/// position, `?2` its id, `?3` the limit, and `?4` the project where the pull is of one.
struct Page<'a> {
    cursors: &'a Value,
    limit: &'a Value,
    within: Option<&'a str>,
}

impl Page<'_> {
    fn parameters(&self, list: &str) -> Vec<Sql> {
        let cursor = field(self.cursors, list);
        let mut parameters = vec![
            bind(field(cursor, "ts")),
            bind(field(cursor, "id")),
            bind(self.limit),
        ];
        if let Some(project) = self.within {
            parameters.push(bound(project));
        }
        parameters
    }

    /// `scope` where the pull is of one project, nothing otherwise.
    fn scoped(&self, scope: &str) -> String {
        if self.within.is_some() {
            format!(" AND {scope}")
        } else {
            String::new()
        }
    }

    /// `onProject(column, within)`.
    fn on_project(&self, column: &str) -> String {
        self.scoped(&format!(
            "{column} IN (SELECT items.id FROM items WHERE items.project_id = ?4)"
        ))
    }
}

fn ids(
    connection: &Connection,
    statement: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Vec<String>> {
    Ok(all(connection, statement, parameters)?
        .iter()
        .filter_map(|row| match js(&row[0]) {
            Value::String(id) => Some(id),
            _ => None,
        })
        .collect())
}

fn set_of(connection: &Connection, statement: &str) -> rusqlite::Result<HashSet<String>> {
    Ok(ids(connection, statement, &[])?.into_iter().collect())
}

/// `asRecordItem(item, assigneeName)`, with where the item came from and what it waits for.
pub(crate) fn record_item(
    connection: &Connection,
    item: &Value,
    edges: &[Vec<Sql>],
) -> rusqlite::Result<Value> {
    let get = |key: &str| field(item, key).clone();
    let id = text(field(item, "id"));
    let assignee_name = match field(item, "assigneeId").as_str() {
        None => Value::Null,
        Some(assignee) => get_person(connection, assignee)?
            .map_or(Value::Null, |person| field(&person, "name").clone()),
    };
    // `originForWire(db, itemId)`.
    let origin = first(
        connection,
        "SELECT origin_item_id, run_id, module_id, idempotency_key, generation, created_at FROM item_origins WHERE item_origins.item_id = ?1",
        &[bound(&id)],
    )?
    .map_or(Value::Null, |row| {
        json!({
            "originItemId": js(&row[0]),
            "runId": js(&row[1]),
            "moduleId": js(&row[2]),
            "idempotencyKey": js(&row[3]),
            "generation": js(&row[4]),
            "createdAt": js(&row[5]),
        })
    });
    // `waitsForWire(db, edges, itemId)`.
    let (mut depends_on, mut blocks, mut gates) = (Vec::new(), Vec::new(), Vec::new());
    for edge in edges {
        let (waiter, waited) = (js(&edge[0]), js(&edge[1]));
        let (mine, theirs) = (waiter == id, waited == id);
        if !mine && !theirs {
            continue;
        }
        if mine {
            depends_on.push(waited.clone());
        }
        if theirs {
            blocks.push(waiter.clone());
        }
        let wait = match js(&edge[2]) {
            Value::String(wait) if matches!(wait.as_str(), "finished" | "reached" | "none") => wait,
            _ => "finished".to_owned(),
        };
        let step = match (wait.as_str(), js(&edge[3])) {
            ("reached", Value::String(step_id)) => {
                let name = first(
                    connection,
                    "SELECT name FROM pipeline_steps WHERE pipeline_steps.id = ?1",
                    &[bound(&step_id)],
                )?
                .map_or(Value::Null, |row| js(&row[0]));
                json!({ "id": step_id, "name": name })
            }
            _ => Value::Null,
        };
        gates.push(json!({ "itemId": waiter, "dependsOnId": waited, "wait": wait, "step": step }));
    }
    Ok(json!({
        "id": id,
        "key": get("key"),
        "typeId": get("typeId"),
        "typeSlug": get("type"),
        "parentId": get("parentId"),
        "projectId": get("projectId"),
        "workspaceId": get("workspaceId"),
        "title": get("title"),
        "body": get("body"),
        "pipelineId": get("pipelineId"),
        "stepId": get("stepId"),
        "priority": get("priority"),
        "archivedAt": get("archivedAt"),
        "heldAt": get("heldAt"),
        "previewAt": get("previewAt"),
        "trialAt": get("trialAt"),
        "assigneeId": get("assigneeId"),
        "assigneeName": assignee_name,
        "pipelineVersionId": get("pipelineVersionId"),
        "origin": origin,
        "waits": { "dependsOn": depends_on, "blocks": blocks, "gates": gates },
        "createdAt": get("createdAt"),
        "updatedAt": get("updatedAt"),
    }))
}

/// `trialOfRow(row)` (EO-582): what makes a pipeline a trial, so it is one wherever it lands.
fn trial_of(row: &[Sql], at: usize) -> rusqlite::Result<Value> {
    let (trial_at, conversation) = (js(&row[at]), js(&row[at + 1]));
    if trial_at.is_null() || conversation.is_null() {
        return Ok(Value::Null);
    }
    let column = |index: usize, what: &str| json_column(&row[index], what);
    let plan = match column(at + 3, "pipelines.trial_plan")? {
        Value::Null => Value::Null,
        plan => repo::trials::trial_plan_of(&plan).unwrap_or(Value::Null),
    };
    let sources = match column(at + 4, "pipelines.trial_step_sources")? {
        Value::Object(sources) if sources.values().all(Value::is_string) => Value::Object(sources),
        _ => json!({}),
    };
    match column(at + 5, "pipelines.trial_actions")? {
        Value::Null => {}
        Value::Array(actions) if actions.is_empty() => {}
        _ => {
            return Err(refuse(
                "record:changes cannot yet write a trial pipeline's draft definitions (TrialActionsSchema is not ported)",
            ));
        }
    }
    Ok(json!({
        "at": trial_at,
        "conversationId": conversation,
        "targetPipelineId": js(&row[at + 2]),
        "plan": plan,
        "stepSources": sources,
        "actions": [],
    }))
}

/// `originToSend(db, pipelineId)`: the template a pipeline came from and the update applied to it.
fn origin_to_send(connection: &Connection, pipeline_id: &str) -> rusqlite::Result<Value> {
    let Some(origin) =
        crate::core::boot::templates::origins::get_pipeline_origin(connection, pipeline_id)?
    else {
        return Ok(Value::Null);
    };
    let row = first(
        connection,
        "SELECT template_base_moved_at, template_applied FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?;
    let (moved_at, applied) = match &row {
        Some(row) => (
            js(&row[0]),
            json_column(&row[1], "pipelines.template_applied")?,
        ),
        None => (Value::Null, Value::Null),
    };
    // `getAppliedTemplateUpdate`.
    let applied = match &applied {
        Value::Object(fields)
            if fields.get("version").is_some_and(Value::is_string)
                && fields.get("pipelineVersion").is_some_and(Value::is_number)
                && fields.get("at").is_some_and(Value::is_number) =>
        {
            json!({
                "version": fields["version"],
                "pipelineVersion": fields["pipelineVersion"],
                "at": fields["at"],
            })
        }
        _ => Value::Null,
    };
    Ok(json!({
        "slug": origin.slug,
        "version": origin.version,
        "base": origin.base,
        "stepIds": origin.step_ids,
        "baseMovedAt": moved_at,
        "applied": applied,
    }))
}

/// `toRecordPipeline(db, row)`: one pipeline with its steps and routes, as it travels.
pub(crate) fn record_pipeline(connection: &Connection, row: &[Sql]) -> rusqlite::Result<Value> {
    let id = text(&js(&row[0]));
    let current_version = js(&row[11]);
    let steps = all(
        connection,
        &format!(
            "SELECT {} FROM pipeline_steps WHERE pipeline_steps.pipeline_id = ?1 ORDER BY pipeline_steps.position ASC",
            repo::pipelines::STEP_COLUMNS
        ),
        &[bound(&id)],
    )?
    .iter()
    .map(|row| {
        let mut step = to_step(row)?;
        // Deliberately dropped: a workspace is a place on one machine's disk.
        step.insert("workspaceId".into(), Value::Null);
        Ok(Value::Object(step))
    })
    .collect::<rusqlite::Result<Vec<Value>>>()?;

    // `versionsAReplicaNeeds`: the current version, and each one an item is still bound to.
    let mut wanted: Vec<Value> = Vec::new();
    if !current_version.is_null() {
        wanted.push(current_version.clone());
    }
    for bound_to in all(
        connection,
        "SELECT DISTINCT pipeline_version_id FROM items WHERE items.pipeline_id = ?1",
        &[bound(&id)],
    )? {
        let version = js(&bound_to[0]);
        if !version.is_null() && !wanted.contains(&version) {
            wanted.push(version);
        }
    }
    let mut versions = Vec::new();
    if !wanted.is_empty() {
        for version in all(
            connection,
            "SELECT id, number, steps, routes, entry_step_id, entry_rules, created_at, created_by, release_notes \
             FROM pipeline_versions WHERE pipeline_versions.pipeline_id = ?1 ORDER BY pipeline_versions.number ASC",
            &[bound(&id)],
        )? {
            if !wanted.contains(&js(&version[0])) {
                continue;
            }
            let rules = json_column(&version[5], "pipeline_versions.entry_rules")?;
            versions.push(json!({
                "id": js(&version[0]),
                "number": js(&version[1]),
                "steps": json_column(&version[2], "pipeline_versions.steps")?,
                "routes": json_column(&version[3], "pipeline_versions.routes")?,
                "entryStepId": js(&version[4]),
                "entryRules": entry_rules_of(Some(&rules)).unwrap_or_default(),
                "createdAt": js(&version[6]),
                "createdBy": js(&version[7]),
                "releaseNotes": js(&version[8]),
            }));
        }
    }

    // `stepAgentsOf`: each agent the live steps name, and those the carried versions' steps name
    // (EO-877), by what a record that has not got the agent binds by. A version's step is read as
    // its snapshot holds it, without `VersionStepSchema`'s refusal of a malformed one.
    let mut named: Vec<Value> = Vec::new();
    let version_steps = versions
        .iter()
        .filter_map(|version| field(version, "steps").as_array())
        .flatten();
    for step in steps.iter().chain(version_steps) {
        let agent = field(step, "agentId");
        if field(step, "type") == "agent" && agent.is_string() && !named.contains(agent) {
            named.push(agent.clone());
        }
    }
    let mut step_agents = Map::new();
    if !named.is_empty() {
        for agent in all(
            connection,
            "SELECT id, name, role, project_id FROM agents",
            &[],
        )? {
            let agent_id = js(&agent[0]);
            if named.contains(&agent_id) {
                step_agents.insert(
                    text(&agent_id),
                    json!({ "name": js(&agent[1]), "kind": js(&agent[2]), "projectId": js(&agent[3]) }),
                );
            }
        }
    }

    let rules = json_column(&row[8], "pipelines.entry_rules")?;
    Ok(json!({
        "stepAgents": step_agents,
        "id": id,
        "projectId": js(&row[1]),
        "name": js(&row[2]),
        "icon": js(&row[3]),
        "entryStepId": js(&row[4]),
        "position": js(&row[5]),
        "previewItem": json_column(&row[6], "pipelines.preview_item")?,
        "webhookUnattended": boolean(&row[7]),
        "entryRules": entry_rules_of(Some(&rules)).unwrap_or_default(),
        "trial": trial_of(row, 12)?,
        "archivedAt": js(&row[9]),
        "updatedAt": js(&row[10]),
        "steps": steps,
        "routes": repo::pipelines::list_routes_for_pipeline(connection, &id)?,
        "currentVersionId": current_version,
        "versions": versions,
        "origin": origin_to_send(connection, &id)?,
    }))
}

/// `toRecordAgent(db, row)`: a project's own agent, with the tool surface its rows carry and the
/// names a record that lacks one of them says it by.
pub(crate) fn record_agent(connection: &Connection, row: &[Sql]) -> rusqlite::Result<Value> {
    let id = text(&js(&row[0]));
    let attached = configuration::get_agent_attachments(connection, &id)?;
    let mut names = Map::new();
    for (list, statement) in [
        (
            "mcpServerIds",
            "SELECT name FROM mcp_servers WHERE mcp_servers.id = ?1",
        ),
        ("skillIds", "SELECT name FROM skills WHERE skills.id = ?1"),
    ] {
        for attached_id in field(&attached, list).as_array().into_iter().flatten() {
            if let Some(found) = first(connection, statement, &[bind(attached_id)])? {
                names.insert(text(attached_id), js(&found[0]));
            }
        }
    }
    let config = match json_column(&row[5], "agents.config")? {
        Value::Object(config) => Value::Object(config),
        _ => json!({}),
    };
    Ok(json!({
        "id": id,
        "projectId": js(&row[1]),
        "name": js(&row[2]),
        "role": js(&row[3]),
        "instructions": js(&row[4]),
        "config": config,
        "enabled": boolean(&row[6]),
        "archivedAt": js(&row[7]),
        "deletedAt": js(&row[8]),
        "recommendedProvider": js(&row[9]),
        "recommendedModel": js(&row[10]),
        "mcpServerIds": field(&attached, "mcpServerIds"),
        "skillIds": field(&attached, "skillIds"),
        "toolNames": names,
        "revision": js(&row[11]),
        "updatedAt": js(&row[12]),
    }))
}

/// `mentionsOf(db, commentId)`.
fn mentions_of(store: &Store, comment_id: &str) -> Outcome<Vec<Value>> {
    let mut targets = Vec::new();
    for mention in comments::list_mentions_for_comment(store, comment_id)?
        .as_array()
        .into_iter()
        .flatten()
    {
        let (status, addressed) = (field(mention, "status"), field(mention, "addressedBy"));
        let target = field(mention, "targetId");
        if field(mention, "targetType") == "human" {
            targets.push(json!({ "type": "human", "personId": target, "status": status, "addressedBy": addressed }));
        } else if !target.is_null() {
            targets.push(json!({ "type": "agent", "agentId": target, "status": status, "addressedBy": addressed }));
        }
    }
    Ok(targets)
}

/// `asRecordComment(db, comment)`: a comment as the command that would post it.
pub(crate) fn record_comment(store: &Store, comment: &Value) -> Outcome<Value> {
    let id = text(field(comment, "id"));
    let files = store.read(|connection| {
        Ok(all(
            connection,
            "SELECT id, name, mime_type, size FROM attachments WHERE attachments.comment_id = ?1 \
             ORDER BY attachments.created_at, attachments.id",
            &[bound(&id)],
        )?
        .iter()
        .map(|row| json!({ "id": js(&row[0]), "name": js(&row[1]), "mimeType": js(&row[2]), "size": js(&row[3]) }))
        .collect::<Vec<_>>())
    })?;
    Ok(json!({
        "kind": "comment",
        "id": id,
        "itemId": field(comment, "itemId"),
        "commentId": id,
        "authorType": field(comment, "authorType"),
        "authorId": field(comment, "authorId"),
        "runId": field(comment, "runId"),
        "parentId": field(comment, "parentId"),
        "body": field(comment, "body"),
        "kindOfComment": field(comment, "kind"),
        "options": crate::ported::items_writes::stored_options(field(comment, "options")),
        "mentions": mentions_of(store, &id)?,
        "pinned": field(comment, "pinned"),
        "attachments": files,
        "createdAt": field(comment, "createdAt"),
    }))
}

/// `groupEvents(rows)`: a page of events by run and the device that wrote them, in the order met.
fn group_events(rows: &[Value]) -> Vec<Value> {
    let mut groups: Vec<(String, Value)> = Vec::new();
    for row in rows {
        let device = field(row, "deviceId");
        let key = format!(
            "{}:{}",
            text(field(row, "runId")),
            device.as_str().unwrap_or_default()
        );
        let event = json!({
            "seq": field(row, "seq"),
            "ts": field(row, "ts"),
            "type": field(row, "type"),
            "payload": field(row, "payload"),
        });
        match groups.iter_mut().find(|(known, _)| *known == key) {
            Some((_, group)) => {
                if let Some(events) = group["events"].as_array_mut() {
                    events.push(event);
                }
            }
            None => groups.push((
                key,
                json!({ "runId": field(row, "runId"), "deviceId": device, "events": [event] }),
            )),
        }
    }
    groups.into_iter().map(|(_, group)| group).collect()
}

/// `endOf(rows, given, at)`: the cursor after a page, or the one given where the page is empty.
fn end_of(rows: &[Value], given: &Value, at: impl Fn(&Value) -> Value) -> Value {
    rows.last().map_or_else(|| given.clone(), at)
}

fn cursor(ts: &Value, id: &Value) -> Value {
    json!({ "ts": ts, "id": id })
}

/// The simple lists: each row read whole, in one query.
struct Read {
    items: Vec<Value>,
    transitions: Vec<Value>,
    comment_ids: Vec<String>,
    pins: Vec<Value>,
    settled: Vec<Value>,
    run_ids: Vec<String>,
    watches: Vec<Value>,
    files: Vec<Value>,
    removals: Vec<Value>,
    events: Vec<Value>,
    projects: Vec<Value>,
    types: Vec<Value>,
    pipelines: Vec<Value>,
    agents: Vec<Value>,
    publications: Vec<Value>,
    memories: Vec<Value>,
    skills: Vec<(Value, Value)>,
}

/// `(column > ts OR (column = ts AND id > cursor.id))`.
fn after(column: &str, id: &str) -> String {
    format!("({column} > ?1 OR ({column} = ?1 AND {id} > ?2))")
}

fn read(connection: &Connection, page: &Page<'_>) -> rusqlite::Result<Read> {
    let arriving = set_of(
        connection,
        "SELECT items.id FROM items INNER JOIN projects ON projects.id = items.project_id WHERE projects.adopting_at IS NOT NULL",
    )?;
    let adopting = set_of(
        connection,
        "SELECT id FROM projects WHERE projects.adopting_at IS NOT NULL",
    )?;
    let held_back = |project: &Value| project.as_str().is_some_and(|id| adopting.contains(id));

    // `listItemsUpdatedSince`.
    let item_ids = ids(
        connection,
        &format!(
            "SELECT items.id FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE {}{} \
             ORDER BY items.updated_at ASC, items.id ASC LIMIT ?3",
            after("items.updated_at", "items.id"),
            page.scoped("items.project_id = ?4"),
        ),
        &page.parameters("items"),
    )?;
    let mut found = Vec::new();
    for id in item_ids.iter().filter(|id| !arriving.contains(*id)) {
        if let Some(item) = get_item(connection, id)? {
            found.push(item);
        }
    }
    let edges = if found.is_empty() {
        Vec::new()
    } else {
        all(
            connection,
            "SELECT item_id, depends_on_id, wait, wait_step_id FROM item_deps",
            &[],
        )?
    };
    let items = found
        .iter()
        .map(|item| record_item(connection, item, &edges))
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // `listTransitionsSince`.
    let transitions = all(
        connection,
        &format!(
            "SELECT id, item_id, from_step_id, to_step_id, actor, reason, ts FROM transitions WHERE {}{} \
             ORDER BY transitions.ts ASC, transitions.id ASC LIMIT ?3",
            after("transitions.ts", "transitions.id"),
            page.on_project("transitions.item_id"),
        ),
        &page.parameters("transitions"),
    )?
    .iter()
    .map(|row| {
        json!({
            "id": js(&row[0]),
            "itemId": js(&row[1]),
            "fromStepId": js(&row[2]),
            "toStepId": js(&row[3]),
            "actor": js(&row[4]),
            "reason": js(&row[5]),
            "ts": js(&row[6]),
        })
    })
    .collect();

    // `listCommentsSince`.
    let comment_ids = ids(
        connection,
        &format!(
            "SELECT comments.id FROM comments WHERE {}{} ORDER BY comments.created_at, comments.id LIMIT ?3",
            after("comments.created_at", "comments.id"),
            page.on_project("comments.item_id"),
        ),
        &page.parameters("comments"),
    )?;

    // `listPinsSince`.
    let pins = all(
        connection,
        &format!(
            "SELECT id, item_id, pinned, pinned_at FROM comments WHERE (comments.pinned_at IS NOT NULL AND {}){} \
             ORDER BY comments.pinned_at, comments.id LIMIT ?3",
            after("comments.pinned_at", "comments.id"),
            page.on_project("comments.item_id"),
        ),
        &page.parameters("pins"),
    )?
    .iter()
    .map(|row| {
        json!({ "commentId": js(&row[0]), "itemId": js(&row[1]), "pinned": boolean(&row[2]), "ts": js(&row[3]) })
    })
    .collect();

    // `listSettledMentionsSince`: keyed by the comment and whom it asked, since a mention has no id.
    let key = "comment_mentions.comment_id || ':' || comment_mentions.target_type || ':' || coalesce(comment_mentions.target_id, '')";
    let settled = all(
        connection,
        &format!(
            "SELECT comment_mentions.comment_id, comments.item_id, comment_mentions.target_type, comment_mentions.target_id, \
             comment_mentions.status, comment_mentions.addressed_by, comment_mentions.settled_at, {key} FROM comment_mentions \
             INNER JOIN comments ON comments.id = comment_mentions.comment_id \
             WHERE (comment_mentions.settled_at IS NOT NULL AND {}){} ORDER BY comment_mentions.settled_at, {key} LIMIT ?3",
            after("comment_mentions.settled_at", key),
            page.on_project("comments.item_id"),
        ),
        &page.parameters("mentions"),
    )?
    .iter()
    .map(|row| {
        json!({
            "commentId": js(&row[0]),
            "itemId": js(&row[1]),
            "targetType": js(&row[2]),
            "targetId": js(&row[3]),
            "status": js(&row[4]),
            "addressedBy": js(&row[5]),
            "ts": js(&row[6]),
            "key": js(&row[7]),
        })
    })
    .collect();

    // `listRunsUpdatedSince`.
    let run_ids = ids(
        connection,
        &format!(
            "SELECT runs.id FROM runs WHERE {}{} ORDER BY runs.updated_at ASC, runs.id ASC LIMIT ?3",
            after("runs.updated_at", "runs.id"),
            page.on_project("runs.item_id"),
        ),
        &page.parameters("runs"),
    )?;

    // `listItemWatchesUpdatedSince`.
    let watches = repo::watches::watches(
        connection,
        &format!(
            "FROM item_watches WHERE {}{} ORDER BY item_watches.updated_at ASC, item_watches.id ASC LIMIT ?3",
            after("item_watches.updated_at", "item_watches.id"),
            page.on_project("item_watches.item_id"),
        ),
        &page.parameters("watches"),
    )?;

    // `listAttachmentsSince`.
    let files = all(
        connection,
        &format!(
            "SELECT id, item_id, comment_id, name, mime_type, size, created_at FROM attachments WHERE {}{} \
             ORDER BY attachments.created_at ASC, attachments.id ASC LIMIT ?3",
            after("attachments.created_at", "attachments.id"),
            page.on_project("attachments.item_id"),
        ),
        &page.parameters("attachments"),
    )?
    .iter()
    .map(|row| {
        json!({
            "id": js(&row[0]),
            "itemId": js(&row[1]),
            "commentId": js(&row[2]),
            "name": js(&row[3]),
            "mimeType": js(&row[4]),
            "size": js(&row[5]),
            "createdAt": js(&row[6]),
        })
    })
    .collect();

    // `listAttachmentRemovalsSince`.
    let removals = all(
        connection,
        &format!(
            "SELECT attachment_id, item_id, removed_at FROM attachment_removals WHERE {}{} \
             ORDER BY attachment_removals.removed_at ASC, attachment_removals.attachment_id ASC LIMIT ?3",
            after("attachment_removals.removed_at", "attachment_removals.attachment_id"),
            page.on_project("attachment_removals.item_id"),
        ),
        &page.parameters("attachmentRemovals"),
    )?
    .iter()
    .map(|row| json!({ "attachmentId": js(&row[0]), "itemId": js(&row[1]), "ts": js(&row[2]) }))
    .collect();

    // `listRunEventsSince`.
    let within = page.within.map(|project| json!(project));
    let events = repo::runs::list_run_events_since(
        connection,
        field(page.cursors, "runEvents"),
        page.limit,
        within.as_ref(),
    )?
    .as_array()
    .cloned()
    .unwrap_or_default();

    // `listProjectsUpdatedSince`: never one still arriving.
    let projects = all(
        connection,
        &format!(
            "SELECT id, name, key_prefix, owner_id, managed_at, created_at, updated_at FROM projects \
             WHERE ((projects.updated_at, projects.id) > (?1, ?2) AND projects.adopting_at IS NULL{}) \
             ORDER BY projects.updated_at ASC, projects.id ASC LIMIT ?3",
            page.scoped("projects.id = ?4"),
        ),
        &page.parameters("projects"),
    )?
    .iter()
    .map(|row| {
        let (managed, created) = (js(&row[4]), js(&row[5]));
        json!({
            "id": js(&row[0]),
            "name": js(&row[1]),
            "keyPrefix": js(&row[2]),
            "ownerId": js(&row[3]),
            "managedAt": if managed.is_null() { created.clone() } else { managed },
            "createdAt": created,
            "updatedAt": js(&row[6]),
        })
    })
    .collect();

    // `listItemTypesSince`.
    let stamp = "coalesce(item_types.updated_at, item_types.created_at)";
    let mut types = Vec::new();
    for id in ids(
        connection,
        &format!(
            "SELECT item_types.id FROM item_types WHERE (({stamp}, item_types.id) > (?1, ?2){}) \
             ORDER BY {stamp} ASC, item_types.id ASC LIMIT ?3",
            page.scoped(
                "(item_types.project_id = ?4 OR item_types.id IN (SELECT items.type_id FROM items WHERE items.project_id = ?4))"
            ),
        ),
        &page.parameters("itemTypes"),
    )? {
        if let Some(found) = replica::get_item_type(connection, &id)?
            && !held_back(field(&found, "projectId"))
        {
            types.push(found);
        }
    }

    // `listPipelinesUpdatedSince`.
    let pipelines = all(
        connection,
        &format!(
            "SELECT id, project_id, name, icon, entry_step_id, position, preview_item, webhook_unattended, entry_rules, \
             archived_at, updated_at, current_version_id, trial_at, trial_conversation_id, trial_target_pipeline_id, \
             trial_plan, trial_step_sources, trial_actions FROM pipelines \
             WHERE ((pipelines.updated_at, pipelines.id) > (?1, ?2){}) ORDER BY pipelines.updated_at ASC, pipelines.id ASC LIMIT ?3",
            page.scoped(
                "(pipelines.project_id = ?4 OR pipelines.id IN (SELECT items.pipeline_id FROM items WHERE items.project_id = ?4))"
            ),
        ),
        &page.parameters("pipelines"),
    )?
    .iter()
    .filter(|row| !held_back(&js(&row[1])))
    .map(|row| record_pipeline(connection, row))
    .collect::<rusqlite::Result<Vec<_>>>()?;

    // `listProjectAgentsUpdatedSince`.
    let agents = all(
        connection,
        &format!(
            "SELECT id, project_id, name, role, instructions, config, enabled, archived_at, deleted_at, provider, model, \
             revision, updated_at FROM agents WHERE (agents.project_id IS NOT NULL AND (agents.updated_at, agents.id) > (?1, ?2){}) \
             ORDER BY agents.updated_at ASC, agents.id ASC LIMIT ?3",
            page.scoped("agents.project_id = ?4"),
        ),
        &page.parameters("agents"),
    )?
    .iter()
    .filter(|row| !held_back(&js(&row[1])))
    .map(|row| record_agent(connection, row))
    .collect::<rusqlite::Result<Vec<_>>>()?;

    // `listPublishedSectionsSince`: the whole record's, whatever the pull is scoped to.
    let section_key = "published_sections.section || ':' || published_sections.subject_id";
    let mut publication_parameters = page.parameters("publishedSections");
    publication_parameters.truncate(3);
    let publications = all(
        connection,
        &format!(
            "SELECT section, subject_id, version_id, version_number, published_at, published_by, published_by_name, document \
             FROM published_sections WHERE (published_sections.published_at > ?1 OR (published_sections.published_at = ?1 AND {section_key} > ?2)) \
             ORDER BY published_sections.published_at ASC, {section_key} ASC LIMIT ?3"
        ),
        &publication_parameters,
    )?
    .iter()
    .map(|row| {
        Ok(json!({
            "section": js(&row[0]),
            "subjectId": js(&row[1]),
            "versionId": js(&row[2]),
            "versionNumber": js(&row[3]),
            "publishedAt": js(&row[4]),
            "publishedBy": js(&row[5]),
            "publishedByName": js(&row[6]),
            "document": configuration::document_of(&json_column(&row[7], "published_sections.document")?),
            "key": format!("{}:{}", text(&js(&row[0])), text(&js(&row[1]))),
        }))
    })
    .collect::<rusqlite::Result<Vec<Value>>>()?;

    // `listMemoriesUpdatedSince`.
    let mut memories = Vec::new();
    for row in all(
        connection,
        &format!(
            "SELECT id, project_id, replaces_id, superseded_ids FROM memories WHERE {}{} \
             ORDER BY memories.updated_at ASC, memories.id ASC LIMIT ?3",
            after("memories.updated_at", "memories.id"),
            page.scoped("memories.project_id = ?4"),
        ),
        &page.parameters("memories"),
    )? {
        let project = js(&row[1]);
        if held_back(&project) {
            continue;
        }
        if let Some(mut entry) = repo::memories::get_memory(connection, &text(&js(&row[0])))? {
            entry["projectId"] = project;
            entry["replacesId"] = js(&row[2]);
            entry["supersededIds"] = match json_column(&row[3], "memories.superseded_ids")? {
                Value::Array(ids) => Value::Array(ids),
                _ => json!([]),
            };
            memories.push(entry);
        }
    }

    // `listProjectSkillsUpdatedSince`: a project's own skills and its workspaces', by when this
    // record last changed them.
    let mut skills = Vec::new();
    for row in all(
        connection,
        &format!(
            "SELECT id, project_id, local_changed_at FROM skills WHERE (skills.project_id IS NOT NULL AND skills.scope <> 'global' \
             AND skills.project_id NOT IN (SELECT projects.id FROM projects WHERE projects.adopting_at IS NOT NULL) \
             AND (skills.local_changed_at, skills.id) > (?1, ?2){}) ORDER BY skills.local_changed_at ASC, skills.id ASC LIMIT ?3",
            page.scoped("skills.project_id = ?4"),
        ),
        &page.parameters("skills"),
    )? {
        let id = text(&js(&row[0]));
        let Some(mut skill) = repo::skills::get_skill(connection, &id)? else {
            continue;
        };
        // `reportedVersionsOf`: the versions an agent's review reported, oldest first.
        let mut versions: Vec<Value> = repo::skills::list_skill_versions(connection, &id)?
            .into_iter()
            .filter(|version| !field(version, "report").is_null())
            .collect();
        versions.reverse();
        skill["versions"] = Value::Array(versions);
        skill["projectId"] = js(&row[1]);
        skills.push((skill, js(&row[2])));
    }

    Ok(Read {
        items,
        transitions,
        comment_ids,
        pins,
        settled,
        run_ids,
        watches,
        files,
        removals,
        events,
        projects,
        types,
        pipelines,
        agents,
        publications,
        memories,
        skills,
    })
}

fn without(row: &Value, key: &str) -> Value {
    let mut row = row.clone();
    if let Some(fields) = row.as_object_mut() {
        fields.remove(key);
    }
    row
}

/// `serveChanges(context, payload)`.
pub fn serve_changes(store: &Store, payload: &Value) -> Outcome<Value> {
    let cursors = field(payload, "cursors");
    let limit = field(payload, "limit");
    let page = Page {
        cursors,
        limit,
        within: field(payload, "within").as_str(),
    };
    let found = store.read(|connection| read(connection, &page))?;
    let pipelines = &found.pipelines;

    let mut listed_comments = Vec::new();
    let mut comment_rows = Vec::new();
    for id in &found.comment_ids {
        if let Some(comment) = comments::get_comment(store, id)? {
            listed_comments.push(record_comment(store, &comment)?);
            comment_rows.push(comment);
        }
    }
    let mut run_rows = Vec::new();
    let mut listed_runs = Vec::new();
    for id in &found.run_ids {
        if let Some(run) = runs::get_run(store, id)? {
            let updated_at = field(&run, "updatedAt").as_f64().unwrap_or_default();
            listed_runs.push(
                run_command::as_run_command(run.clone(), format!("{id}:pull"), updated_at)
                    .map_err(Thrown)?,
            );
            run_rows.push(run);
        }
    }

    let of = |list: &str| field(cursors, list);
    let by = |ts: &'static str, id: &'static str| {
        move |row: &Value| cursor(field(row, ts), field(row, id))
    };
    let types: Vec<Value> = found
        .types
        .iter()
        .map(|found| {
            json!({
                "id": field(found, "id"),
                "projectId": field(found, "projectId"),
                "packSlug": field(found, "packSlug"),
                "slug": field(found, "slug"),
                "label": field(found, "label"),
                "plural": field(found, "plural"),
                "container": field(found, "container"),
                "specShape": crate::ported::items::spec_shape_of(field(found, "specShape")),
                "actionOverrides": field(found, "actionOverrides"),
                "createdAt": field(found, "createdAt"),
                "updatedAt": field(found, "updatedAt"),
            })
        })
        .collect();
    let skills: Vec<Value> = found
        .skills
        .iter()
        .map(|(skill, _)| skill.clone())
        .collect();

    let mut ends = Map::new();
    ends.insert(
        "items".into(),
        end_of(&found.items, of("items"), by("updatedAt", "id")),
    );
    ends.insert(
        "transitions".into(),
        end_of(&found.transitions, of("transitions"), by("ts", "id")),
    );
    ends.insert(
        "comments".into(),
        end_of(&comment_rows, of("comments"), by("createdAt", "id")),
    );
    ends.insert(
        "pins".into(),
        end_of(&found.pins, of("pins"), by("ts", "commentId")),
    );
    ends.insert(
        "mentions".into(),
        end_of(&found.settled, of("mentions"), by("ts", "key")),
    );
    ends.insert(
        "runs".into(),
        end_of(&run_rows, of("runs"), by("updatedAt", "id")),
    );
    ends.insert(
        "watches".into(),
        end_of(&found.watches, of("watches"), by("updatedAt", "id")),
    );
    ends.insert(
        "runEvents".into(),
        end_of(&found.events, of("runEvents"), |event| {
            json!({ "ts": field(event, "position"), "runId": field(event, "runId"), "seq": field(event, "seq") })
        }),
    );
    ends.insert(
        "attachments".into(),
        end_of(&found.files, of("attachments"), by("createdAt", "id")),
    );
    ends.insert(
        "attachmentRemovals".into(),
        end_of(
            &found.removals,
            of("attachmentRemovals"),
            by("ts", "attachmentId"),
        ),
    );
    ends.insert(
        "projects".into(),
        end_of(&found.projects, of("projects"), by("updatedAt", "id")),
    );
    ends.insert(
        "itemTypes".into(),
        end_of(&found.types, of("itemTypes"), |found| {
            let stamp = match field(found, "updatedAt") {
                Value::Null => field(found, "createdAt"),
                stamp => stamp,
            };
            cursor(stamp, field(found, "id"))
        }),
    );
    ends.insert(
        "pipelines".into(),
        end_of(pipelines, of("pipelines"), by("updatedAt", "id")),
    );
    ends.insert(
        "agents".into(),
        end_of(&found.agents, of("agents"), by("updatedAt", "id")),
    );
    ends.insert(
        "publishedSections".into(),
        end_of(
            &found.publications,
            of("publishedSections"),
            by("publishedAt", "key"),
        ),
    );
    ends.insert(
        "memories".into(),
        end_of(&found.memories, of("memories"), by("updatedAt", "id")),
    );
    ends.insert(
        "skills".into(),
        found.skills.last().map_or_else(
            || of("skills").clone(),
            |(skill, changed_at)| cursor(changed_at, field(skill, "id")),
        ),
    );
    debug_assert_eq!(ends.len(), LISTS.len());

    let full = |length: usize| limit.as_f64() == Some(length as f64);
    let more = full(found.items.len())
        || full(found.transitions.len())
        || full(comment_rows.len())
        || full(found.pins.len())
        || full(found.settled.len())
        || full(run_rows.len())
        || full(found.watches.len())
        || full(found.events.len())
        || full(found.files.len())
        || full(found.removals.len())
        || full(found.projects.len())
        || full(found.types.len())
        || full(pipelines.len())
        || full(found.agents.len())
        || full(found.publications.len())
        || full(found.memories.len())
        || full(found.skills.len());

    Ok(json!({
        "items": found.items,
        "transitions": found.transitions,
        "comments": listed_comments,
        "pins": found.pins,
        "mentions": found.settled.iter().map(|one| without(one, "key")).collect::<Vec<_>>(),
        "attachments": found.files,
        "attachmentRemovals": found.removals,
        "runs": listed_runs,
        "runEvents": group_events(&found.events),
        "watches": found.watches.iter().map(|watch| without(watch, "id")).collect::<Vec<_>>(),
        "projects": found.projects,
        "itemTypes": types,
        "pipelines": pipelines,
        "agents": found.agents,
        "publishedSections": found.publications.iter().map(|row| without(row, "key")).collect::<Vec<_>>(),
        "memories": found.memories,
        "skills": skills,
        "cursors": ends,
        "more": more,
    }))
}
