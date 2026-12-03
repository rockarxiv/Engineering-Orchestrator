//! The organisation record's message readers and writers on a replica (W7a's leftovers,
//! `messagesRepo.ts`): a message as the record has it written here, the copies the record no
//! longer holds forgotten, and one message's row deleted. `lastMover`, `hasTransition`,
//! `runsNeedingSync` and `listRunEventsSince` are with their tables (`transitions`, `runs`).

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::store::sql::{all, bind, boolean, bound, first, json_text, marks};
use crate::core::store::{Outcome, Store};

use super::{arg, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "upsertReplicaMessage" => upsert_replica_message(store, arg(args, 0)).map(Value::from),
        "listOpenMessageIds" => store.read(|c| {
            Ok(Value::Array(
                all(
                    c,
                    "SELECT id FROM messages WHERE (messages.recipient_id = ?1 AND messages.handled_at IS NULL)",
                    &[bound(text(args, 0))],
                )?
                .iter()
                .map(|row| crate::core::store::sql::js(&row[0]))
                .collect(),
            ))
        }),
        "isRecordCopy" => store.read(|c| {
            Ok(first(
                c,
                "SELECT from_record FROM messages WHERE messages.id = ?1",
                &[bound(text(args, 0))],
            )?
            .map_or_else(eo_js::undefined_value, |row| Value::Bool(boolean(&row[0]))))
        }),
        "forgetMessagesGoneFromTheRecord" => {
            forget_messages_gone_from_the_record(store, text(args, 0), arg(args, 1)).map(Value::from)
        }
        "forgetHandledRecordMessages" => store
            .write(|c| {
                c.execute(
                    "DELETE FROM messages WHERE (messages.recipient_id = ?1 AND messages.handled_at IS NOT NULL \
                     AND messages.from_record = 1)",
                    [text(args, 0)],
                )
            })
            .map(Value::from),
        "forgetMessage" => store
            .write(|c| c.execute("DELETE FROM messages WHERE messages.id = ?1", [text(args, 0)]))
            .map(|changes| Value::Bool(changes > 0)),
        _ => return None,
    })
}

fn exists(connection: &Connection, table: &str, id: &str) -> rusqlite::Result<bool> {
    Ok(first(
        connection,
        &format!("SELECT id FROM {table} WHERE {table}.id = ?1"),
        &[bound(id)],
    )?
    .is_some())
}

/// `upsertReplicaMessage(db, message)`: the record's copy written over whatever is here, or
/// `waiting` while its project has not reached this replica; a job this replica does not hold is
/// dropped from the row (EO-726).
pub fn upsert_replica_message(store: &Store, message: &Value) -> Outcome<&'static str> {
    let field = |key: &str| message.get(key).cloned().unwrap_or(Value::Null);
    store.write(|connection| {
        if let Some(project) = message["projectId"].as_str()
            && !exists(connection, "projects", project)?
        {
            return Ok("waiting");
        }
        let job = match message["jobId"].as_str() {
            Some(job) if exists(connection, "jobs", job)? => json!(job),
            _ => Value::Null,
        };
        let handled_how = field("handledHow");
        let handled_by = match field("handledBy") {
            Value::Null if handled_how == "answered" || handled_how == "dismissed" => {
                json!({ "kind": "person" })
            }
            by => by,
        };
        let values: Vec<Sql> = vec![
            bind(&field("id")),
            bind(&field("recipientId")),
            bind(&field("projectId")),
            bind(&job),
            bind(&field("source")),
            bind(&field("body")),
            json_text(&field("options")),
            bind(&field("createdAt")),
            bind(&field("handledAt")),
            bind(&handled_how),
            bind(&field("answer")),
            json_text(&handled_by),
        ];
        connection.execute(
            "INSERT INTO messages (id, recipient_id, project_id, job_id, source, body, options, created_at, handled_at, \
             handled_how, answer, handled_by, subject, from_record) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, 1) \
             ON CONFLICT (id) DO UPDATE SET recipient_id = ?2, project_id = ?3, job_id = ?4, source = ?5, body = ?6, \
             options = ?7, created_at = ?8, handled_at = ?9, handled_how = ?10, answer = ?11, handled_by = ?12, from_record = 1",
            rusqlite::params_from_iter(values.iter()),
        )?;
        Ok("written")
    })
}

/// `forgetMessagesGoneFromTheRecord(db, recipientId, stillOpen)`: this person's open copies the
/// record no longer holds open, removed; how many went.
pub fn forget_messages_gone_from_the_record(
    store: &Store,
    recipient_id: &str,
    still_open: &Value,
) -> Outcome<usize> {
    let open: Vec<Value> = match still_open {
        Value::Object(set) => set
            .get("$set")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        Value::Array(ids) => ids.clone(),
        _ => Vec::new(),
    };
    store.write(|connection| {
        let gone: Vec<Sql> = all(
            connection,
            "SELECT id FROM messages WHERE (messages.recipient_id = ?1 AND messages.handled_at IS NULL AND messages.from_record = 1)",
            &[bound(recipient_id)],
        )?
        .into_iter()
        .filter(|row| !open.contains(&crate::core::store::sql::js(&row[0])))
        .map(|mut row| row.swap_remove(0))
        .collect();
        if gone.is_empty() {
            return Ok(0);
        }
        connection.execute(
            &format!("DELETE FROM messages WHERE messages.id IN {}", marks(1, gone.len())),
            rusqlite::params_from_iter(gone.iter()),
        )
    })
}
