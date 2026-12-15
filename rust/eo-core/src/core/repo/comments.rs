//! `commentsRepo.ts`'s unwindowed thread read, and `deleteComment` (W7a's leftover,
//! `comments:delete`): a comment and its replies gone for good, the mentions it answered opened
//! again and its Jira pushes dropped, announced as `commentsRemoved`.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::sql::{all, bind, bound, first, marks, text as text_of};
use crate::core::store::{Fired, Outcome, Store, comments};

use super::text;

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        // Only the whole thread: a window (`since`, `pinnedOnly`, `newest`, `before`, `from`) is
        // the thread view's, and not ported here.
        "listCommentsForItem" if windowless(args.get(1)) => {
            comments::list_comments_for_item(store, text(args, 0)).map(Value::Array)
        }
        "deleteComment" => delete_comment(store, text(args, 0)),
        _ => return None,
    })
}

/// Whether a `CommentWindow` narrows nothing.
fn windowless(window: Option<&Value>) -> bool {
    let Some(Value::Object(window)) = window else {
        return true;
    };
    ["since", "pinnedOnly", "newest", "before", "from"]
        .iter()
        .all(|key| match (key, window.get(*key)) {
            (_, None) => true,
            (_, Some(value)) if crate::core::unported::is_undefined(value) => true,
            (&"pinnedOnly", Some(value)) => value != &Value::Bool(true),
            _ => false,
        })
}

/// `commentWithReplies(db, id)`: the comment and every reply under it, depth first.
pub(crate) fn comment_with_replies(
    connection: &Connection,
    id: &Value,
) -> rusqlite::Result<Vec<Value>> {
    let mut ids = vec![id.clone()];
    for child in all(
        connection,
        "SELECT id FROM comments WHERE comments.parent_id = ?1",
        &[bind(id)],
    )? {
        ids.extend(comment_with_replies(
            connection,
            &crate::core::store::sql::js(&child[0]),
        )?);
    }
    Ok(ids)
}

/// `deleteComment(db, id)`: `{ deletedIds }`.
pub fn delete_comment(store: &Store, id: &str) -> Outcome<Value> {
    let item_id = store.read(|connection| {
        Ok(first(
            connection,
            "SELECT item_id FROM comments WHERE comments.id = ?1",
            &[bound(id)],
        )?
        .and_then(|row| text_of(&row[0])))
    })?;
    let now = store.now();
    let new_id = || store.new_id();
    let deleted = store.write(|connection| {
        let ids = comment_with_replies(connection, &Value::String(id.to_owned()))?;
        let parameters: Vec<Sql> = ids.iter().map(bind).collect();
        let within = marks(1, parameters.len());
        connection.execute(
            &format!(
                "UPDATE comment_mentions SET status = 'open', addressed_by = NULL WHERE comment_mentions.addressed_by IN {within}"
            ),
            rusqlite::params_from_iter(parameters.iter()),
        )?;
        connection.execute(
            &format!("DELETE FROM comment_mentions WHERE comment_mentions.comment_id IN {within}"),
            rusqlite::params_from_iter(parameters.iter()),
        )?;
        connection.execute(
            &format!(
                "DELETE FROM outbox WHERE (outbox.kind = 'comment' AND json_extract(outbox.payload, '$.commentId') IN {within})"
            ),
            rusqlite::params_from_iter(parameters.iter()),
        )?;
        super::attachments::delete_attachments_for_comments(connection, &new_id, now, &ids)?;
        connection.execute(
            &format!("DELETE FROM comments WHERE comments.id IN {within}"),
            rusqlite::params_from_iter(parameters.iter()),
        )?;
        Ok(ids)
    })?;
    if let Some(item_id) = item_id
        && !deleted.is_empty()
    {
        store.fire([Fired::CommentsRemoved { item_id }]);
    }
    Ok(json!({ "deletedIds": deleted }))
}
