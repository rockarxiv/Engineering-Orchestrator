//! `comments:delete` (`ipc/deleteCommentCommand.ts`, KAN-30): a comment, the replies filed under
//! it, their files, and — where asked — their Jira counterparts.
//!
//! Invariant 4: the thread is the item's conversation, and this is the one way a person takes
//! part of it back. The order is the TypeScript's: locally first, because that is what was
//! asked for (`deleteComment`, which opens the mentions the comments answered, drops their
//! pending Jira pushes and their files, and announces `commentsRemoved`); the stored bytes of
//! managed files after the rows; Jira last, through the pack's door (`call pack.items.
//! deleteJiraComment`, the comment-sized twin of `deleteJiraIssue`), since a token without the
//! permission must not take the local delete with it. `run_events` is never touched.

use std::rc::Rc;

use serde_json::{Value, json};

use crate::core::repo;
use crate::core::store::sql::{all, bind, marks, text};
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::supervisor::seams::Pack;

/// `{ commentId, deleteInJira: z.boolean().default(true) }`.
pub struct DeleteComment {
    pub comment_id: String,
    pub delete_in_jira: bool,
}

/// The payload, in zod's words.
pub fn check(payload: Option<&Value>) -> Result<DeleteComment, Vec<String>> {
    let fields = crate::ported::object(payload)?;
    let mut issues = Vec::new();
    let comment_id = match fields.get("commentId") {
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(crate::ported::expected("string", other));
            None
        }
    };
    let delete_in_jira = match fields.get("deleteInJira") {
        None => Some(true),
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(crate::ported::expected("boolean", other));
            None
        }
    };
    match (comment_id, delete_in_jira) {
        (Some(comment_id), Some(delete_in_jira)) if issues.is_empty() => Ok(DeleteComment {
            comment_id,
            delete_in_jira,
        }),
        _ => Err(issues),
    }
}

fn refused(problem: &str) -> Value {
    json!({ "deleted": false, "deletedCount": 0, "problem": problem, "jira": null })
}

/// `deleteJiraComments(db, context, item, doomed)`: the mirrored comments removed from the
/// item's issue, each failure said, the switch honoured (EO-122).
async fn delete_jira_comments(
    pack: &dyn Pack,
    item: &Value,
    issue_key: &str,
    sync: bool,
    doomed: &[Value],
) -> Outcome<Value> {
    if !sync {
        return Ok(json!({
            "attempted": 0,
            "deleted": 0,
            "problem": format!(
                "{} has Jira sync switched off, so its comments in {issue_key} were left alone.",
                item["key"].as_str().unwrap_or_default()
            ),
        }));
    }
    let mirrored: Vec<&Value> = doomed
        .iter()
        .filter(|comment| !comment["jiraCommentId"].is_null())
        .collect();
    if mirrored.is_empty() {
        return Ok(
            json!({ "attempted": 0, "deleted": 0, "problem": "None of these comments had reached Jira." }),
        );
    }
    let mut deleted = 0;
    let mut problems: Vec<String> = Vec::new();
    for comment in &mirrored {
        let jira_comment_id =
            crate::core::record::remote_record::js_text(&comment["jiraCommentId"]);
        let outcome = pack
            .call(
                "items",
                "deleteJiraComment",
                json!({ "projectId": item["projectId"], "jiraKey": issue_key, "jiraCommentId": jira_comment_id }),
                None,
            )
            .await
            .map_err(Thrown)?;
        match outcome["outcome"].as_str() {
            Some("deleted") => deleted += 1,
            // `jiraFor` refused the project: nothing was attempted past it.
            Some("unconnected") => {
                return Ok(json!({
                    "attempted": mirrored.len(),
                    "deleted": 0,
                    "problem": outcome["problem"],
                }));
            }
            _ => problems.push(format!(
                "{issue_key} comment {jira_comment_id}: {}",
                crate::core::record::remote_record::js_text(&outcome["problem"])
            )),
        }
    }
    Ok(json!({
        "attempted": mirrored.len(),
        "deleted": deleted,
        "problem": if problems.is_empty() {
            Value::Null
        } else {
            json!(format!(
                "{}\n\nWhat is still in Jira will come back on the next sync, because nothing here recognises it any more.",
                problems.join("\n")
            ))
        },
    }))
}

/// `deleteCommentCommand(db, jira, input, storage)` with its registration's push.
pub async fn delete(store: Rc<Store>, pack: Rc<dyn Pack>, input: DeleteComment) -> Outcome<Value> {
    let comment_id = input.comment_id.as_str();
    let Some(comment) = crate::core::store::comments::get_comment(&store, comment_id)? else {
        return Ok(refused("That comment no longer exists."));
    };
    // Read before the rows go: the Jira ids, the issue key and the files.
    let ids = store
        .read(|connection| repo::comments::comment_with_replies(connection, &json!(comment_id)))?;
    let mut doomed = Vec::new();
    for id in &ids {
        if let Some(entry) =
            crate::core::store::comments::get_comment(&store, id.as_str().unwrap_or_default())?
        {
            doomed.push(entry);
        }
    }
    let doomed_ids: Vec<Value> = doomed.iter().map(|entry| entry["id"].clone()).collect();
    let files: Vec<(String, bool)> = if doomed_ids.is_empty() {
        Vec::new()
    } else {
        store.read(|connection| {
            Ok(all(
                connection,
                &format!(
                    "SELECT attachments.storage_path, attachments.managed FROM attachments WHERE attachments.comment_id IN {} ORDER BY attachments.created_at, attachments.id",
                    marks(1, doomed_ids.len())
                ),
                &doomed_ids.iter().map(bind).collect::<Vec<_>>(),
            )?
            .iter()
            .map(|row| {
                (
                    text(&row[0]).unwrap_or_default(),
                    crate::core::store::sql::boolean(&row[1]),
                )
            })
            .collect())
        })?
    };
    let item_id = comment["itemId"].as_str().unwrap_or_default().to_owned();
    let item =
        store.read(|connection| crate::core::store::items::get_item(connection, &item_id))?;

    let deleted = repo::comments::delete_comment(&store, comment_id)?;
    for (path, managed) in &files {
        if *managed {
            let _ = std::fs::remove_file(path);
        }
    }
    let deleted_count = deleted["deletedIds"].as_array().map_or(0, Vec::len);

    let jira = match &item {
        Some(item) if input.delete_in_jira => {
            let (key, sync) = crate::core::roles::discussion_apply::jira_state_of(item);
            match key {
                Some(key) if !item["projectId"].is_null() => {
                    delete_jira_comments(pack.as_ref(), item, &key, sync, &doomed).await?
                }
                _ => Value::Null,
            }
        }
        _ => Value::Null,
    };
    // Every window showing this item, and the project's `!`.
    store.push("items:changed", json!({}));
    Ok(json!({
        "deleted": true,
        "deletedCount": deleted_count,
        "problem": null,
        "jira": jira,
    }))
}
