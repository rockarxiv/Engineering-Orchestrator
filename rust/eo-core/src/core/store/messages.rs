//! EO's messages to a person that belong to no item (invariant 4, ARCHITECTURE.md §7.1):
//! `db/repos/messagesRepo.ts`, and the sending, revising and resolving of `messages/messages.ts`
//! that the core does, each with its `messages:changed` push.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::ported::items_writes::{handled_by_of, stored_options};

use super::sql::{all, bind, boolean, bound, first, js, json_column, json_text};
use super::{Outcome, Store, Thrown, refuse};

/// `LOCAL_PERSON_ID` (`@eo/core`). // recorded-literal: the constant LOCAL_PERSON_ID from @eo/core
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";
/// `HANDLED_MESSAGE_RETENTION_MS` (`@eo/core`). // recorded-literal: the constant HANDLED_MESSAGE_RETENTION_MS from @eo/core
const HANDLED_MESSAGE_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// `HANDLED_MESSAGES_KEPT_PER_PERSON` (`@eo/core`). // recorded-literal: the constant HANDLED_MESSAGES_KEPT_PER_PERSON from @eo/core
const HANDLED_MESSAGES_KEPT_PER_PERSON: i64 = 100;

const COLUMNS: &str = "id, recipient_id, project_id, job_id, source, body, options, created_at, handled_at, handled_how, answer, handled_by, subject, from_record";

/// `toDomain(row)`: the options `CommentOptionSchema` accepts, how it was handled where that is
/// one of the three, and who handled it where it was answered or dismissed.
fn message_of(row: &[Sql]) -> rusqlite::Result<Value> {
    let handled_how = match &row[9] {
        Sql::Text(how) if ["answered", "dismissed", "resolved"].contains(&how.as_str()) => {
            json!(how)
        }
        _ => Value::Null,
    };
    let handled_by = if handled_how == "answered" || handled_how == "dismissed" {
        handled_by_of(&json_column(&row[11], "messages.handled_by")?).unwrap_or_else(|| {
            if boolean(&row[13]) {
                Value::Null
            } else {
                json!({ "kind": "person" })
            }
        })
    } else {
        Value::Null
    };
    let mut message = Map::new();
    message.insert("id".into(), js(&row[0]));
    message.insert("recipientId".into(), js(&row[1]));
    message.insert("projectId".into(), js(&row[2]));
    message.insert("jobId".into(), js(&row[3]));
    message.insert("source".into(), js(&row[4]));
    message.insert("body".into(), js(&row[5]));
    message.insert(
        "options".into(),
        stored_options(&json_column(&row[6], "messages.options")?),
    );
    message.insert("createdAt".into(), js(&row[7]));
    message.insert("handledAt".into(), js(&row[8]));
    message.insert("handledHow".into(), handled_how);
    message.insert("answer".into(), js(&row[10]));
    message.insert("handledBy".into(), handled_by);
    Ok(Value::Object(message))
}

fn messages_of(rows: &[Vec<Sql>]) -> rusqlite::Result<Value> {
    Ok(Value::Array(
        rows.iter()
            .map(|row| message_of(row))
            .collect::<rusqlite::Result<_>>()?,
    ))
}

// ── MessageSendSchema ───────────────────────────────────────────────

/// zod's issue for a value of the wrong type.
fn invalid_type(path: &[&str], value: Option<&Value>, expected: &str) -> Value {
    json!({
        "expected": expected,
        "code": "invalid_type",
        "path": path,
        "message": format!("Invalid input: expected {expected}, received {}", crate::ported::received(value)),
    })
}

/// zod's issue for a string shorter than one character.
fn too_small(path: &[&str]) -> Value {
    json!({
        "origin": "string",
        "code": "too_small",
        "minimum": 1,
        "inclusive": true,
        "path": path,
        "message": "Too small: expected string to have >=1 characters",
    })
}

/// `z.string().min(1)`, its issue if any.
fn filled_string(path: &[&str], value: Option<&Value>) -> Option<Value> {
    match value {
        Some(Value::String(text)) if text.is_empty() => Some(too_small(path)),
        Some(Value::String(_)) => None,
        other => Some(invalid_type(path, other, "string")),
    }
}

/// `.nullable().optional()` around a check.
fn optional(
    value: Option<&Value>,
    check: impl FnOnce(Option<&Value>) -> Option<Value>,
) -> Option<Value> {
    match value {
        None | Some(Value::Null) => None,
        some => check(some),
    }
}

/// The `ZodError` a failed `parse` throws: its issues, written as zod v4 writes its message.
fn zod_error(issues: Vec<Value>) -> Thrown {
    Thrown(serde_json::to_string_pretty(&Value::Array(issues)).unwrap_or_default())
}

/// `z.array(CommentOptionSchema).nullable().optional()`: the options as parsed (each one's unknown
/// keys dropped), or `None` where one is not an option.
fn parsed_options(value: Option<&Value>) -> Result<Value, Thrown> {
    match value {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(Value::Array(options)) => {
            let mut parsed = Vec::new();
            for option in options {
                match stored_options(&Value::Array(vec![option.clone()])) {
                    Value::Array(mut one) if one.len() == 1 => parsed.push(one.remove(0)),
                    // A union's issue is zod's longest message; no caller of the store passes an
                    // option that is not one, so it is said plainly.
                    _ => return Err(Thrown(format!("not a comment option: {option}"))),
                }
            }
            Ok(Value::Array(parsed))
        }
        other => Err(zod_error(vec![invalid_type(&["options"], other, "array")])),
    }
}

/// `MessageSendSchema.parse(input)`: the fields it keeps, or its error.
fn parse_send(input: &Value) -> Result<Map<String, Value>, Thrown> {
    let Some(fields) = input.as_object() else {
        return Err(zod_error(vec![invalid_type(&[], Some(input), "object")]));
    };
    let get = |key: &str| fields.get(key);
    let nullable_string = |key: &'static str| {
        move |value: Option<&Value>| match value {
            Some(Value::String(_)) => None,
            other => Some(invalid_type(&[key], other, "string")),
        }
    };
    let issues: Vec<Value> = [
        filled_string(&["recipientId"], get("recipientId")),
        optional(get("projectId"), nullable_string("projectId")),
        optional(get("jobId"), nullable_string("jobId")),
        filled_string(&["source"], get("source")),
        filled_string(&["body"], get("body")),
        optional(get("subject"), |value| filled_string(&["subject"], value)),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !issues.is_empty() {
        return Err(zod_error(issues));
    }
    let options = parsed_options(get("options"))?;
    let mut parsed = Map::new();
    for key in ["recipientId", "projectId", "jobId", "source", "body"] {
        if let Some(value) = get(key) {
            parsed.insert(key.into(), value.clone());
        }
    }
    if get("options").is_some() {
        parsed.insert("options".into(), options);
    }
    if let Some(subject) = get("subject") {
        parsed.insert("subject".into(), subject.clone());
    }
    Ok(parsed)
}

/// A number argument, or `Date.now()` where the caller left it out.
fn now_or(store: &Store, now: Option<&Value>) -> Value {
    now.filter(|now| !now.is_null())
        .cloned()
        .unwrap_or_else(|| json!(store.now()))
}

// ── messagesRepo ────────────────────────────────────────────────────

/// `insertMessage` inside a transaction already open: a refusal of the schema rolls it back.
fn insert(
    connection: &Connection,
    input: &Value,
    now: &Value,
    id: &str,
) -> rusqlite::Result<Value> {
    let parsed = parse_send(input).map_err(|thrown| refuse(thrown.0))?;
    let field = |key: &str| {
        parsed
            .get(key)
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or(Value::Null)
    };
    connection.execute(
        &format!("INSERT INTO messages ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, NULL, NULL, ?9, 0)"),
        rusqlite::params_from_iter([
            bound(id),
            bind(&field("recipientId")),
            bind(&field("projectId")),
            bind(&field("jobId")),
            bind(&field("source")),
            bind(&field("body")),
            json_text(&field("options")),
            bind(now),
            bind(&field("subject")),
        ]),
    )?;
    match first(
        connection,
        &format!("SELECT {COLUMNS} FROM messages WHERE id = ?1"),
        &[bound(id)],
    )? {
        Some(row) => message_of(&row),
        None => Err(refuse("insertMessage: the message vanished")),
    }
}

/// `insertMessage(db, input, now, id)`.
pub fn insert_message(
    store: &Store,
    input: &Value,
    now: Option<&Value>,
    id: Option<&str>,
) -> Outcome<Value> {
    let now = now_or(store, now);
    let id = id.map_or_else(|| store.new_id(), str::to_owned);
    store.write(|transaction| insert(transaction, input, &now, &id))
}

/// `getMessage(db, id)`.
pub fn get_message(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        first(
            connection,
            &format!("SELECT {COLUMNS} FROM messages WHERE messages.id = ?1"),
            &[bound(id)],
        )?
        .map(|row| message_of(&row))
        .transpose()
    })
}

/// `listMessagesChangedSince(db, recipientId, cursor, limit)` (EO-726): one person's messages
/// changed strictly after the cursor, oldest change first: the record's half of `record:messages`,
/// ordered by when each was sent or handled and then by id, as every list the record pages is.
pub fn list_messages_changed_since(
    store: &Store,
    recipient_id: &str,
    cursor: &Value,
    limit: &Value,
) -> Outcome<Value> {
    let at = |key: &str| cursor.get(key).map_or(Sql::Null, bind);
    store.read(|connection| {
        messages_of(&all(
            connection,
            &format!(
                "SELECT {COLUMNS} FROM messages WHERE (messages.recipient_id = ?1 AND \
                 (coalesce(messages.handled_at, messages.created_at) > ?2 OR \
                 (coalesce(messages.handled_at, messages.created_at) = ?2 AND messages.id > ?3))) \
                 ORDER BY coalesce(messages.handled_at, messages.created_at), messages.id LIMIT ?4"
            ),
            &[bound(recipient_id), at("ts"), at("id"), bind(limit)],
        )?)
    })
}

/// `listOpenMessageIds(db, recipientId)`: every message of the person's still open.
pub fn list_open_message_ids(store: &Store, recipient_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        Ok(Value::Array(
            all(
                connection,
                "SELECT id FROM messages WHERE (messages.recipient_id = ?1 AND messages.handled_at IS NULL)",
                &[bound(recipient_id)],
            )?
            .iter()
            .map(|row| js(&row[0]))
            .collect(),
        ))
    })
}

/// `markMessageHandled(db, id, how, answer, now, by)`: an open message handled; `undefined`
/// where it was not open.
pub fn mark_message_handled(
    store: &Store,
    id: &str,
    how: &str,
    answer: Option<&Value>,
    now: Option<&Value>,
    by: Option<&Value>,
) -> Outcome<Option<Value>> {
    let now = now_or(store, now);
    let answer = if how == "answered" {
        answer.cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let by = if how == "resolved" {
        Value::Null
    } else {
        by.cloned().unwrap_or_else(|| json!({ "kind": "person" }))
    };
    store.write(|transaction| {
        first(
            transaction,
            &format!(
                "UPDATE messages SET handled_at = ?1, handled_how = ?2, answer = ?3, handled_by = ?4 WHERE (messages.id = ?5 AND messages.handled_at IS NULL) RETURNING {COLUMNS}"
            ),
            &[bind(&now), bound(how), bind(&answer), json_text(&by), bound(id)],
        )?
        .map(|row| message_of(&row))
        .transpose()
    })
}

/// `reviseOpenMessage(db, id, revision, now)`: an open message's words and options replaced, and
/// its time made now; `undefined` where it is not open.
pub fn revise_open_message(
    store: &Store,
    id: &str,
    revision: &Value,
    now: Option<&Value>,
) -> Outcome<Option<Value>> {
    let body = revision.get("body");
    if let Some(issue) = filled_string(&[], body) {
        return Err(zod_error(vec![issue]));
    }
    let options = match revision.get("options") {
        None => None,
        Some(options) => Some(parsed_options(Some(options))?),
    };
    let now = now_or(store, now);
    store.write(|transaction| {
        let mut set = vec!["body = ?1".to_owned()];
        let mut parameters = vec![bind(body.unwrap_or(&Value::Null))];
        if let Some(options) = &options {
            parameters.push(json_text(options));
            set.push(format!("options = ?{}", parameters.len()));
        }
        parameters.push(bind(&now));
        set.push(format!("created_at = ?{}", parameters.len()));
        parameters.push(bound(id));
        first(
            transaction,
            &format!(
                "UPDATE messages SET {} WHERE (messages.id = ?{} AND messages.handled_at IS NULL) RETURNING {COLUMNS}",
                set.join(", "),
                parameters.len()
            ),
            &parameters,
        )?
        .map(|row| message_of(&row))
        .transpose()
    })
}

/// `hasMessageAbout(db, source, subject)`: open or not.
pub fn has_message_about(store: &Store, source: &str, subject: &str) -> Outcome<bool> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT id FROM messages WHERE (messages.source = ?1 AND messages.subject = ?2)",
            &[bound(source), bound(subject)],
        )?
        .is_some())
    })
}

/// `openMessageAbout(db, source, subject)`: the oldest open one.
pub fn open_message_about(store: &Store, source: &str, subject: &str) -> Outcome<Option<Value>> {
    store.read(|connection| {
        first(
            connection,
            &format!(
                "SELECT {COLUMNS} FROM messages WHERE (messages.source = ?1 AND messages.subject = ?2 AND messages.handled_at IS NULL) \
                 ORDER BY messages.created_at ASC, messages.id ASC"
            ),
            &[bound(source), bound(subject)],
        )?
        .map(|row| message_of(&row))
        .transpose()
    })
}

/// `markMessagesAboutResolved(db, source, subject, now)`: every open one resolved, answered.
pub fn mark_messages_about_resolved(
    store: &Store,
    source: &str,
    subject: &str,
    now: Option<&Value>,
) -> Outcome<Value> {
    let now = now_or(store, now);
    store.write(|transaction| {
        messages_of(&all(
            transaction,
            &format!(
                "UPDATE messages SET handled_at = ?1, handled_how = 'resolved', answer = NULL, handled_by = NULL \
                 WHERE (messages.source = ?2 AND messages.subject = ?3 AND messages.handled_at IS NULL) RETURNING {COLUMNS}"
            ),
            &[bind(&now), bound(source), bound(subject)],
        )?)
    })
}

/// `sweepHandledMessages(db, now)`: handled messages past their week, and past the hundred each
/// person keeps, newest kept. How many went.
pub fn sweep_handled_messages(store: &Store, now: Option<&Value>) -> Outcome<usize> {
    let now = crate::ported::js::to_number(&now_or(store, now));
    #[allow(clippy::cast_precision_loss)]
    let before = crate::ported::js::number(now - HANDLED_MESSAGE_RETENTION_MS as f64);
    store.write(|transaction| {
        let expired = transaction.execute(
            "DELETE FROM messages WHERE (messages.handled_at IS NOT NULL AND messages.handled_at <= ?1)",
            [bind(&before)],
        )?;
        let over_cap = transaction.execute(
            "DELETE FROM messages WHERE messages.id IN (
               SELECT id FROM (
                 SELECT messages.id AS id,
                        ROW_NUMBER() OVER (PARTITION BY messages.recipient_id ORDER BY messages.handled_at DESC, messages.id DESC) AS kept
                 FROM messages
                 WHERE messages.handled_at IS NOT NULL
               ) WHERE kept > ?1
             )",
            [HANDLED_MESSAGES_KEPT_PER_PERSON],
        )?;
        Ok(expired + over_cap)
    })
}

// ── messages/messages.ts ────────────────────────────────────────────

fn changed(store: &Store) {
    store.push("messages:changed", json!({}));
}

/// `sendMessage(db, input, now)`.
pub fn send_message(store: &Store, input: &Value, now: Option<&Value>) -> Outcome<Value> {
    let message = insert_message(store, input, now, None)?;
    changed(store);
    Ok(message)
}

/// `sendMessageToAdmins(db, input, now, firstId)`: a job's message to its owner, where the job
/// names one EO knows; otherwise to every administrator, or, with none, to the recipient given.
pub fn send_message_to_admins(
    store: &Store,
    input: &Value,
    now: Option<&Value>,
    first_id: Option<&str>,
) -> Outcome<Value> {
    let now = now_or(store, now);
    let recipients = store.read(|connection| {
        let job_owner = match input.get("jobId").filter(|job| !job.is_null()) {
            None => None,
            Some(job) => first(
                connection,
                "SELECT owner_id FROM jobs WHERE jobs.id = ?1",
                &[bind(job)],
            )?
            .map(|row| js(&row[0])),
        };
        let people = all(
            connection,
            "SELECT id, is_admin FROM people ORDER BY people.created_at, people.id",
            &[],
        )?;
        if let Some(owner) = job_owner
            && people.iter().any(|person| js(&person[0]) == owner)
        {
            return Ok(vec![owner]);
        }
        let admins: Vec<Value> = people
            .iter()
            .filter(|person| boolean(&person[1]))
            .map(|person| js(&person[0]))
            .collect();
        Ok(if admins.is_empty() {
            vec![input.get("recipientId").cloned().unwrap_or(Value::Null)]
        } else {
            admins
        })
    })?;
    let sent = store.write(|transaction| {
        let mut sent = Vec::new();
        for (index, recipient) in recipients.iter().enumerate() {
            let mut addressed = input.as_object().cloned().unwrap_or_default();
            addressed.insert("recipientId".into(), recipient.clone());
            let id = match (index, first_id) {
                (0, Some(first_id)) => first_id.to_owned(),
                _ => store.new_id(),
            };
            sent.push(insert(transaction, &Value::Object(addressed), &now, &id)?);
        }
        Ok(Value::Array(sent))
    })?;
    changed(store);
    Ok(sent)
}

/// `sendMessageHere(db, input, isTheRecord, now)`: to this machine's person, or, on the
/// organisation's record, to its administrators.
pub fn send_message_here(
    store: &Store,
    input: &Value,
    is_the_record: bool,
    now: Option<&Value>,
) -> Outcome<Value> {
    let mut message = input.as_object().cloned().unwrap_or_default();
    message.insert("recipientId".into(), json!(LOCAL_PERSON_ID));
    let message = Value::Object(message);
    if is_the_record {
        send_message_to_admins(store, &message, now, None)
    } else {
        Ok(Value::Array(vec![send_message(store, &message, now)?]))
    }
}

/// `resolveMessage(db, messageId, now)`: an open message resolved without anybody answering it.
pub fn resolve_message(store: &Store, id: &str, now: Option<&Value>) -> Outcome<Option<Value>> {
    let resolved = mark_message_handled(store, id, "resolved", None, now, None)?;
    if resolved.is_some() {
        changed(store);
    }
    Ok(resolved)
}

/// `reviseMessage(db, messageId, revision, now)`.
pub fn revise_message(
    store: &Store,
    id: &str,
    revision: &Value,
    now: Option<&Value>,
) -> Outcome<Option<Value>> {
    let revised = revise_open_message(store, id, revision, now)?;
    if revised.is_some() {
        changed(store);
    }
    Ok(revised)
}

/// `resolveMessagesAbout(db, source, subject, now)`: how many it resolved.
pub fn resolve_messages_about(
    store: &Store,
    source: &str,
    subject: &str,
    now: Option<&Value>,
) -> Outcome<usize> {
    let resolved = mark_messages_about_resolved(store, source, subject, now)?;
    let count = resolved.as_array().map_or(0, Vec::len);
    if count > 0 {
        changed(store);
    }
    Ok(count)
}
