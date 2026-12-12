//! `db/repos/pipelineUpdateConflictsRepo.ts`: a template update held because it conflicts with
//! what the person changed, or would leave the pipeline invalid (EO-532).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::messages::mark_messages_about_resolved;
use crate::core::store::sql::{all, bound, first, js, json_column, json_text, text};
use crate::core::store::{Outcome, Store};

/// `TEMPLATE_CONFLICT_SOURCE`.
pub const TEMPLATE_CONFLICT_SOURCE: &str = "template_conflict";

/// `PipelineUpdateConflict`, as far as the passes read it.
#[derive(Debug, Clone)]
pub struct Conflict {
    pub id: String,
    pub pipeline_id: String,
    pub template_slug: String,
    pub from_version: String,
    pub to_version: String,
    pub template_id: String,
    pub notes: String,
    pub conflicts: Vec<Value>,
    pub problems: Vec<String>,
    pub notice_ids: Vec<String>,
}

const COLUMNS: &str = "id, pipeline_id, template_slug, from_version, to_version, template_id, notes, conflicts, problems, notice_comment_ids";

fn conflict_of(row: &[Sql]) -> rusqlite::Result<Conflict> {
    let list = |index: usize, what: &str| -> rusqlite::Result<Vec<Value>> {
        Ok(json_column(&row[index], what)?
            .as_array()
            .cloned()
            .unwrap_or_default())
    };
    let strings = |values: Vec<Value>| -> Vec<String> {
        values
            .into_iter()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect()
    };
    Ok(Conflict {
        id: text(&row[0]).unwrap_or_default(),
        pipeline_id: text(&row[1]).unwrap_or_default(),
        template_slug: text(&row[2]).unwrap_or_default(),
        from_version: text(&row[3]).unwrap_or_default(),
        to_version: text(&row[4]).unwrap_or_default(),
        template_id: text(&row[5]).unwrap_or_default(),
        notes: text(&row[6]).unwrap_or_default(),
        conflicts: list(7, "pipeline_update_conflicts.conflicts")?,
        problems: strings(list(8, "pipeline_update_conflicts.problems")?),
        notice_ids: strings(list(9, "pipeline_update_conflicts.notice_comment_ids")?),
    })
}

/// `openUpdateConflict(db, pipelineId)`: the oldest unresolved one.
pub fn open_update_conflict(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Option<Conflict>> {
    first(
        connection,
        &format!(
            "SELECT {COLUMNS} FROM pipeline_update_conflicts WHERE (pipeline_update_conflicts.pipeline_id = ?1 AND \
             pipeline_update_conflicts.resolved_at IS NULL) ORDER BY pipeline_update_conflicts.created_at ASC"
        ),
        &[bound(pipeline_id)],
    )?
    .map(|row| conflict_of(&row))
    .transpose()
}

/// `getUpdateConflict(db, id)`: one conflict, resolved or not, with the columns B2's reading
/// leaves out: `chat_id`, `resolved_at` and `chat_turn_device_id` (W8 LB-3, the chat about it).
pub fn get_update_conflict(
    connection: &Connection,
    id: &str,
) -> rusqlite::Result<Option<(Conflict, Value, Value, Value)>> {
    first(
        connection,
        &format!(
            "SELECT {COLUMNS}, chat_id, resolved_at, chat_turn_device_id FROM pipeline_update_conflicts \
             WHERE pipeline_update_conflicts.id = ?1"
        ),
        &[bound(id)],
    )?
    .map(|row| Ok((conflict_of(&row)?, js(&row[10]), js(&row[11]), js(&row[12]))))
    .transpose()
}

/// `updateConflictNoticed(db, pipelineId, toVersion)`.
pub fn update_conflict_noticed(
    connection: &Connection,
    pipeline_id: &str,
    to_version: &str,
) -> rusqlite::Result<bool> {
    for row in all(
        connection,
        &format!(
            "SELECT {COLUMNS} FROM pipeline_update_conflicts WHERE (pipeline_update_conflicts.pipeline_id = ?1 AND \
             pipeline_update_conflicts.to_version = ?2)"
        ),
        &[bound(pipeline_id), bound(to_version)],
    )? {
        if !conflict_of(&row)?.notice_ids.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `setUpdateConflictNotices(db, id, noticeIds)`.
pub fn set_update_conflict_notices(
    connection: &Connection,
    id: &str,
    notice_ids: &[String],
) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE pipeline_update_conflicts SET notice_comment_ids = ?2 WHERE pipeline_update_conflicts.id = ?1",
        rusqlite::params![id, json_text(&json!(notice_ids))],
    )?;
    Ok(())
}

/// `recordUpdateConflict(db, input, at, id)`.
#[allow(clippy::too_many_arguments)]
pub fn record_update_conflict(
    connection: &Connection,
    id: &str,
    pipeline_id: &str,
    slug: &str,
    from_version: &str,
    to_version: &str,
    base_id: &str,
    template_id: &str,
    notes: &str,
    conflicts: &[Value],
    problems: &[String],
    notice_ids: &[String],
    at: i64,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO pipeline_update_conflicts (id, pipeline_id, template_slug, from_version, to_version, base_id, template_id, \
         notes, conflicts, problems, created_at, resolved_at, resolution, notice_comment_ids, chat_id, chat_turn_device_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, NULL, ?12, NULL, NULL)",
        rusqlite::params![
            id,
            pipeline_id,
            slug,
            from_version,
            to_version,
            base_id,
            template_id,
            notes,
            json_text(&Value::Array(conflicts.to_vec())),
            json_text(&json!(problems)),
            at,
            json_text(&json!(notice_ids)),
        ],
    )?;
    Ok(())
}

/// `resolveUpdateConflict(db, id, resolution, at)`: closed, its notices resolved, and
/// `messages:changed` pushed where there were any.
pub fn resolve_update_conflict(store: &Store, id: &str, resolution: &str, at: i64) -> Outcome<()> {
    store.begin()?;
    let resolved = (|| -> Outcome<usize> {
        let closed: Vec<Value> = store.write(|connection| {
            Ok(all(
                connection,
                "UPDATE pipeline_update_conflicts SET resolved_at = ?1, resolution = ?2 WHERE (pipeline_update_conflicts.id = ?3 \
                 AND pipeline_update_conflicts.resolved_at IS NULL) RETURNING id",
                &[Sql::Integer(at), bound(resolution), bound(id)],
            )?
            .iter()
            .map(|row| js(&row[0]))
            .collect())
        })?;
        let mut resolved = 0;
        for row in closed {
            let marked = mark_messages_about_resolved(
                store,
                TEMPLATE_CONFLICT_SOURCE,
                row.as_str().unwrap_or_default(),
                Some(&json!(at)),
            )?;
            resolved += marked.as_array().map_or(0, Vec::len);
        }
        Ok(resolved)
    })();
    store.end(resolved.is_ok())?;
    if resolved? > 0 {
        store.push("messages:changed", json!({}));
    }
    Ok(())
}
