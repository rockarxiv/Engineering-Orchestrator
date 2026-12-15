//! `attachmentsRepo.ts`'s reads, and the deletion of a comment's files `deleteComment` makes.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::sql::{all, boolean, bound, first, js, marks, text as text_of};
use crate::core::store::{Outcome, Store};

use super::{or_undefined, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getAttachment" => store.read(|c| get_attachment(c, text(args, 0)).map(or_undefined)),
        "listItemAttachments" => store.read(|c| {
            attachments_where(
                c,
                "(attachments.item_id = ?1 AND attachments.comment_id IS NULL)",
                &[bound(text(args, 0))],
            )
            .map(Value::Array)
        }),
        "listAttachmentsForItem" => store.read(|c| {
            attachments_where(c, "attachments.item_id = ?1", &[bound(text(args, 0))])
                .map(Value::Array)
        }),
        _ => return None,
    })
}

const ATTACHMENT_COLUMNS: &str = "attachments.id, attachments.item_id, attachments.comment_id, attachments.storage_path, \
     attachments.name, attachments.mime_type, attachments.size, attachments.managed, \
     jira_attachment_links.jira_attachment_id, attachments.jira_sync_error, attachments.created_at";

const FROM: &str = "FROM attachments LEFT JOIN jira_attachment_links ON jira_attachment_links.attachment_id = attachments.id";

/// `toRecord` (`attachmentRecordOf`).
fn attachment_of(row: &[Sql]) -> Value {
    let mime_type = text_of(&row[5]).unwrap_or_default();
    let managed = boolean(&row[7]);
    json!({
        "id": js(&row[0]),
        "itemId": js(&row[1]),
        "commentId": js(&row[2]),
        "path": js(&row[3]),
        "name": js(&row[4]),
        "mimeType": js(&row[5]),
        "size": js(&row[6]),
        "kind": if mime_type.starts_with("image/") { "image" } else { "file" },
        "origin": if managed { "eo" } else { "legacy" },
        "synchronizationState": "local",
        "managed": managed,
        "jiraAttachmentId": js(&row[8]),
        "jiraSyncError": js(&row[9]),
        "createdAt": js(&row[10]),
    })
}

/// `getAttachment(db, id)`.
pub fn get_attachment(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    Ok(first(
        connection,
        &format!("SELECT {ATTACHMENT_COLUMNS} {FROM} WHERE attachments.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| attachment_of(&row)))
}

/// The attachments `condition` names, oldest first, the id settling a tie.
fn attachments_where(
    connection: &Connection,
    condition: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        &format!(
            "SELECT {ATTACHMENT_COLUMNS} {FROM} WHERE {condition} ORDER BY attachments.created_at, attachments.id"
        ),
        parameters,
    )?
    .iter()
    .map(|row| attachment_of(row))
    .collect())
}

/// `queueAttachmentDeletion(db, row)`: a file's pending upload dropped and, where Jira holds a
/// copy of it on an item mirrored with sync on, its deletion queued once.
fn queue_deletion(
    connection: &Connection,
    row: &[Sql],
    new_id: &dyn Fn() -> String,
    now: i64,
) -> rusqlite::Result<()> {
    let attachment_id = text_of(&row[0]).unwrap_or_default();
    connection.execute(
        "DELETE FROM outbox WHERE (outbox.channel = 'jira' AND outbox.kind = 'attachment_upload' \
             AND json_extract(outbox.payload, '$.attachmentId') = ?1)",
        [&attachment_id],
    )?;
    let Some(jira_attachment_id) = text_of(&row[8]).filter(|id| !id.is_empty()) else {
        return Ok(());
    };
    let item_id = text_of(&row[1]).unwrap_or_default();
    let workspace = first(
        connection,
        "SELECT workspace_id FROM items WHERE items.id = ?1",
        &[bound(&item_id)],
    )?
    .and_then(|row| text_of(&row[0]).filter(|id| !id.is_empty()));
    let (key, sync) = crate::ported::items_writes::jira_state(connection, &item_id)?;
    let Some(workspace) = workspace else {
        return Ok(());
    };
    if key.is_none_or(|key| key.is_empty()) || !sync {
        return Ok(());
    }
    let pending = first(
        connection,
        "SELECT id FROM outbox WHERE (outbox.item_id = ?1 AND outbox.channel = 'jira' AND outbox.kind = 'attachment_delete' \
             AND json_extract(outbox.payload, '$.jiraAttachmentId') = ?2)",
        &[bound(&item_id), bound(&jira_attachment_id)],
    )?;
    if pending.is_some() {
        return Ok(());
    }
    crate::core::store::items::enqueue_outbox_public(
        connection,
        &new_id(),
        now,
        &item_id,
        &workspace,
        "attachment_delete",
        &json!({ "attachmentId": attachment_id, "jiraAttachmentId": jira_attachment_id }),
    )?;
    Ok(())
}

/// `deleteAttachment(db, id)`'s write (W8 C2's `attachments:delete`): its Jira deletion queued,
/// then the row gone.
pub(crate) fn delete_attachments_by_id(
    connection: &Connection,
    new_id: &dyn Fn() -> String,
    now: i64,
    ids: &[Value],
) -> rusqlite::Result<()> {
    for id in ids {
        let Some(row) = first(
            connection,
            &format!("SELECT {ATTACHMENT_COLUMNS} {FROM} WHERE attachments.id = ?1"),
            &[crate::core::store::sql::bind(id)],
        )?
        else {
            continue;
        };
        queue_deletion(connection, &row, new_id, now)?;
        connection.execute(
            "DELETE FROM attachments WHERE attachments.id = ?1",
            [crate::core::store::sql::bind(id)],
        )?;
    }
    Ok(())
}

/// `removeItemAttachment(db, id)`'s write on this machine's own item (W8 C2): told to Jira where
/// `tell_jira`, the row gone, and its removal noted for the record's paging.
pub(crate) fn remove_item_file(
    connection: &Connection,
    record: &Value,
    tell_jira: bool,
    new_id: &dyn Fn() -> String,
    now: i64,
) -> rusqlite::Result<()> {
    let id = record["id"].as_str().unwrap_or_default();
    if tell_jira
        && let Some(row) = first(
            connection,
            &format!("SELECT {ATTACHMENT_COLUMNS} {FROM} WHERE attachments.id = ?1"),
            &[bound(id)],
        )?
    {
        queue_deletion(connection, &row, new_id, now)?;
    }
    connection.execute("DELETE FROM attachments WHERE attachments.id = ?1", [id])?;
    connection.execute(
        "INSERT INTO attachment_removals (attachment_id, item_id, removed_at) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
        rusqlite::params_from_iter([
            bound(id),
            crate::core::store::sql::bind(&record["itemId"]),
            Sql::Integer(now),
        ]),
    )?;
    Ok(())
}

/// `deleteAttachmentsForComments(db, commentIds)`: each file's pending upload dropped and a
/// mirrored one's deletion queued for Jira, then the rows gone.
pub(crate) fn delete_attachments_for_comments(
    connection: &Connection,
    new_id: &dyn Fn() -> String,
    now: i64,
    comment_ids: &[Value],
) -> rusqlite::Result<()> {
    if comment_ids.is_empty() {
        return Ok(());
    }
    let parameters: Vec<Sql> = comment_ids
        .iter()
        .map(crate::core::store::sql::bind)
        .collect();
    let rows = all(
        connection,
        &format!(
            "SELECT {ATTACHMENT_COLUMNS} {FROM} WHERE attachments.comment_id IN {} ORDER BY attachments.created_at, attachments.id",
            marks(1, parameters.len())
        ),
        &parameters,
    )?;
    for row in &rows {
        queue_deletion(connection, row, new_id, now)?;
    }
    connection.execute(
        &format!(
            "DELETE FROM attachments WHERE attachments.comment_id IN {}",
            marks(1, parameters.len())
        ),
        rusqlite::params_from_iter(parameters.iter()),
    )?;
    Ok(())
}
