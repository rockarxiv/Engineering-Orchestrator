//! Comments and their mentions (`db/repos/commentsRepo.ts`, with the attachment writes of
//! `db/repos/attachmentsRepo.ts` a comment makes): the only channel for an item's conversation
//! (invariant 4), and the open mentions `!` is derived from (invariant 6, never stored).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::ported::items_writes::{
    Who, mention_tokens, normalized_mention, stored_options, viewer_for,
};

use super::items::{enqueue_outbox, jira_gate, workspace_of};
use super::sql::{all, bind, boolean, bound, first, js, json_column, json_text, text};
use super::{Fired, Outcome, Store, Thrown, refuse};

/// The comment read joined to its Jira link (`selectComments`).
const COMMENT_COLUMNS: &str = "comments.id, comments.item_id, comments.author_type, comments.author_id, comments.run_id, \
     comments.parent_id, comments.body, comments.kind, comments.options, comments.attachments, comments.pinned, \
     jira_comment_links.jira_comment_id, comments.created_at";

/// `commentToDomain(row, listAttachmentsForComment(…))`, from a `COMMENT_COLUMNS` row.
fn comment_of(connection: &Connection, row: &[Sql]) -> rusqlite::Result<Value> {
    let id = text(&row[0]).unwrap_or_default();
    let options = json_column(&row[8], "comments.options")?;
    json_column(&row[9], "comments.attachments")?;
    let mut comment = Map::new();
    comment.insert("id".into(), js(&row[0]));
    comment.insert("itemId".into(), js(&row[1]));
    comment.insert("authorType".into(), js(&row[2]));
    comment.insert("authorId".into(), js(&row[3]));
    comment.insert("runId".into(), js(&row[4]));
    comment.insert("parentId".into(), js(&row[5]));
    comment.insert("body".into(), js(&row[6]));
    comment.insert("kind".into(), js(&row[7]));
    comment.insert("options".into(), stored_options(&options));
    comment.insert(
        "attachments".into(),
        Value::Array(attachments_of_comment(connection, &id)?),
    );
    comment.insert("pinned".into(), Value::Bool(boolean(&row[10])));
    comment.insert("jiraCommentId".into(), js(&row[11]));
    comment.insert("createdAt".into(), js(&row[12]));
    Ok(Value::Object(comment))
}

/// One comment's raw row, joined to its link.
fn comment_row(connection: &Connection, id: &str) -> rusqlite::Result<Option<Vec<Sql>>> {
    first(
        connection,
        &format!(
            "SELECT {COMMENT_COLUMNS} FROM comments LEFT JOIN jira_comment_links ON jira_comment_links.comment_id = comments.id WHERE comments.id = ?1"
        ),
        &[bound(id)],
    )
}

/// `getComment(db, id)`.
pub fn get_comment(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|transaction| {
        comment_row(transaction, id)?
            .map(|row| comment_of(transaction, &row))
            .transpose()
    })
}

// ── Attachments a comment carries ───────────────────────────────────

/// `toRecord` (`attachmentRecordOf`): an attachment row, joined to its Jira link.
fn attachment_of(row: &[Sql]) -> Value {
    let mime_type = text(&row[5]).unwrap_or_default();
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

const ATTACHMENT_COLUMNS: &str = "attachments.id, attachments.item_id, attachments.comment_id, attachments.storage_path, \
     attachments.name, attachments.mime_type, attachments.size, attachments.managed, \
     jira_attachment_links.jira_attachment_id, attachments.jira_sync_error, attachments.created_at";

/// `listAttachmentsForComment(db, commentId)`: oldest first, the id settling a tie.
fn attachments_of_comment(
    connection: &Connection,
    comment_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        &format!(
            "SELECT {ATTACHMENT_COLUMNS} FROM attachments LEFT JOIN jira_attachment_links ON jira_attachment_links.attachment_id = attachments.id \
             WHERE attachments.comment_id = ?1 ORDER BY attachments.created_at, attachments.id"
        ),
        &[bound(comment_id)],
    )?
    .iter()
    .map(|row| attachment_of(row))
    .collect())
}

/// `insertAttachments(db, records)`: each file, and the Jira link of one that came from Jira.
fn insert_attachments(
    connection: &Connection,
    now: i64,
    item_id: &Value,
    comment_id: &str,
    records: &[Value],
) -> rusqlite::Result<()> {
    for record in records {
        let get = |key: &str| record.get(key).cloned().unwrap_or(Value::Null);
        let or = |key: &str, fallback: Value| match record.get(key) {
            None | Some(Value::Null) => fallback,
            Some(value) => value.clone(),
        };
        connection.execute(
            "INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, jira_sync_error, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params_from_iter([
                bind(&get("id")),
                bind(item_id),
                bound(comment_id),
                bind(&get("storagePath")),
                bind(&get("name")),
                bind(&get("mimeType")),
                bind(&get("size")),
                bind(&or("managed", Value::Bool(true))),
                bind(&or("jiraSyncError", Value::Null)),
                bind(&or("createdAt", Value::from(now))),
            ]),
        )?;
    }
    for record in records {
        if let Some(jira) = record
            .get("jiraAttachmentId")
            .filter(|jira| !jira.is_null())
        {
            connection.execute(
                "INSERT INTO jira_attachment_links (attachment_id, jira_attachment_id) VALUES (?1, ?2)",
                rusqlite::params_from_iter([bind(record.get("id").unwrap_or(&Value::Null)), bind(jira)]),
            )?;
        }
    }
    Ok(())
}

/// `queueAttachmentUpload(db, id)`: one local file queued for Jira once, where its item is
/// mirrored with sync on and nothing is queued for it already.
pub(crate) fn queue_attachment_upload(
    store: &Store,
    connection: &Connection,
    now: i64,
    id: &Value,
) -> rusqlite::Result<bool> {
    let Some(attachment) = first(
        connection,
        &format!(
            "SELECT {ATTACHMENT_COLUMNS} FROM attachments LEFT JOIN jira_attachment_links ON jira_attachment_links.attachment_id = attachments.id WHERE attachments.id = ?1"
        ),
        &[bind(id)],
    )?
    else {
        return Ok(false);
    };
    if !matches!(attachment[8], Sql::Null) {
        return Ok(false);
    }
    let item_id = text(&attachment[1]).unwrap_or_default();
    let workspace = workspace_of(connection, &item_id)?;
    let (key, sync) = jira_gate(connection, &item_id)?;
    let (true, Some(workspace), true) = (key, workspace, sync) else {
        return Ok(false);
    };
    let pending = first(
        connection,
        "SELECT id FROM outbox WHERE (item_id = ?1 AND channel = 'jira' AND kind = 'attachment_upload' AND json_extract(payload, '$.attachmentId') = ?2)",
        &[bound(&item_id), bind(id)],
    )?;
    if pending.is_some() {
        return Ok(false);
    }
    enqueue_outbox(
        connection,
        &store.new_id(),
        now,
        &item_id,
        &workspace,
        "attachment_upload",
        &json!({ "attachmentId": id }),
    )?;
    Ok(true)
}

// ── Mentions ────────────────────────────────────────────────────────

/// A mention's target before it is written: its type, and the key `dedupeMentionTargets` reads.
enum Target {
    /// A person, named or "whoever this machine is" (`None`).
    Human(Option<Value>),
    Agent(Value),
}

impl Target {
    fn key(&self) -> String {
        match self {
            Target::Human(None) => "human".into(),
            Target::Human(Some(person)) => format!("human:{}", template(person)),
            Target::Agent(agent) => format!("agent:{}", template(agent)),
        }
    }

    /// An explicit `MentionTarget`.
    fn of(value: &Value) -> Target {
        match value.get("type").and_then(Value::as_str) {
            Some("human") => Target::Human(
                value
                    .get("personId")
                    .filter(|person| !person.is_null())
                    .cloned(),
            ),
            _ => Target::Agent(value.get("agentId").cloned().unwrap_or(Value::Null)),
        }
    }
}

/// A value as a template literal writes it.
fn template(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => {
            crate::ported::js::number(number.as_f64().unwrap_or(f64::NAN)).to_string()
        }
        other => other.to_string(),
    }
}

/// `resolveBodyMentions`: `@user` and `@human` are the person; any other token is the first live
/// agent, in the table's order, whose role or name it normalises to; anything else stays text.
fn body_mentions(connection: &Connection, body: &str) -> rusqlite::Result<Vec<Target>> {
    let tokens = mention_tokens(body);
    if tokens.is_empty() {
        return Ok(Vec::new());
    }
    let mut agents = Vec::new();
    for row in all(
        connection,
        "SELECT id, name, role, archived_at, config FROM agents",
        &[],
    )? {
        json_column(&row[4], "agents.config")?;
        if !matches!(row[3], Sql::Null) {
            continue;
        }
        let normal = |value: &Sql| normalized_mention(&text(value).unwrap_or_default());
        agents.push((js(&row[0]), normal(&row[1]), normal(&row[2])));
    }
    let mut targets = Vec::new();
    for token in tokens {
        let normalized = normalized_mention(token);
        if normalized == "user" || normalized == "human" {
            targets.push(Target::Human(None));
            continue;
        }
        // `mentionMatches`: the empty normalisation addresses nobody.
        if normalized.is_empty() {
            continue;
        }
        if let Some((id, _, _)) = agents
            .iter()
            .find(|(_, name, role)| *role == normalized || *name == normalized)
        {
            targets.push(Target::Agent(id.clone()));
        }
    }
    Ok(targets)
}

/// `settlementsOf`: the settled rows, as `notifyMentionSettled` takes them.
fn settlements(
    item_id: &Value,
    rows: &[Vec<Sql>],
    status: &str,
    addressed_by: Option<&str>,
) -> Vec<Fired> {
    rows.iter()
        .map(|row| Fired::MentionSettled {
            comment_id: text(&row[0]).unwrap_or_default(),
            item_id: template(item_id),
            target_type: text(&row[1]).unwrap_or_default(),
            target_id: text(&row[2]),
            status: status.into(),
            addressed_by: addressed_by.map(str::to_owned),
        })
        .collect()
}

/// `resolveMentionsForComment`: the open mentions a comment answers — its author's own, under the
/// comment it replies to or anywhere on the item, never one on a comment carrying an action. An
/// output answers nothing, nor does EO's or a module's own note, nor a comment read from Jira.
fn resolve_for_comment(
    connection: &Connection,
    now: i64,
    row: &[Sql],
) -> rusqlite::Result<Vec<Fired>> {
    let comment_id = text(&row[0]).unwrap_or_default();
    let item_id = js(&row[1]);
    let author_type = text(&row[2]);
    if text(&row[7]).as_deref() == Some("output") {
        return Ok(Vec::new());
    }
    let target_type = match author_type.as_deref() {
        Some(kind @ ("human" | "agent")) => kind,
        _ => return Ok(Vec::new()),
    };
    if !matches!(row[11], Sql::Null) {
        return Ok(Vec::new());
    }
    let answered_by = match (target_type, &row[3]) {
        ("agent", author) => author.clone(),
        (_, Sql::Null) => viewer_for(connection, &template(&item_id))?.bound(),
        (_, author) => author.clone(),
    };
    let (scope, scoped) = match &row[5] {
        Sql::Null => (
            "comment_mentions.comment_id in (select comments.id from comments where comments.item_id = ?4)",
            bind(&item_id),
        ),
        parent => ("comment_mentions.comment_id = ?4", parent.clone()),
    };
    let condition = format!(
        "(comment_mentions.status = 'open' AND comment_mentions.target_type = ?1 AND comment_mentions.target_id = ?2 AND {scope} AND \
         comment_mentions.comment_id not in (select comments.id from comments, json_each(comments.options) as offered \
         where comments.item_id = ?3 and json_extract(comments.options, offered.fullkey || '.kind') = 'open'))"
    );
    let parameters = [bound(target_type), answered_by, bind(&item_id), scoped];
    let closing = all(
        connection,
        &format!(
            "SELECT comment_id, target_type, target_id, status, addressed_by, settled_at FROM comment_mentions WHERE {condition}"
        ),
        &parameters,
    )?;
    let mut updating = parameters.to_vec();
    updating.push(bound(&comment_id));
    updating.push(Sql::Integer(now));
    connection.execute(
        &format!("UPDATE comment_mentions SET status = 'addressed', addressed_by = ?5, settled_at = ?6 WHERE {condition}"),
        rusqlite::params_from_iter(updating),
    )?;
    Ok(settlements(
        &item_id,
        &closing,
        "addressed",
        Some(&comment_id),
    ))
}

// ── postComment ─────────────────────────────────────────────────────

/// The comment's own row: `(id, itemId, authorType, authorId, runId, parentId, body, kind,
/// options, pinned, createdAt)`, no files yet and never pinned at a time.
fn insert_comment(connection: &Connection, row: [Sql; 11]) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, pinned_at, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '[]', ?10, NULL, ?11)",
        rusqlite::params_from_iter(row),
    )?;
    Ok(())
}

/// `postComment(db, { itemId, author: { type: "engine" }, kind: "note", body, parseBodyMentions:
/// false })` inside a caller's transaction: what [`post_comment`] writes for EO's own note, which
/// mentions nobody, settles nothing and is never mirrored, so the row is all of it. The
/// `commentPosted` announcement is the caller's, once its transaction commits. The jobs' webhook
/// payload note and the archive sweep's note write through it (F1b: they had a copy of their own).
pub fn post_engine_note_in(
    connection: &Connection,
    id: &str,
    item_id: &str,
    body: &str,
    now: i64,
) -> rusqlite::Result<()> {
    insert_comment(
        connection,
        [
            bound(id),
            bound(item_id),
            bound("engine"),
            Sql::Null,
            Sql::Null,
            Sql::Null,
            bound(body),
            bound("note"),
            Sql::Null,
            Sql::Integer(0),
            Sql::Integer(now),
        ],
    )
}

/// `postComment(db, input)`: the comment, its files, its mentions, the mentions it answers, and
/// its Jira mirror where this installation owns it; announced once committed.
pub fn post_comment(store: &Store, input: &Value) -> Outcome<Value> {
    let Some(fields) = input.as_object() else {
        return Err(Thrown(
            "Cannot read properties of undefined (reading 'itemId')".into(),
        ));
    };
    let item_id = fields.get("itemId").cloned().unwrap_or(Value::Null);
    let ours = !store.is_replica(Some(&template(&item_id)));
    let flag = |key: &str| fields.get(key) == Some(&Value::Bool(true));
    let stays_here = flag("staysHere");
    let ends_run = flag("endsRun");
    let (comment, settled) = store.write(|transaction| {
        let now = store.now();
        let nullish = |key: &str| fields.get(key).filter(|value| !value.is_null()).cloned();
        let id = nullish("id").map_or_else(|| store.new_id(), |id| template(&id));
        let author = fields.get("author").cloned().unwrap_or(Value::Null);
        let author_type = author.get("type").cloned().unwrap_or(Value::Null);
        let author_id = match author_type.as_str() {
            Some("agent") => author.get("agentId").cloned().unwrap_or(Value::Null),
            Some("human") => author.get("personId").cloned().unwrap_or(Value::Null),
            _ => Value::Null,
        };
        let options = nullish("options").unwrap_or(Value::Null);
        insert_comment(
            transaction,
            [
                bound(&id),
                bind(&item_id),
                bind(&author_type),
                bind(&author_id),
                bind(&nullish("runId").unwrap_or(Value::Null)),
                bind(&nullish("parentId").unwrap_or(Value::Null)),
                bind(fields.get("body").unwrap_or(&Value::Null)),
                bind(&nullish("kind").unwrap_or_else(|| json!("note"))),
                json_text(&options),
                bind(&nullish("pinned").unwrap_or(Value::Bool(false))),
                bind(&nullish("createdAt").unwrap_or_else(|| Value::from(now))),
            ],
        )?;
        if let Some(jira) = fields.get("jiraCommentId") {
            transaction.execute(
                "INSERT INTO jira_comment_links (comment_id, jira_comment_id) VALUES (?1, ?2)",
                rusqlite::params_from_iter([bound(&id), bind(jira)]),
            )?;
        }

        let records = match fields.get("attachmentRecords") {
            Some(Value::Array(records)) => records.clone(),
            _ => Vec::new(),
        };
        insert_attachments(transaction, now, &item_id, &id, &records)?;

        // The body's tokens, then the explicit mentions, deduplicated, then one row per target:
        // "whoever this machine is" written once however it is named.
        let mut targets = if fields.get("parseBodyMentions") == Some(&Value::Bool(false)) {
            Vec::new()
        } else {
            body_mentions(transaction, fields.get("body").and_then(Value::as_str).unwrap_or_default())?
        };
        if let Some(Value::Array(mentions)) = fields.get("mentions") {
            targets.extend(mentions.iter().map(Target::of));
        }
        let mut seen: Vec<String> = Vec::new();
        let mut written: Vec<String> = Vec::new();
        for target in &targets {
            if seen.contains(&target.key()) {
                continue;
            }
            seen.push(target.key());
            let (target_type, target_id): (&str, Who) = match target {
                Target::Agent(agent) => ("agent", Who::Id(template(agent))),
                Target::Human(Some(person)) => ("human", Who::Id(template(person))),
                Target::Human(None) => ("human", viewer_for(transaction, &template(&item_id))?),
            };
            let key = format!("{target_type}:{}", target_id.written());
            if written.contains(&key) {
                continue;
            }
            written.push(key);
            let target_sql = match target {
                Target::Agent(agent) | Target::Human(Some(agent)) => bind(agent),
                Target::Human(None) => target_id.bound(),
            };
            transaction.execute(
                "INSERT INTO comment_mentions (comment_id, target_type, target_id, status, addressed_by) VALUES (?1, ?2, ?3, 'open', NULL)",
                rusqlite::params_from_iter([bound(&id), bound(target_type), target_sql]),
            )?;
        }

        let Some(row) = comment_row(transaction, &id)? else {
            return Err(refuse(format!("postComment: comment {id} vanished")));
        };
        let settled = if fields.get("resolveMentions") == Some(&Value::Bool(false)) {
            Vec::new()
        } else {
            resolve_for_comment(transaction, now, &row)?
        };

        // The Jira mirror: not EO's own note, not one read from Jira, not one that stays here, on
        // an item this installation owns, mirrored with sync on.
        let workspace = workspace_of(transaction, &template(&item_id))?;
        let (key, sync) = jira_gate(transaction, &template(&item_id))?;
        if let (true, true, Some(workspace), true, false, false, false) = (
            ours,
            key,
            workspace,
            sync,
            author_type == "engine",
            fields.contains_key("jiraCommentId"),
            stays_here,
        ) {
            enqueue_outbox(
                transaction,
                &store.new_id(),
                now,
                &template(&item_id),
                &workspace,
                "comment",
                &json!({ "commentId": id, "authorType": author_type, "body": fields.get("body") }),
            )?;
        }
        for record in &records {
            if ours && !stays_here {
                queue_attachment_upload(store, transaction, now, record.get("id").unwrap_or(&Value::Null))?;
            }
        }
        Ok((comment_of(transaction, &row)?, settled))
    })?;
    let mut fired = vec![Fired::CommentPosted {
        comment: comment.clone(),
        stays_here,
        ends_run,
    }];
    fired.extend(settled);
    store.fire(fired);
    Ok(comment)
}

/// `postOutputComment(db, input)`: an output, superseding the item's current one (or the comment
/// the caller names), whose `@` tokens are text unless the caller says otherwise.
pub fn post_output_comment(store: &Store, input: &Value) -> Outcome<Value> {
    let mut fields = input.as_object().cloned().unwrap_or_default();
    let superseded = match fields.get("parentId").filter(|parent| !parent.is_null()) {
        Some(parent) => parent.clone(),
        None => {
            let item_id = fields.get("itemId").cloned().unwrap_or(Value::Null);
            store.read(|connection| {
                Ok(first(
                    connection,
                    "SELECT comments.id FROM comments LEFT JOIN jira_comment_links ON jira_comment_links.comment_id = comments.id \
                     WHERE (comments.item_id = ?1 AND comments.kind = 'output') ORDER BY comments.created_at DESC, comments.id DESC LIMIT 1",
                    &[bind(&item_id)],
                )?
                .map_or(Value::Null, |row| js(&row[0])))
            })?
        }
    };
    fields.insert("kind".into(), json!("output"));
    fields.insert("parentId".into(), superseded);
    if fields.get("parseBodyMentions").is_none_or(Value::is_null) {
        fields.insert("parseBodyMentions".into(), Value::Bool(false));
    }
    post_comment(store, &Value::Object(fields))
}

// ── The mention writes ──────────────────────────────────────────────

/// `resolveMentions(db, commentId)`: the comment's author's own open mentions on its item,
/// answered by it.
pub fn resolve_mentions(store: &Store, comment_id: &str) -> Outcome<()> {
    let settled = store.write(|transaction| {
        let Some(row) = comment_row(transaction, comment_id)? else {
            return Err(refuse(format!(
                "resolveMentions: comment {comment_id} not found"
            )));
        };
        resolve_for_comment(transaction, store.now(), &row)
    })?;
    store.fire(settled);
    Ok(())
}

/// `settleMention(db, input)`: one mention's status as somewhere else has it, written where the
/// row is. Announces nothing: it is the record's ruling being copied here.
pub fn settle_mention(store: &Store, input: &Value) -> Outcome<()> {
    let get = |key: &str| input.get(key).cloned().unwrap_or(Value::Null);
    let status = get("status");
    let settled_at = if status == "open" {
        Sql::Null
    } else {
        Sql::Integer(store.now())
    };
    let target_id = get("targetId");
    store.write(|transaction| {
        let target = if target_id.is_null() {
            "comment_mentions.target_id IS NULL"
        } else {
            "comment_mentions.target_id = ?6"
        };
        let mut parameters = vec![
            bind(&status),
            bind(&get("addressedBy")),
            settled_at.clone(),
            bind(&get("commentId")),
            bind(&get("targetType")),
        ];
        if !target_id.is_null() {
            parameters.push(bind(&target_id));
        }
        transaction.execute(
            &format!(
                "UPDATE comment_mentions SET status = ?1, addressed_by = ?2, settled_at = ?3 WHERE (comment_mentions.comment_id = ?4 AND comment_mentions.target_type = ?5 AND {target})"
            ),
            rusqlite::params_from_iter(parameters),
        )?;
        Ok(())
    })
}

/// `askAgentAbout(db, commentId, agentId)`: asks an agent about a comment already written, only
/// if it was never asked about it here. Whether it asked.
pub fn ask_agent_about(store: &Store, comment_id: &str, agent_id: &str) -> Outcome<bool> {
    store.write(|transaction| {
        let asked = first(
            transaction,
            "SELECT comment_id FROM comment_mentions WHERE (comment_id = ?1 AND target_type = 'agent' AND target_id = ?2)",
            &[bound(comment_id), bound(agent_id)],
        )?;
        if asked.is_some() {
            return Ok(false);
        }
        transaction.execute(
            "INSERT INTO comment_mentions (comment_id, target_type, target_id, status, addressed_by) VALUES (?1, 'agent', ?2, 'open', NULL)",
            [comment_id, agent_id],
        )?;
        Ok(true)
    })
}

/// The open mentions `condition` picks on a comment, dismissed and announced.
fn dismiss(store: &Store, comment_id: &str, condition: &str, parameters: &[Sql]) -> Outcome<()> {
    let settled = store.write(|transaction| {
        let closing = all(
            transaction,
            &format!("SELECT comment_id, target_type, target_id, status, addressed_by, settled_at FROM comment_mentions WHERE {condition}"),
            parameters,
        )?;
        let mut updating = parameters.to_vec();
        updating.push(Sql::Integer(store.now()));
        transaction.execute(
            &format!(
                "UPDATE comment_mentions SET status = 'dismissed', addressed_by = NULL, settled_at = ?{} WHERE {condition}",
                parameters.len() + 1
            ),
            rusqlite::params_from_iter(updating),
        )?;
        let item = first(transaction, "SELECT item_id FROM comments WHERE id = ?1", &[bound(comment_id)])?;
        Ok(item.map(|row| settlements(&js(&row[0]), &closing, "dismissed", None)))
    })?;
    store.fire(settled.unwrap_or_default());
    Ok(())
}

/// `dismissOpenMentionsForComment(db, commentId)`: a deliberate stop dismisses every open request
/// on the comment, rather than letting the scheduler restart it.
pub fn dismiss_open_mentions_for_comment(store: &Store, comment_id: &str) -> Outcome<()> {
    dismiss(
        store,
        comment_id,
        "(comment_mentions.comment_id = ?1 AND comment_mentions.status = 'open')",
        &[bound(comment_id)],
    )
}

/// `dismissOpenMentionForAgent(db, commentId, agentId)`: one agent's open mention on a comment,
/// leaving every other target on it alone (EO-135).
pub fn dismiss_open_mention_for_agent(
    store: &Store,
    comment_id: &str,
    agent_id: &str,
) -> Outcome<()> {
    dismiss(
        store,
        comment_id,
        "(comment_mentions.comment_id = ?1 AND comment_mentions.status = 'open' AND comment_mentions.target_type = 'agent' AND comment_mentions.target_id = ?2)",
        &[bound(comment_id), bound(agent_id)],
    )
}

/// `setCommentPinned(db, commentId, pinned, { staysHere, at })`: pinned comments survive context
/// truncation (E-06). Announced unless it stays here; nothing at all for a comment not there.
pub fn set_comment_pinned(
    store: &Store,
    comment_id: &str,
    pinned: bool,
    options: &Value,
) -> Outcome<()> {
    let at = options.get("at").filter(|at| !at.is_null()).cloned();
    let item = store.write(|transaction| {
        let at = at.as_ref().map_or_else(|| Sql::Integer(store.now()), bind);
        let changed = transaction.execute(
            "UPDATE comments SET pinned = ?1, pinned_at = ?2 WHERE id = ?3",
            rusqlite::params_from_iter([Sql::Integer(i64::from(pinned)), at, bound(comment_id)]),
        )?;
        if changed == 0 {
            return Ok(None);
        }
        Ok(first(
            transaction,
            "SELECT item_id FROM comments WHERE id = ?1",
            &[bound(comment_id)],
        )?
        .map(|row| js(&row[0])))
    })?;
    if let Some(item_id) = item
        && options.get("staysHere") != Some(&Value::Bool(true))
    {
        store.fire([Fired::CommentPinned {
            comment_id: comment_id.to_owned(),
            item_id: template(&item_id),
            pinned,
        }]);
    }
    Ok(())
}

/// `listCommentsForItem(db, itemId)`, unwindowed: the item's thread, oldest first, ties by id,
/// each with its files (W7c: what the roles read a thread with).
pub fn list_comments_for_item(store: &Store, item_id: &str) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        all(
            connection,
            &format!(
                "SELECT {COMMENT_COLUMNS} FROM comments LEFT JOIN jira_comment_links ON jira_comment_links.comment_id = comments.id \
                 WHERE comments.item_id = ?1 ORDER BY comments.created_at, comments.id"
            ),
            &[bound(item_id)],
        )?
        .iter()
        .map(|row| comment_of(connection, row))
        .collect()
    })
}

// ── The reads the scheduler asks ────────────────────────────────────

/// `listMentionsForComment(db, commentId)`.
pub fn list_mentions_for_comment(store: &Store, comment_id: &str) -> Outcome<Value> {
    store.read(|transaction| {
        Ok(Value::Array(
            all(
                transaction,
                "SELECT comment_id, target_type, target_id, status, addressed_by, settled_at FROM comment_mentions WHERE comment_mentions.comment_id = ?1",
                &[bound(comment_id)],
            )?
            .iter()
            .map(|row| {
                json!({
                    "commentId": js(&row[0]),
                    "targetType": js(&row[1]),
                    "targetId": js(&row[2]),
                    "status": js(&row[3]),
                    "addressedBy": js(&row[4]),
                })
            })
            .collect(),
        ))
    })
}

/// `listOpenAgentMentions(db)`: every open mention of an agent, oldest comment first, a comment's
/// by agent id (EO-554).
pub fn list_open_agent_mentions(store: &Store) -> Outcome<Value> {
    store.read(|transaction| {
        Ok(Value::Array(
            all(
                transaction,
                "select c.item_id as \"itemId\", c.id as \"commentId\", c.author_type as \"authorType\", c.author_id as \"authorId\", \
                 c.body as \"body\", m.target_id as \"agentId\", i.step_id as \"stepId\" \
                 from comment_mentions m join comments c on c.id = m.comment_id left join items i on i.id = c.item_id \
                 where m.status = 'open' and m.target_type = 'agent' and m.target_id is not null \
                 order by c.created_at, c.id, m.target_id",
                &[],
            )?
            .iter()
            .map(|row| {
                json!({
                    "itemId": js(&row[0]),
                    "commentId": js(&row[1]),
                    "authorType": js(&row[2]),
                    "authorId": js(&row[3]),
                    "body": js(&row[4]),
                    "agentId": js(&row[5]),
                    "stepId": js(&row[6]),
                })
            })
            .collect(),
        ))
    })
}
