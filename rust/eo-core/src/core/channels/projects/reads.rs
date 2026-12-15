//! `db/repos/projectMoveRepo.ts`'s reading half (EO-325): a project's rows as the machine that
//! has it reads them for `record:adopt`, each in the shape the page carries it
//! (`RecordAdoptPageSchema`), and `adoptLocalPersonRows`, the one rewrite a move makes here once
//! the record has everything.
//!
//! The writing half, on the record that takes the project, is `channels/record/adopt.rs`.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::channels::commands::text;
use crate::core::channels::record::changes::{record_agent, record_pipeline};
use crate::core::repo;
use crate::core::store::sql::{all, bind, boolean, bound, first, js, json_column, marks};

/// `readProjectItemTypes(db, projectId)`.
pub fn project_item_types(
    connection: &Connection,
    project_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        "SELECT id, project_id, slug, pack_slug, label, plural, container, spec_shape, action_overrides, created_at, updated_at \
         FROM item_types WHERE item_types.project_id = ?1 ORDER BY item_types.id ASC",
        &[bound(project_id)],
    )?
    .iter()
    .map(|row| {
        Ok(json!({
            "id": js(&row[0]),
            "projectId": js(&row[1]),
            "slug": js(&row[2]),
            "packSlug": js(&row[3]),
            "label": js(&row[4]),
            "plural": js(&row[5]),
            "container": boolean(&row[6]),
            "specShape": json_column(&row[7], "item_types.spec_shape")?,
            "actionOverrides": json_column(&row[8], "item_types.action_overrides")?,
            "createdAt": js(&row[9]),
            "updatedAt": js(&row[10]),
        }))
    })
    .collect::<rusqlite::Result<Vec<_>>>()
}

/// The `pipelines` columns `record_pipeline` reads, in its order.
const PIPELINE_COLUMNS: &str = "id, project_id, name, icon, entry_step_id, position, preview_item, webhook_unattended, \
     entry_rules, archived_at, updated_at, current_version_id, trial_at, trial_conversation_id, trial_target_pipeline_id, \
     trial_plan, trial_step_sources, trial_actions";

/// `readProjectPipelines(db, projectId)`: the project's own graphs and every graph one of its
/// items stands on, as `toRecordPipeline` writes each.
pub fn project_pipelines(
    connection: &Connection,
    project_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    let standing_on: Vec<Value> = all(
        connection,
        "SELECT pipeline_id FROM items WHERE items.project_id = ?1",
        &[bound(project_id)],
    )?
    .iter()
    .map(|row| js(&row[0]))
    .filter(|id| !id.is_null())
    .collect();
    all(
        connection,
        &format!("SELECT {PIPELINE_COLUMNS} FROM pipelines ORDER BY pipelines.position ASC, pipelines.id ASC"),
        &[],
    )?
    .iter()
    .filter(|row| js(&row[1]) == json!(project_id) || standing_on.contains(&js(&row[0])))
    .map(|row| record_pipeline(connection, row))
    .collect()
}

/// `readProjectAgents(db, projectId)`: the project's own agents, archived and deleted ones too.
pub fn project_agents(connection: &Connection, project_id: &str) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        "SELECT id, project_id, name, role, instructions, config, enabled, archived_at, deleted_at, provider, model, \
         revision, updated_at FROM agents WHERE agents.project_id = ?1 ORDER BY agents.id ASC",
        &[bound(project_id)],
    )?
    .iter()
    .map(|row| record_agent(connection, row))
    .collect()
}

/// `readProjectSkills(db, projectId)`: the project's own skills and its workspaces', each with
/// its whole history, oldest first (EO-513, EO-728).
pub fn project_skills(connection: &Connection, project_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut skills = Vec::new();
    for row in all(
        connection,
        "SELECT id, project_id FROM skills WHERE skills.project_id = ?1 AND skills.scope <> 'global' \
         ORDER BY skills.created_at ASC, skills.id ASC",
        &[bound(project_id)],
    )? {
        let id = text(&js(&row[0]));
        let Some(mut skill) = repo::skills::get_skill(connection, &id)? else {
            continue;
        };
        let mut versions = repo::skills::list_skill_versions(connection, &id)?;
        versions.reverse();
        skill["versions"] = Value::Array(versions);
        skill["projectId"] = js(&row[1]);
        skills.push(skill);
    }
    Ok(skills)
}

/// `readProjectMemories(db, projectId)`: every entry, retired ones too (EO-482), as
/// `toRecordMemory` writes it.
pub fn project_memories(connection: &Connection, project_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut entries = Vec::new();
    for row in all(
        connection,
        "SELECT id, project_id, replaces_id, superseded_ids FROM memories WHERE memories.project_id = ?1 \
         ORDER BY memories.created_at ASC, memories.id ASC",
        &[bound(project_id)],
    )? {
        if let Some(mut entry) = repo::memories::get_memory(connection, &text(&js(&row[0])))? {
            entry["projectId"] = js(&row[1]);
            entry["replacesId"] = js(&row[2]);
            entry["supersededIds"] = json_column(&row[3], "memories.superseded_ids")?;
            entries.push(entry);
        }
    }
    Ok(entries)
}

/// `readProjectJobs(db, projectId)`: deleted ones too.
pub fn project_jobs(connection: &Connection, project_id: &str) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        "SELECT id, name, trigger, pipeline_id, template, owner_id, paused_at, paused_reason, budget_per_occurrence_cents, \
         max_items_per_hour, deleted_at, created_at, updated_at FROM jobs WHERE jobs.project_id = ?1 ORDER BY jobs.created_at ASC",
        &[bound(project_id)],
    )?
    .iter()
    .map(|row| {
        Ok(json!({
            "id": js(&row[0]),
            "projectId": project_id,
            "name": js(&row[1]),
            "trigger": json_column(&row[2], "jobs.trigger")?,
            "pipelineId": js(&row[3]),
            "template": json_column(&row[4], "jobs.template")?,
            "ownerId": js(&row[5]),
            "pausedAt": js(&row[6]),
            "pausedReason": js(&row[7]),
            "budgetPerOccurrenceCents": js(&row[8]),
            "maxItemsPerHour": js(&row[9]),
            "deletedAt": js(&row[10]),
            "createdAt": js(&row[11]),
            "updatedAt": js(&row[12]),
        }))
    })
    .collect()
}

/// `readProjectOccurrences(db, projectId)`.
pub fn project_occurrences(
    connection: &Connection,
    project_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        "SELECT o.id, o.job_id, o.due_at, o.fired_at, o.status, o.reason, o.item_id, o.offer_comment_id \
         FROM job_occurrences o INNER JOIN jobs ON jobs.id = o.job_id WHERE jobs.project_id = ?1 \
         ORDER BY o.due_at ASC, o.id ASC",
        &[bound(project_id)],
    )?
    .iter()
    .map(|row| {
        json!({
            "id": js(&row[0]),
            "jobId": js(&row[1]),
            "dueAt": js(&row[2]),
            "firedAt": js(&row[3]),
            "status": js(&row[4]),
            "reason": js(&row[5]),
            "itemId": js(&row[6]),
            "offerCommentId": js(&row[7]),
        })
    })
    .collect())
}

/// `countProjectRows(db, projectId)`: every row the project holds, by table.
pub fn count_project_rows(connection: &Connection, project_id: &str) -> rusqlite::Result<Value> {
    let one = |query: &str| -> rusqlite::Result<Value> {
        Ok(first(connection, query, &[bound(project_id)])?.map_or(json!(0), |row| js(&row[0])))
    };
    let graphs = "(SELECT p.id FROM pipelines p WHERE p.project_id = ?1 \
                  UNION SELECT i.pipeline_id FROM items i WHERE i.project_id = ?1 AND i.pipeline_id IS NOT NULL)";
    Ok(json!({
        "itemTypes": one("SELECT count(*) FROM item_types WHERE project_id = ?1")?,
        "pipelines": one(&format!("SELECT count(*) FROM pipelines WHERE id IN {graphs}"))?,
        "steps": one(&format!("SELECT count(*) FROM pipeline_steps WHERE pipeline_id IN {graphs}"))?,
        "routes": one(&format!("SELECT count(*) FROM step_routes WHERE pipeline_id IN {graphs}"))?,
        "agents": one("SELECT count(*) FROM agents WHERE project_id = ?1")?,
        "jobs": one("SELECT count(*) FROM jobs WHERE project_id = ?1")?,
        "occurrences": one("SELECT count(*) FROM job_occurrences o JOIN jobs j ON j.id = o.job_id WHERE j.project_id = ?1")?,
        "items": one("SELECT count(*) FROM items WHERE project_id = ?1")?,
        "runs": one("SELECT count(*) FROM runs r JOIN items i ON i.id = r.item_id WHERE i.project_id = ?1")?,
        "runEvents": one(
            "SELECT count(*) FROM run_events e JOIN runs r ON r.id = e.run_id JOIN items i ON i.id = r.item_id WHERE i.project_id = ?1"
        )?,
        "transitions": one("SELECT count(*) FROM transitions t JOIN items i ON i.id = t.item_id WHERE i.project_id = ?1")?,
        "comments": one("SELECT count(*) FROM comments c JOIN items i ON i.id = c.item_id WHERE i.project_id = ?1")?,
        "mentions": one(
            "SELECT count(*) FROM comment_mentions m JOIN comments c ON c.id = m.comment_id JOIN items i ON i.id = c.item_id \
             WHERE i.project_id = ?1"
        )?,
        "deps": one("SELECT count(*) FROM item_deps d JOIN items i ON i.id = d.item_id WHERE i.project_id = ?1")?,
        "extensions": one("SELECT count(*) FROM item_extensions e JOIN items i ON i.id = e.item_id WHERE i.project_id = ?1")?,
        "attachments": one("SELECT count(*) FROM attachments a JOIN items i ON i.id = a.item_id WHERE i.project_id = ?1")?,
        "memories": one("SELECT count(*) FROM memories WHERE project_id = ?1")?,
        "skills": one("SELECT count(*) FROM skills WHERE project_id = ?1 AND scope <> 'global'")?,
    }))
}

/// `originForWire(db, itemId)`.
fn origin_for_wire(connection: &Connection, item_id: &Value) -> rusqlite::Result<Value> {
    Ok(first(
        connection,
        "SELECT origin_item_id, run_id, module_id, idempotency_key, generation, created_at FROM item_origins \
         WHERE item_origins.item_id = ?1",
        &[bind(item_id)],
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
    }))
}

/// `readProjectItems(db, projectId)`: every item, archived and preview ones too, oldest first.
pub fn project_items(connection: &Connection, project_id: &str) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        "SELECT items.id, items.key, items.type_id, item_types.slug, items.parent_id, items.project_id, items.title, \
         items.body, items.spec, items.pipeline_id, items.step_id, items.priority, items.archived_at, items.held_at, \
         items.preview_at, items.trial_at, items.created_by, items.assignee_id, items.pipeline_version_id, \
         items.created_at, items.updated_at FROM items INNER JOIN item_types ON item_types.id = items.type_id \
         WHERE items.project_id = ?1 ORDER BY items.created_at ASC, items.id ASC",
        &[bound(project_id)],
    )?
    .iter()
    .map(|row| {
        Ok(json!({
            "id": js(&row[0]),
            "key": js(&row[1]),
            "typeId": js(&row[2]),
            "typeSlug": js(&row[3]),
            "parentId": js(&row[4]),
            "projectId": js(&row[5]),
            "workspaceId": null,
            "title": js(&row[6]),
            "body": js(&row[7]),
            "spec": json_column(&row[8], "items.spec")?,
            "pipelineId": js(&row[9]),
            "stepId": js(&row[10]),
            "priority": js(&row[11]),
            "archivedAt": js(&row[12]),
            "heldAt": js(&row[13]),
            "previewAt": js(&row[14]),
            "trialAt": js(&row[15]),
            "createdBy": js(&row[16]),
            "assigneeId": js(&row[17]),
            "assigneeName": null,
            "pipelineVersionId": js(&row[18]),
            "origin": origin_for_wire(connection, &js(&row[0]))?,
            "waits": null,
            "createdAt": js(&row[19]),
            "updatedAt": js(&row[20]),
        }))
    })
    .collect()
}

/// `projectItemIds(db, projectId)`.
pub fn project_item_ids(
    connection: &Connection,
    project_id: &str,
) -> rusqlite::Result<Vec<String>> {
    Ok(all(
        connection,
        "SELECT id FROM items WHERE items.project_id = ?1 ORDER BY items.created_at ASC, items.id ASC",
        &[bound(project_id)],
    )?
    .iter()
    .map(|row| text(&js(&row[0])))
    .collect())
}

fn ids_bound(ids: &[String]) -> Vec<Sql> {
    ids.iter().map(|id| bound(id)).collect()
}

/// `readItemRuns(db, itemIds)`'s ids, oldest first; each is read whole with `getRun`.
pub fn item_run_ids(connection: &Connection, item_ids: &[String]) -> rusqlite::Result<Vec<String>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(all(
        connection,
        &format!(
            "SELECT id FROM runs WHERE runs.item_id IN {} ORDER BY runs.id ASC",
            marks(1, item_ids.len())
        ),
        &ids_bound(item_ids),
    )?
    .iter()
    .map(|row| text(&js(&row[0])))
    .collect())
}

/// `readRunTranscript(db, runId)`.
pub fn run_transcript(connection: &Connection, run_id: &str) -> rusqlite::Result<Vec<Value>> {
    all(
        connection,
        "SELECT seq, ts, type, payload FROM run_events WHERE run_events.run_id = ?1 ORDER BY run_events.seq ASC",
        &[bound(run_id)],
    )?
    .iter()
    .map(|row| {
        Ok(json!({
            "seq": js(&row[0]),
            "ts": js(&row[1]),
            "type": js(&row[2]),
            "payload": json_column(&row[3], "run_events.payload")?,
        }))
    })
    .collect()
}

/// `readItemTransitions(db, itemIds)`.
pub fn item_transitions(
    connection: &Connection,
    item_ids: &[String],
) -> rusqlite::Result<Vec<Value>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(all(
        connection,
        &format!(
            "SELECT id, item_id, from_step_id, to_step_id, actor, reason, run_id, device_id, result_key, \
             from_pipeline_version_id, ts FROM transitions WHERE transitions.item_id IN {} \
             ORDER BY transitions.ts ASC, transitions.id ASC",
            marks(1, item_ids.len())
        ),
        &ids_bound(item_ids),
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
            "runId": js(&row[6]),
            "deviceId": js(&row[7]),
            "resultKey": js(&row[8]),
            "fromPipelineVersionId": js(&row[9]),
            "ts": js(&row[10]),
        })
    })
    .collect())
}

/// `readItemComments(db, itemIds)`: each as a `comment` command under its own id, its mentions
/// left for their own list.
pub fn item_comments(connection: &Connection, item_ids: &[String]) -> rusqlite::Result<Vec<Value>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = all(
        connection,
        &format!(
            "SELECT id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, pinned, created_at \
             FROM comments WHERE comments.item_id IN {} ORDER BY comments.created_at ASC, comments.id ASC",
            marks(1, item_ids.len())
        ),
        &ids_bound(item_ids),
    )?;
    let mut out = Vec::new();
    for row in rows {
        let id = js(&row[0]);
        let files: Vec<Value> = all(
            connection,
            "SELECT id, name, mime_type, size FROM attachments WHERE attachments.comment_id = ?1 ORDER BY rowid",
            &[bind(&id)],
        )?
        .iter()
        .map(|file| json!({ "id": js(&file[0]), "name": js(&file[1]), "mimeType": js(&file[2]), "size": js(&file[3]) }))
        .collect();
        out.push(json!({
            "kind": "comment",
            "id": id,
            "itemId": js(&row[1]),
            "commentId": id,
            "authorType": js(&row[2]),
            "authorId": js(&row[3]),
            "runId": js(&row[4]),
            "parentId": js(&row[5]),
            "body": js(&row[6]),
            "kindOfComment": js(&row[7]),
            "options": crate::ported::items_writes::stored_options(&json_column(&row[8], "comments.options")?),
            "mentions": [],
            "pinned": boolean(&row[9]),
            "attachments": files,
            "createdAt": js(&row[10]),
        }));
    }
    Ok(out)
}

/// `readProjectDeps(db, itemIds)`: the in-project edges, and the ones reaching out, said.
pub fn project_deps(
    connection: &Connection,
    item_ids: &[String],
) -> rusqlite::Result<(Vec<Value>, Vec<String>)> {
    if item_ids.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let rows = all(
        connection,
        &format!(
            "SELECT item_id, depends_on_id FROM item_deps WHERE item_deps.item_id IN {} \
             ORDER BY item_deps.item_id ASC, item_deps.depends_on_id ASC",
            marks(1, item_ids.len())
        ),
        &ids_bound(item_ids),
    )?;
    let key_of = |id: &Value| -> rusqlite::Result<String> {
        Ok(first(
            connection,
            "SELECT key FROM items WHERE items.id = ?1",
            &[bind(id)],
        )?
        .map_or_else(|| text(id), |row| text(&js(&row[0]))))
    };
    let (mut edges, mut severed) = (Vec::new(), Vec::new());
    for row in rows {
        let (item, depends_on) = (js(&row[0]), js(&row[1]));
        if item_ids.iter().any(|id| json!(id) == depends_on) {
            edges.push(json!({ "itemId": item, "dependsOnId": depends_on }));
        } else {
            severed.push(format!(
                "{} waits on {}, which is not on this project",
                key_of(&item)?,
                key_of(&depends_on)?
            ));
        }
    }
    Ok((edges, severed))
}

/// `readItemExtensions(db, itemIds)`.
pub fn item_extensions(
    connection: &Connection,
    item_ids: &[String],
) -> rusqlite::Result<Vec<Value>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    all(
        connection,
        &format!(
            "SELECT item_id, extension, data, updated_at FROM item_extensions WHERE item_extensions.item_id IN {} \
             ORDER BY item_extensions.item_id ASC, item_extensions.extension ASC",
            marks(1, item_ids.len())
        ),
        &ids_bound(item_ids),
    )?
    .iter()
    .map(|row| {
        Ok(json!({
            "itemId": js(&row[0]),
            "extension": js(&row[1]),
            "data": json_column(&row[2], "item_extensions.data")?,
            "updatedAt": js(&row[3]),
        }))
    })
    .collect()
}

/// `readItemMentions(db, itemIds)`: every mention whole; an agent target with no id dropped.
pub fn item_mentions(connection: &Connection, item_ids: &[String]) -> rusqlite::Result<Vec<Value>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(all(
        connection,
        &format!(
            "SELECT m.comment_id, m.target_type, m.target_id, m.status, m.addressed_by FROM comment_mentions m \
             INNER JOIN comments ON comments.id = m.comment_id WHERE comments.item_id IN {} \
             ORDER BY m.comment_id ASC, m.target_type ASC, m.target_id ASC",
            marks(1, item_ids.len())
        ),
        &ids_bound(item_ids),
    )?
    .iter()
    .filter(|row| js(&row[1]) == json!("human") || !js(&row[2]).is_null())
    .map(|row| {
        json!({
            "commentId": js(&row[0]),
            "targetType": js(&row[1]),
            "targetId": js(&row[2]),
            "status": js(&row[3]),
            "addressedBy": js(&row[4]),
        })
    })
    .collect())
}

/// `projectAttachments(db, itemIds)`: every file, with where its bytes are on this machine.
pub fn project_attachments(
    connection: &Connection,
    item_ids: &[String],
) -> rusqlite::Result<Vec<Value>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(all(
        connection,
        &format!(
            "SELECT id, item_id, comment_id, name, mime_type, size, storage_path, created_at FROM attachments \
             WHERE attachments.item_id IN {} ORDER BY attachments.created_at ASC, attachments.id ASC",
            marks(1, item_ids.len())
        ),
        &ids_bound(item_ids),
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
            "storagePath": js(&row[6]),
            "createdAt": js(&row[7]),
        })
    })
    .collect())
}

/// `keyCounterFor(db, keyPrefix)`: zero where nothing has been filed under it.
pub fn key_counter_for(connection: &Connection, key_prefix: &str) -> rusqlite::Result<Value> {
    Ok(first(
        connection,
        "SELECT next_value FROM key_counters WHERE key_counters.prefix = ?1",
        &[bound(key_prefix)],
    )?
    .map_or(json!(0), |row| js(&row[0])))
}

/// `adoptLocalPersonRows(db, projectId, localPersonId, personId)`: everything on the moved
/// project that named the implicit local person, naming the person who signed in.
pub fn adopt_local_person_rows(
    connection: &Connection,
    project_id: &str,
    local_person_id: &str,
    person_id: &str,
) -> rusqlite::Result<usize> {
    if local_person_id == person_id {
        return Ok(0);
    }
    let item_ids = project_item_ids(connection, project_id)?;
    if item_ids.is_empty() {
        return Ok(0);
    }
    let ids = marks(3, item_ids.len());
    let mut parameters = vec![bound(person_id), bound(local_person_id)];
    parameters.extend(ids_bound(&item_ids));
    let mut rewritten = 0;
    for statement in [
        format!(
            "UPDATE items SET created_by = ?1 WHERE (items.id IN {ids} AND items.created_by = ?2)"
        ),
        format!(
            "UPDATE items SET assignee_id = ?1 WHERE (items.id IN {ids} AND items.assignee_id = ?2)"
        ),
        format!(
            "UPDATE comment_mentions SET target_id = ?1 WHERE (comment_mentions.target_type = 'human' \
             AND comment_mentions.target_id = ?2 AND comment_mentions.comment_id IN \
             (SELECT comments.id FROM comments WHERE comments.item_id IN {ids}))"
        ),
    ] {
        rewritten +=
            connection.execute(&statement, rusqlite::params_from_iter(parameters.iter()))?;
    }
    rewritten += connection.execute(
        "UPDATE jobs SET owner_id = ?1 WHERE (jobs.project_id = ?3 AND jobs.owner_id = ?2)",
        rusqlite::params![person_id, local_person_id, project_id],
    )?;
    rewritten += connection.execute(
        "UPDATE pipeline_steps SET owner_person_id = ?1 WHERE (pipeline_steps.owner_person_id = ?2 AND \
         pipeline_steps.pipeline_id IN (SELECT pipelines.id FROM pipelines WHERE pipelines.project_id = ?3))",
        rusqlite::params![person_id, local_person_id, project_id],
    )?;
    Ok(rewritten)
}
