//! An item as the store hands it back (`getItem`, `db/repos/itemsRepo.ts`), and the small reads
//! about items the writes ask on the way.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value};

use super::sql::{all, boolean, bound, first, js, json_column};

/// The columns `selectItems` reads: the item's own, then its type's slug, label and `container`.
const ITEM_COLUMNS: &str = "items.id, items.key, items.type_id, item_types.slug, item_types.label, item_types.container, \
     items.parent_id, items.workspace_id, items.project_id, items.title, items.body, items.spec, items.pipeline_id, \
     items.step_id, items.pipeline_version_id, items.priority, items.archived_at, items.held_at, items.preview_at, \
     items.trial_at, items.created_by, items.assignee_id, items.created_at, items.updated_at";

/// `getItem(db, id)`: the item joined to its type (an item whose type row is gone is no item),
/// with each of its extensions' data hung on it (`extensionsForItem`).
pub fn get_item(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    let Some(row) = first(
        connection,
        &format!(
            "SELECT {ITEM_COLUMNS} FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE items.id = ?1"
        ),
        &[bound(id)],
    )?
    else {
        return Ok(None);
    };
    let mut extensions = Map::new();
    for extension in all(
        connection,
        "SELECT extension, data FROM item_extensions WHERE item_extensions.item_id = ?1",
        &[bound(id)],
    )? {
        let name = match &extension[0] {
            Sql::Text(name) => name.clone(),
            other => js(other).to_string(),
        };
        extensions.insert(name, json_column(&extension[1], "item_extensions.data")?);
    }
    let field = |index: usize| js(&row[index]);
    let mut item = Map::new();
    item.insert("id".into(), field(0));
    item.insert("key".into(), field(1));
    item.insert("typeId".into(), field(2));
    item.insert("type".into(), field(3));
    item.insert("typeLabel".into(), field(4));
    item.insert("container".into(), Value::Bool(boolean(&row[5])));
    item.insert("parentId".into(), field(6));
    item.insert("workspaceId".into(), field(7));
    item.insert("projectId".into(), field(8));
    item.insert("title".into(), field(9));
    item.insert("body".into(), field(10));
    item.insert("spec".into(), json_column(&row[11], "items.spec")?);
    item.insert("pipelineId".into(), field(12));
    item.insert("stepId".into(), field(13));
    item.insert("pipelineVersionId".into(), field(14));
    item.insert("priority".into(), field(15));
    item.insert("extensions".into(), Value::Object(extensions));
    item.insert("archivedAt".into(), field(16));
    item.insert("heldAt".into(), field(17));
    item.insert("previewAt".into(), field(18));
    item.insert("trialAt".into(), field(19));
    item.insert("createdBy".into(), field(20));
    item.insert("assigneeId".into(), field(21));
    item.insert("createdAt".into(), field(22));
    item.insert("updatedAt".into(), field(23));
    Ok(Some(Value::Object(item)))
}

/// `jiraStateFor(db, itemId)`, as far as a write's Jira gate asks: the issue's key (where it is a
/// non-empty one) and whether its sync is on.
pub(super) fn jira_gate(connection: &Connection, item_id: &str) -> rusqlite::Result<(bool, bool)> {
    let (key, sync) = crate::ported::items_writes::jira_state(connection, item_id)?;
    Ok((key.is_some_and(|key| !key.is_empty()), sync))
}

/// The item's `workspace_id`, where it has a non-empty one (`item?.workspaceId` as a gate reads it).
pub(super) fn workspace_of(
    connection: &Connection,
    item_id: &str,
) -> rusqlite::Result<Option<String>> {
    Ok(first(
        connection,
        "SELECT workspace_id FROM items WHERE id = ?1",
        &[bound(item_id)],
    )?
    .and_then(|row| match row.into_iter().next() {
        Some(Sql::Text(workspace)) if !workspace.is_empty() => Some(workspace),
        _ => None,
    }))
}

/// `enqueueOutbox(db, input)`, for the repo's writes (`core::repo`).
pub(crate) fn enqueue_outbox_public(
    connection: &Connection,
    id: &str,
    now: i64,
    item_id: &str,
    workspace_id: &str,
    kind: &str,
    payload: &Value,
) -> rusqlite::Result<()> {
    enqueue_outbox(connection, id, now, item_id, workspace_id, kind, payload)
}

/// `enqueueOutbox(db, input)`: due now, with no attempts.
pub(super) fn enqueue_outbox(
    connection: &Connection,
    id: &str,
    now: i64,
    item_id: &str,
    workspace_id: &str,
    kind: &str,
    payload: &Value,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO outbox (id, item_id, workspace_id, channel, kind, payload, attempts, next_attempt_at, last_error, created_at) \
         VALUES (?1, ?2, ?3, 'jira', ?4, ?5, 0, ?6, NULL, ?6)",
        rusqlite::params![
            id,
            item_id,
            workspace_id,
            kind,
            crate::ported::agents_writes::js_stringify(payload),
            now
        ],
    )?;
    Ok(())
}
