//! The writes of one route group made in Rust (`src/ported/PORTING.md`, "Writes"): the
//! channels whose handlers write the database, emit pushes, and announce what the backend's own
//! writes announce (effects, `ipc/shellEffects.ts`). The candidates are every write channel of
//! items:*, comments:*, attachments:*, mentions:*, messages:*, inbox:*.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]. A candidate that
//! moves an item between steps (only the engine's `transitionItem` does, invariant 1), calls the
//! engine for anything but `notifyStateChange`, reaches the supervisor, Jira, the network or the
//! file system, or announces something `ShellEffectSchema` has no kind for, stays with the
//! backend; the reasons are recorded here.
//!
//! Ported:
//!
//! - `items:setArchived` — `setArchived` (`ipc/domainCommands.ts`): the item read as `getItem`
//!   reads it (joined to its type, so a typeless item is none; its `spec` and its extensions
//!   parsed as drizzle parses them), then `archived_at` set to now or cleared, `updated_at` left
//!   alone (`setItemArchived`). Its registration pushes `items:changed` and wakes the scheduler:
//!   the `stateChanged` effect, not prompt.
//! - `comments:setPinned` — `setPinned`: the comment read as `getComment` reads it (left-joined to
//!   its Jira link, its `options` and `attachments` parsed), nothing written for one that is not
//!   there; otherwise `setCommentPinned` (the pin and `pinned_at` now, `RETURNING` the row), the
//!   `commentPinned` effect `notifyCommentPinned` makes (the outbound queue's listener; whether
//!   events are held, `eventsHeld`, is only ever true inside a synchronous `withEventsHeld`, so a
//!   channel's announcement is never held), and `items:changed` for the comment's item.
//! - `items:setOutput` — `setItemOutput` (`ipc/outputCommands.ts`): the item read as `getItem`
//!   reads it, an empty body (`trim`, JavaScript's white space) refused, the current output
//!   (`currentOutputOf`: the latest `output` comment, id breaking a tie) superseded, and
//!   `postOutputComment`'s comment written through [`post_comment`], a port of `postComment`
//!   (`db/repos/commentsRepo.ts`), then `items:changed`. `isReplica(itemId)`, which decides
//!   whether the item's Jira mirror is this installation's to queue, is asked of the backend
//!   (`Writer::ask`).
//! - `messages:dismiss` and `messages:answer` — `handleMessage` on the device record
//!   (`record/deviceRecord.ts`): a message copied from the organisation's record (`from_record`,
//!   `isRecordCopy`) is answered there, over the network, so those requests are handed back to the
//!   backend (`with_partial`), decided from the request and the database alone. So is an answer
//!   to a message whose answering sets something off (`actOnAnswer`): a skipped job's
//!   (`job_skipped`: "Run it now" fires the occurrence, `answerSkipMessage`) and a template
//!   update's agent choice (`template_update_agent_choice`, the one handler `startMain` registers
//!   with `onMessageAnswered`). Every other request is the local record's `handleMessageHere`
//!   (`messages/messages.ts`): `openMessageOf` (the message, the caller's recipients from
//!   `messageRecipientsFor`, the refusals in their words), the answer checked against the
//!   message's offered answers, `markMessageHandled` (`RETURNING` the row, read back by
//!   `toDomain`), and `messages:changed`. The door stamps (`actingAgentId`, `actingMcpClient`,
//!   `pathsFrom`) are taken off first, as the shell's link takes them off every window's call
//!   (`withActingAgent`), so the handler is always the person.
//!
//! [`post_comment`] writes what `postComment` writes for the comments a Rust caller posts: the
//! row, each explicit mention (a person named, or whoever `viewerFor` says this machine is), the
//! author's own open mentions it answers (`resolveMentionsForComment`), and the Jira outbox entry,
//! gated on `ours`. Then `commentPosted`, and `mentionSettled` for each mention it answered, in
//! that order. Not ported, because no Rust caller has them: an author other than a person, `@`
//! tokens read from the body (every Rust caller posts an output, which reads none), a comment
//! from Jira, and files (`attachmentRecords`, which are on disk, and their `queueAttachmentUpload`).
//!
//! Left with the backend:
//!
//! - `items:move` — `moveItemChecked` (`ipc/domainCommands.ts`): a transition, which only the
//!   engine makes (invariant 1), after a pipeline's module entry rules (`withModuleEntryChecks`).
//! - `items:moveToVersion` — `moveItemToVersion`: the engine's active-run check
//!   (`busy(engine, …)`), and on a replica `notifyVersionMoveAsked`, queued for the record, which
//!   `ShellEffectSchema` has no kind for.
//! - `items:decide` — `decideItemChecked`: a decision routes the item onto a step, a transition
//!   the engine makes, after the module entry rules.
//! - `items:hold` — `holdItem`: `engine?.cancelRun`, beside two comments and
//!   `engine?.notifyStateChange()`.
//! - `items:resume` — `resumeHeldItem`: `engine?.cancelRun` and `engine.dispatchBlockerFor`.
//! - `items:claim` — `claimItem`: on a replica `askTheRecord`, which announces
//!   `notifyAssignmentAsked` (queued for the record), a kind `ShellEffectSchema` lacks. Whether
//!   the item is a replica is the backend's memory, which Rust can only ask asynchronously, and
//!   `with_partial` decides synchronously from the request and the database, so a replica's claim
//!   cannot be handed back either. The local path (`writeAssignment`, a comment) would port.
//! - `items:takeOver` — `takeOverItem`: the same, with `writeTakeover`'s comment.
//! - `items:assign` — `knowAssignee` (`ipc/identityCommands.ts`) asks the organisation's list over
//!   the network for a colleague this replica has no row for; then `assignItem`, `items:claim`'s
//!   replica question again.
//! - `items:update` — `updateItemCommand` (`ipc/itemAttachmentCommands.ts`): a dependency change
//!   on a replica is the record's (`record.changeDependencies`, over the network, and the replica
//!   question cannot be handed back, as for `items:claim`), and files named by path are checked
//!   and stored on disk (`checkItemUploads`, `storeItemUploads`).
//! - `items:delete` — `deleteItemCommand`: the engine (its runs, `notifyStateChange`), Jira, the
//!   item's files on disk and its worktrees.
//! - `items:addAttachments`, `items:removeAttachment` and `attachments:delete` — the bytes are
//!   moved out of staging or removed from disk (`storage.prepare`, `finish`, `removeManaged`).
//! - `items:exportOutput` — a save dialog and a file written (`exportItemOutput`).
//! - `attachments:stage`, `attachments:discard` and `attachments:pick` — the staging area on
//!   disk, and for `pick` a file dialog.
//! - `attachments:open` and `attachments:save` — the operating system opens the file, or a save
//!   dialog and a copy on disk.
//! - `comments:post` — `postCommentCommand`: the comment's staged files on disk
//!   (`attachmentStorage.prepare`, `finish`), a reply delivered to a live run
//!   (`deliverToLiveRun`), and a reply that resumes the item (`engine.resumeItem`).
//! - `comments:delete` — `deleteCommentCommand`: Jira over the network, and the comment's files
//!   on disk.
//!
//! The other channels of these groups are reads, weighed with the reads in `items.rs`:
//! `items:list`, `items:listArchived`, `items:get`, `items:getSections`, `items:earlierComments`,
//! `items:brief`, `items:resolveKey`, `items:waitSteps`, `items:authority`, `inbox:list`,
//! `mentions:open` and `attachments:preview`.
//!
//! A row the TypeScript could not read — JSON that does not parse, a column its response schema
//! refuses, a database with no local person — is an error here as it is there
//! (`super::answer`); a write that fails part-way through `postComment` is rolled back, as its
//! transaction is.

use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde_json::{Map, Value, json};

use super::store::Store;
use super::write::{Writer, new_id};
use super::{expected, js, js_trim, object, ready, refused};
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 5] = [
    "items:setArchived",
    "comments:setPinned",
    "items:setOutput",
    "messages:dismiss",
    "messages:answer",
];

/// `LOCAL_PERSON_ID` (`packages/core`): the person a solo desktop is.
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// `MANAGED_PERSON_ID_KEY` (`identity/viewer.ts`).
const MANAGED_PERSON_ID_KEY: &str = "managed.personId";

/// `ACTING_DEVICE`'s `.max(100)`.
const ACTING_DEVICE_MAX: usize = 100;

/// The sources whose answer sets something off in the backend (`actOnAnswer`):
/// `JOB_MESSAGE_SOURCE.skipped` (`jobs/ownerMessage.ts`) and `TEMPLATE_AGENT_CHOICE_SOURCE`
/// (`gallery/updateAgents.ts`).
const ANSWER_SETS_OFF: [&str; 2] = ["job_skipped", "template_update_agent_choice"];

/// What the door stamps and the link takes off every window's call (`withActingAgent`).
const DOOR_STAMPS: [&str; 3] = ["actingAgentId", "pathsFrom", "actingMcpClient"];

const NO_ITEM: &str = "That ticket no longer exists.";
const EMPTY_OUTPUT: &str = "An output cannot be empty — it is the thing this ticket has produced, and the next step works from it.";
const NOT_YOURS: &str = "That message is not one of yours, or it has been deleted.";

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let archiving = Arc::clone(&writer);
    let pinning = Arc::clone(&writer);
    let outputs = Arc::clone(&writer);
    let dismissing = (Arc::clone(&store), Arc::clone(&writer));
    let answering = (store, writer);
    router
        .with("items:setArchived", move |request: Request| -> Answer {
            super::answer(&request, check_set_archived, |(item_id, archived)| {
                set_archived(&archiving, &item_id, archived)
            })
        })
        .with("comments:setPinned", move |request: Request| -> Answer {
            super::answer(&request, check_set_pinned, |(comment_id, pinned)| {
                set_pinned(&pinning, &comment_id, pinned)
            })
        })
        .with("items:setOutput", move |request: Request| -> Answer {
            let (item_id, body) = match check_set_output(request.payload.as_ref()) {
                Ok(payload) => payload,
                Err(issues) => return ready(refused(&request.channel, issues)),
            };
            let writer = Arc::clone(&outputs);
            Box::pin(async move {
                match set_output(&writer, &item_id, &body).await {
                    Ok(data) => super::ok(data),
                    Err(error) => internal_error("items:setOutput", &error),
                }
            })
        })
        .with_partial("messages:dismiss", move |request: &Request| {
            handle_message(&dismissing.0, &dismissing.1, request, How::Dismissed)
        })
        .with_partial("messages:answer", move |request: &Request| {
            handle_message(&answering.0, &answering.1, request, How::Answered)
        })
}

/// `handleIpcRequest`'s answer for a handler that threw, in the packaged build's words.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-shell] {channel} could not be written: {error}");
    json!({ "ok": false, "error": { "message": "Internal error" } })
}

type R<T> = rusqlite::Result<T>;

/// A failure inside a transaction, which rolls it back.
fn fail(message: String) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(message.into())
}

// ---------------------------------------------------------------------------------------------
// Payloads.

/// A required `z.string()`.
fn string_field(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// A required `z.boolean()`.
fn boolean_field(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<bool> {
    match fields.get(key) {
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    }
}

/// `z.object({ itemId: z.string(), archived: z.boolean() })`.
fn check_set_archived(payload: Option<&Value>) -> Result<(String, bool), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let item_id = string_field(fields, "itemId", &mut issues);
    let archived = boolean_field(fields, "archived", &mut issues);
    match (item_id, archived) {
        (Some(item_id), Some(archived)) => Ok((item_id, archived)),
        _ => Err(issues),
    }
}

/// `z.object({ commentId: z.string(), pinned: z.boolean() })`.
fn check_set_pinned(payload: Option<&Value>) -> Result<(String, bool), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let comment_id = string_field(fields, "commentId", &mut issues);
    let pinned = boolean_field(fields, "pinned", &mut issues);
    match (comment_id, pinned) {
        (Some(comment_id), Some(pinned)) => Ok((comment_id, pinned)),
        _ => Err(issues),
    }
}

/// `z.object({ itemId: z.string(), body: z.string() })`.
fn check_set_output(payload: Option<&Value>) -> Result<(String, String), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let item_id = string_field(fields, "itemId", &mut issues);
    let body = string_field(fields, "body", &mut issues);
    match (item_id, body) {
        (Some(item_id), Some(body)) => Ok((item_id, body)),
        _ => Err(issues),
    }
}

/// Who a request acts as (`actingDeviceId`): absent on a desktop's own window, `null` for the
/// operator's key, or a signed-in device.
enum Acting {
    Absent,
    Operator,
    Device(String),
}

/// `ACTING_DEVICE`: `z.string().max(100).nullable().optional()`, its length in UTF-16 units.
fn acting_field(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Acting {
    match fields.get("actingDeviceId") {
        None => Acting::Absent,
        Some(Value::Null) => Acting::Operator,
        Some(Value::String(id)) => {
            if js::length(id) > ACTING_DEVICE_MAX {
                issues.push(format!(
                    "Too big: expected string to have <={ACTING_DEVICE_MAX} characters"
                ));
            }
            Acting::Device(id.clone())
        }
        other => {
            issues.push(expected("string", other));
            Acting::Absent
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Answered,
    Dismissed,
}

impl How {
    fn word(self) -> &'static str {
        match self {
            How::Answered => "answered",
            How::Dismissed => "dismissed",
        }
    }
}

struct Press {
    message_id: String,
    /// The answer chosen; `None` for a dismissal.
    answer: Option<String>,
    acting: Acting,
}

/// `messages:answer`'s `z.object({ messageId: z.string(), answer: z.string().min(1),
/// ...ACTING_DEVICE })`, or `messages:dismiss`'s without the answer, after the door stamps are
/// taken off.
fn check_press(payload: Option<&Value>, how: How) -> Result<Press, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let message_id = string_field(fields, "messageId", &mut issues);
    let answer = match how {
        How::Dismissed => Some(None),
        How::Answered => match fields.get("answer") {
            Some(Value::String(answer)) if answer.is_empty() => {
                issues.push("Too small: expected string to have >=1 characters".to_owned());
                None
            }
            Some(Value::String(answer)) => Some(Some(answer.clone())),
            other => {
                issues.push(expected("string", other));
                None
            }
        },
    };
    let acting = acting_field(fields, &mut issues);
    match (message_id, answer) {
        (Some(message_id), Some(answer)) if issues.is_empty() => Ok(Press {
            message_id,
            answer,
            acting,
        }),
        _ => Err(issues),
    }
}

/// `withActingAgent(channel, payload, undefined)`: the door's stamps off an object.
fn without_door_stamps(payload: Option<&Value>) -> Option<Value> {
    match payload {
        Some(Value::Object(fields)) => Some(Value::Object(
            fields
                .iter()
                .filter(|(key, _)| !DOOR_STAMPS.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )),
        other => other.cloned(),
    }
}

// ---------------------------------------------------------------------------------------------
// What drizzle makes of a stored value.

/// A json column as drizzle reads it: `JSON.parse` of the text, which throws on anything else.
fn json_column(value: &Sql, what: &str) -> R<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        Sql::Text(text) => {
            serde_json::from_str(text).map_err(|error| fail(format!("{what} is not JSON: {error}")))
        }
        Sql::Integer(integer) => Ok(json!(integer)),
        Sql::Real(real) => Ok(js::number(*real)),
        Sql::Blob(_) => Err(fail(format!("{what} is not JSON text"))),
    }
}

/// A text column a response schema holds to `z.string()`.
fn text(value: &Sql, what: &str) -> R<Value> {
    match value {
        Sql::Text(text) => Ok(Value::String(text.clone())),
        _ => Err(fail(format!("{what} is not text"))),
    }
}

/// `z.string().nullable()`.
fn optional_text(value: &Sql, what: &str) -> R<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        other => text(other, what),
    }
}

/// `z.number()`, as `JSON.stringify` writes the number better-sqlite3 handed over.
fn number(value: &Sql, what: &str) -> R<Value> {
    match value {
        Sql::Integer(integer) => Ok(json!(integer)),
        Sql::Real(real) => Ok(js::number(*real)),
        _ => Err(fail(format!("{what} is not a number"))),
    }
}

/// `z.number().nullable()`.
fn optional_number(value: &Sql, what: &str) -> R<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        other => number(other, what),
    }
}

/// Every column of the first row a statement answers, raw, as drizzle's `.get()` takes it.
fn first(connection: &Connection, statement: &str, parameters: &[Sql]) -> R<Option<Vec<Sql>>> {
    let mut prepared = connection.prepare_cached(statement)?;
    let count = prepared.column_count();
    prepared
        .query_row(params_from_iter(parameters), |row| {
            (0..count).map(|index| row.get::<_, Sql>(index)).collect()
        })
        .optional()
}

/// Every row a statement answers, raw.
fn all(connection: &Connection, statement: &str, parameters: &[Sql]) -> R<Vec<Vec<Sql>>> {
    let mut prepared = connection.prepare_cached(statement)?;
    let count = prepared.column_count();
    let rows = prepared.query_map(params_from_iter(parameters), |row| {
        (0..count).map(|index| row.get::<_, Sql>(index)).collect()
    })?;
    rows.collect()
}

fn bound(text: &str) -> Sql {
    Sql::Text(text.to_owned())
}

// ---------------------------------------------------------------------------------------------
// Who this machine is (`identity/viewer.ts`).

/// A person id as JavaScript holds one where it came from a setting: usually a string, but
/// `getSetting` casts rather than checks, so `null` and a number pass through as themselves.
#[derive(Clone, PartialEq)]
enum Who {
    Id(String),
    Null,
    Number(f64),
}

impl Who {
    fn is(&self, id: &str) -> bool {
        matches!(self, Who::Id(it) if it == id)
    }

    /// As better-sqlite3 binds it.
    fn bound(&self) -> Sql {
        match self {
            Who::Id(id) => Sql::Text(id.clone()),
            Who::Null => Sql::Null,
            Who::Number(number) => Sql::Real(*number),
        }
    }

    /// `===` against a stored value as better-sqlite3 hands it over.
    fn matches(&self, stored: &Sql) -> bool {
        match (self, stored) {
            (Who::Id(id), Sql::Text(text)) => id == text,
            #[allow(clippy::cast_precision_loss)]
            (Who::Number(number), Sql::Integer(integer)) => *number == *integer as f64,
            (Who::Number(number), Sql::Real(real)) => number == real,
            _ => false,
        }
    }

    /// As a template literal writes it.
    fn written(&self) -> String {
        match self {
            Who::Id(id) => id.clone(),
            Who::Null => "null".to_owned(),
            Who::Number(number) => js::number(*number).to_string(),
        }
    }
}

/// `signedInPersonId`: the organisation's person this desktop is signed in as, or the local one.
fn signed_in_person_id(connection: &Connection) -> R<Who> {
    let stored = first(
        connection,
        "SELECT value FROM app_settings WHERE key = ?1",
        &[bound(MANAGED_PERSON_ID_KEY)],
    )?;
    let value = match stored {
        None => return Ok(Who::Id(LOCAL_PERSON_ID.into())),
        Some(row) => json_column(&row[0], MANAGED_PERSON_ID_KEY)?,
    };
    match value {
        Value::String(id) if id.is_empty() => Ok(Who::Id(LOCAL_PERSON_ID.into())),
        Value::String(id) => Ok(Who::Id(id)),
        Value::Null => Ok(Who::Null),
        Value::Number(number) => Ok(Who::Number(number.as_f64().unwrap_or(f64::NAN))),
        _ => Err(fail(format!("{MANAGED_PERSON_ID_KEY} cannot be bound"))),
    }
}

/// `viewerIds`: both of this machine's identities, the signed-in one first.
fn viewer_ids(connection: &Connection) -> R<Vec<Who>> {
    let signed_in = signed_in_person_id(connection)?;
    Ok(if signed_in.is(LOCAL_PERSON_ID) {
        vec![signed_in]
    } else {
        vec![signed_in, Who::Id(LOCAL_PERSON_ID.into())]
    })
}

/// `viewerFor`: which of this machine's identities holds this item.
fn viewer_for(connection: &Connection, item_id: &str) -> R<Who> {
    // `onTheRecord`: on no project, or on one handed to the organisation; an item this database
    // has never heard of is the record's.
    let on_the_record = match first(
        connection,
        "SELECT items.project_id, projects.managed_at FROM items LEFT JOIN projects ON projects.id = items.project_id WHERE items.id = ?1",
        &[bound(item_id)],
    )? {
        None => true,
        Some(row) => row[0] == Sql::Null || row[1] != Sql::Null,
    };
    if !on_the_record {
        return Ok(Who::Id(LOCAL_PERSON_ID.into()));
    }
    let signed_in = signed_in_person_id(connection)?;
    if !signed_in.is(LOCAL_PERSON_ID) {
        return Ok(signed_in);
    }
    // `jobOwnerForItem`.
    match first(
        connection,
        "SELECT jobs.owner_id FROM job_occurrences INNER JOIN jobs ON jobs.id = job_occurrences.job_id WHERE (job_occurrences.item_id = ?1 AND job_occurrences.status = 'fired')",
        &[bound(item_id)],
    )? {
        Some(row) => match &row[0] {
            Sql::Text(owner) => Ok(Who::Id(owner.clone())),
            _ => Err(fail("jobs.owner_id is not text".into())),
        },
        None => Ok(Who::Id(LOCAL_PERSON_ID.into())),
    }
}

/// `messageRecipientsFor`: whose messages the caller handles. Absent is both of this machine's
/// identities (and `actingCaller` reads the local person first, which a migrated database has);
/// `null` is nobody's; a device is its person's.
fn message_recipients(connection: &Connection, acting: &Acting) -> R<Vec<Who>> {
    match acting {
        Acting::Absent => {
            if first(
                connection,
                "SELECT id FROM people WHERE id = ?1",
                &[bound(LOCAL_PERSON_ID)],
            )?
            .is_none()
            {
                return Err(fail(
                    "no local person row — migration 0077 creates it, so this database has not been migrated".into(),
                ));
            }
            viewer_ids(connection)
        }
        Acting::Operator => Ok(Vec::new()),
        Acting::Device(device) => {
            let person = first(
                connection,
                "SELECT people.id FROM devices INNER JOIN people ON people.id = devices.person_id WHERE devices.id = ?1",
                &[bound(device)],
            )?;
            Ok(match person {
                Some(row) => match &row[0] {
                    Sql::Text(id) => vec![Who::Id(id.clone())],
                    _ => return Err(fail("people.id is not text".into())),
                },
                None => Vec::new(),
            })
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Items and comments.

/// `getItem`'s answer, short of the item: whether there is one. Joined to its type, and its
/// `spec` and every extension's `data` parsed as drizzle parses them (`hydrateOne`).
fn item_exists(connection: &Connection, item_id: &str) -> R<bool> {
    let Some(row) = first(
        connection,
        "SELECT items.spec FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE items.id = ?1",
        &[bound(item_id)],
    )?
    else {
        return Ok(false);
    };
    json_column(&row[0], "items.spec")?;
    for extension in all(
        connection,
        "SELECT data FROM item_extensions WHERE item_id = ?1",
        &[bound(item_id)],
    )? {
        json_column(&extension[0], "item_extensions.data")?;
    }
    Ok(true)
}

/// A comment row's two json columns, as `commentToDomain` reads them.
fn comment_json(row: &[Sql]) -> R<()> {
    json_column(&row[1], "comments.options")?;
    json_column(&row[2], "comments.attachments")?;
    Ok(())
}

/// `currentOutputOf`: the latest `output` comment, id breaking a tie.
fn current_output(connection: &Connection, item_id: &str) -> R<Option<String>> {
    let Some(row) = first(
        connection,
        "SELECT comments.id, comments.options, comments.attachments FROM comments LEFT JOIN jira_comment_links ON jira_comment_links.comment_id = comments.id WHERE (comments.item_id = ?1 AND comments.kind = 'output') ORDER BY comments.created_at DESC, comments.id DESC LIMIT 1",
        &[bound(item_id)],
    )?
    else {
        return Ok(None);
    };
    comment_json(&row)?;
    match &row[0] {
        Sql::Text(id) => Ok(Some(id.clone())),
        _ => Err(fail("comments.id is not text".into())),
    }
}

/// The item's `jira` extension as `readJiraState` reads it: what decides whether a comment is
/// mirrored. Its key (`null` by default) and whether it syncs (`true` by default); a row
/// `JiraItemStateSchema` refuses is no state at all.
fn jira_state(connection: &Connection, item_id: &str) -> R<(Option<String>, bool)> {
    let stored = first(
        connection,
        "SELECT data FROM item_extensions WHERE (item_id = ?1 AND extension = 'jira')",
        &[bound(item_id)],
    )?;
    let data = match stored {
        Some(row) => json_column(&row[0], "item_extensions.data")?,
        None => Value::Null,
    };
    let none = (None, true);
    let Value::Object(fields) = data else {
        return Ok(none);
    };
    let nullable_text = |key: &str| match fields.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        Some(_) => None,
    };
    let flag = |key: &str, default: bool| match fields.get(key) {
        None => Some(default),
        Some(Value::Bool(flag)) => Some(*flag),
        Some(_) => None,
    };
    Ok(
        match (
            nullable_text("key"),
            nullable_text("id"),
            flag("sync", true),
            flag("pullPending", false),
        ) {
            (Some(key), Some(_), Some(sync), Some(_)) => (key, sync),
            _ => none,
        },
    )
}

/// What a person's comment says about itself (`PostCommentInput`), for the comments a Rust caller
/// posts: always a person's, never from Jira, never carrying files.
struct PostComment<'a> {
    item_id: &'a str,
    /// The person who said it, where the door named one (`author.personId`).
    person_id: Option<String>,
    body: &'a str,
    kind: &'a str,
    parent_id: Option<String>,
    /// Explicit mentions of people: the person named, or `None` for "whoever this machine is".
    mentions: Vec<Option<String>>,
    resolve_mentions: bool,
    stays_here: bool,
}

/// What `postComment` wrote, for its announcements.
struct Posted {
    id: String,
    stays_here: bool,
    /// The mentions it answered, as `notifyMentionSettled` takes them.
    settled: Vec<Value>,
}

/// `postComment`, inside the caller's transaction: the comment, its mentions, the author's open
/// mentions it answers, and the Jira outbox entry where this installation owns the mirror
/// (`ours`). The announcements are the caller's, once the transaction has committed
/// ([`announce_posted`]).
fn post_comment(
    connection: &Connection,
    now: i64,
    ours: bool,
    input: PostComment<'_>,
) -> R<Posted> {
    let id = new_id();
    connection.execute(
        "INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, created_at) \
         VALUES (?1, ?2, 'human', ?3, NULL, ?4, ?5, ?6, NULL, '[]', 0, ?7)",
        rusqlite::params![
            id,
            input.item_id,
            input.person_id,
            input.parent_id,
            input.body,
            input.kind,
            now
        ],
    )?;

    // `dedupeMentionTargets`, then one row per target, a named person and "whoever this machine
    // is" written once each however often they are named.
    let mut seen: Vec<Option<String>> = Vec::new();
    let mut written: Vec<String> = Vec::new();
    for target in &input.mentions {
        if seen.contains(target) {
            continue;
        }
        seen.push(target.clone());
        let target_id = match target {
            Some(person) => Who::Id(person.clone()),
            None => viewer_for(connection, input.item_id)?,
        };
        let key = format!("human:{}", target_id.written());
        if written.contains(&key) {
            continue;
        }
        written.push(key);
        connection.execute(
            "INSERT INTO comment_mentions (comment_id, target_type, target_id, status, addressed_by) VALUES (?1, 'human', ?2, 'open', NULL)",
            rusqlite::params![id, target_id.bound()],
        )?;
    }

    let settled = if input.resolve_mentions {
        resolve_mentions(connection, now, &id, &input)?
    } else {
        Vec::new()
    };

    // The Jira mirror: a person's comment on an item this installation owns, with a key, a
    // workspace and its sync on.
    let workspace = first(
        connection,
        "SELECT workspace_id FROM items WHERE id = ?1",
        &[bound(input.item_id)],
    )?
    .and_then(|row| match row.into_iter().next() {
        Some(Sql::Text(workspace)) if !workspace.is_empty() => Some(workspace),
        _ => None,
    });
    let (key, sync) = jira_state(connection, input.item_id)?;
    if let (true, Some(_), Some(workspace), true, false) = (
        ours,
        key.filter(|key| !key.is_empty()),
        workspace,
        sync,
        input.stays_here,
    ) {
        let payload = json!({ "commentId": id, "authorType": "human", "body": input.body });
        connection.execute(
            "INSERT INTO outbox (id, item_id, workspace_id, channel, kind, payload, attempts, next_attempt_at, created_at) \
             VALUES (?1, ?2, ?3, 'jira', 'comment', ?4, 0, ?5, ?5)",
            rusqlite::params![new_id(), input.item_id, workspace, payload.to_string(), now],
        )?;
    }

    Ok(Posted {
        id,
        stays_here: input.stays_here,
        settled,
    })
}

/// `resolveMentionsForComment`: a person's comment answers that person's open mentions — under
/// the comment it replies to, or anywhere on the item — but never one on a comment that carries
/// an action, and an output answers nothing.
fn resolve_mentions(
    connection: &Connection,
    now: i64,
    comment_id: &str,
    input: &PostComment<'_>,
) -> R<Vec<Value>> {
    if input.kind == "output" {
        return Ok(Vec::new());
    }
    let answered_by = match &input.person_id {
        Some(person) => Who::Id(person.clone()),
        None => viewer_for(connection, input.item_id)?,
    };
    let (scope, scoped) = match &input.parent_id {
        Some(parent) => ("comment_mentions.comment_id = ?3", bound(parent)),
        None => (
            "comment_mentions.comment_id in (select comments.id from comments where comments.item_id = ?3)",
            bound(input.item_id),
        ),
    };
    let condition = format!(
        "(comment_mentions.status = 'open' AND comment_mentions.target_type = 'human' AND comment_mentions.target_id = ?1 AND {scope} AND \
         comment_mentions.comment_id not in (select comments.id from comments, json_each(comments.options) as offered \
         where comments.item_id = ?2 and json_extract(comments.options, offered.fullkey || '.kind') = 'open'))"
    );
    let parameters = [answered_by.bound(), bound(input.item_id), scoped];
    let closing = all(
        connection,
        &format!(
            "SELECT comment_id, target_type, target_id FROM comment_mentions WHERE {condition}"
        ),
        &parameters,
    )?;
    let mut updating = parameters.to_vec();
    updating.push(bound(comment_id));
    updating.push(Sql::Integer(now));
    connection.execute(
        &format!(
            "UPDATE comment_mentions SET status = 'addressed', addressed_by = ?4, settled_at = ?5 WHERE {condition}"
        ),
        params_from_iter(updating),
    )?;
    closing
        .into_iter()
        .map(|row| {
            Ok(json!({
                "kind": "mentionSettled",
                "commentId": text(&row[0], "comment_mentions.comment_id")?,
                "itemId": input.item_id,
                "targetType": text(&row[1], "comment_mentions.target_type")?,
                "targetId": optional_text(&row[2], "comment_mentions.target_id")?,
                "status": "addressed",
                "addressedBy": comment_id,
            }))
        })
        .collect()
}

/// What `postComment` announces once its transaction has committed: the comment
/// (`notifyCommentPosted`), then each mention it answered (`announceSettled`).
fn announce_posted(writer: &Writer, posted: Posted) {
    writer.effect(json!({
        "kind": "commentPosted",
        "commentId": posted.id,
        "staysHere": posted.stays_here,
        "endsRun": false,
    }));
    for settled in posted.settled {
        writer.effect(settled);
    }
}

// ---------------------------------------------------------------------------------------------
// The channels.

/// `items:setArchived`.
fn set_archived(writer: &Writer, item_id: &str, archived: bool) -> Result<Value, String> {
    let now = writer.now();
    let found = writer.write(|transaction| {
        if !item_exists(transaction, item_id)? {
            return Ok(false);
        }
        transaction.execute(
            "UPDATE items SET archived_at = ?1 WHERE id = ?2",
            rusqlite::params![archived.then_some(now), item_id],
        )?;
        Ok(true)
    })?;
    if !found {
        return Ok(json!({ "archived": false, "problem": NO_ITEM }));
    }
    writer.push("items:changed", json!({ "itemId": item_id }));
    writer.effect(json!({ "kind": "stateChanged", "promptly": false }));
    Ok(json!({ "archived": archived, "problem": null }))
}

/// `comments:setPinned`.
fn set_pinned(writer: &Writer, comment_id: &str, pinned: bool) -> Result<Value, String> {
    let now = writer.now();
    let read = |connection: &Connection, statement: &str, parameters: &[Sql]| -> R<Option<Sql>> {
        let Some(row) = first(connection, statement, parameters)? else {
            return Ok(None);
        };
        comment_json(&row)?;
        Ok(row.into_iter().next())
    };
    let pinned_on = writer.write(|transaction| {
        // `getComment`, before the write: an id nothing matches is answered, not pinned.
        let Some(item) = read(
            transaction,
            "SELECT comments.item_id, comments.options, comments.attachments FROM comments LEFT JOIN jira_comment_links ON jira_comment_links.comment_id = comments.id WHERE comments.id = ?1",
            &[bound(comment_id)],
        )?
        else {
            return Ok(None);
        };
        // `setCommentPinned`: the row it changed, which names the item the pin is announced on.
        let changed = read(
            transaction,
            "UPDATE comments SET pinned = ?1, pinned_at = ?2 WHERE comments.id = ?3 RETURNING item_id, options, attachments",
            &[Sql::Integer(i64::from(pinned)), Sql::Integer(now), bound(comment_id)],
        )?;
        let item = text(&item, "comments.item_id")?;
        let changed = changed
            .map(|changed| text(&changed, "comments.item_id"))
            .transpose()?;
        Ok(Some((item, changed)))
    })?;
    let Some((item, changed)) = pinned_on else {
        return Ok(json!({ "pinned": pinned, "found": false }));
    };
    if let Some(changed) = changed {
        writer.effect(json!({
            "kind": "commentPinned",
            "commentId": comment_id,
            "itemId": changed,
            "pinned": pinned,
        }));
    }
    writer.push("items:changed", json!({ "itemId": item }));
    Ok(json!({ "pinned": pinned, "found": true }))
}

/// `items:setOutput`.
async fn set_output(writer: &Writer, item_id: &str, body: &str) -> Result<Value, String> {
    let problem = |problem: &str| json!({ "commentId": null, "supersededCommentId": null, "problem": problem });
    // What `setItemOutput` refuses before anything is asked or written.
    let refusal = writer.write(|transaction| {
        Ok(if !item_exists(transaction, item_id)? {
            Some(NO_ITEM)
        } else if js_trim(body).is_empty() {
            Some(EMPTY_OUTPUT)
        } else {
            None
        })
    })?;
    if let Some(refusal) = refusal {
        return Ok(problem(refusal));
    }
    // `postComment`'s `ours`: whether this installation owns telling the tracker about the item.
    let ours = match writer
        .ask("isReplica", json!({ "itemId": item_id }))
        .await?
    {
        Value::Bool(replica) => !replica,
        other => return Err(format!("isReplica answered {other}")),
    };
    let now = writer.now();
    let written = writer.write(|transaction| {
        // Read again inside the write, which nothing can come between.
        if !item_exists(transaction, item_id)? {
            return Ok(None);
        }
        let superseded = current_output(transaction, item_id)?;
        let posted = post_comment(
            transaction,
            now,
            ours,
            PostComment {
                item_id,
                person_id: None,
                body,
                kind: "output",
                // `postOutputComment`: chained to whichever output is current.
                parent_id: superseded.clone(),
                // An output is a document, so an `@name` in it is text: `parseBodyMentions` false.
                mentions: Vec::new(),
                resolve_mentions: true,
                stays_here: false,
            },
        )?;
        Ok(Some((posted, superseded)))
    })?;
    let Some((posted, superseded)) = written else {
        return Ok(problem(NO_ITEM));
    };
    let comment_id = posted.id.clone();
    announce_posted(writer, posted);
    writer.push("items:changed", json!({ "itemId": item_id }));
    Ok(json!({ "commentId": comment_id, "supersededCommentId": superseded, "problem": null }))
}

/// `messages:dismiss` and `messages:answer`: answered here unless the message is the
/// organisation's record's, or answering it sets something off in the backend.
fn handle_message(store: &Store, writer: &Writer, request: &Request, how: How) -> Option<Answer> {
    let payload = without_door_stamps(request.payload.as_ref());
    let press = match check_press(payload.as_ref(), how) {
        Ok(press) => press,
        Err(issues) => return Some(ready(refused(&request.channel, issues))),
    };
    // Where the message lives, and what it is about. What cannot be read is left to the backend.
    let placed = store
        .read(|connection| {
            first(
                connection,
                "SELECT from_record, source FROM messages WHERE id = ?1",
                &[bound(&press.message_id)],
            )
        })
        .ok()?;
    if let Some(row) = placed {
        let copy = js::drizzle_bool(rusqlite::types::ValueRef::from(&row[0]));
        let sets_off = how == How::Answered
            && matches!(&row[1], Sql::Text(source) if ANSWER_SETS_OFF.contains(&source.as_str()));
        if copy || sets_off {
            return None;
        }
    }
    Some(ready(match press_message(writer, how, &press) {
        Ok(data) => super::ok(data),
        Err(error) => internal_error(&request.channel, &error),
    }))
}

const MESSAGE_COLUMNS: &str = "id, recipient_id, project_id, job_id, source, body, options, created_at, handled_at, handled_how, answer, handled_by, from_record";

/// One message as `toDomain` reads it back: its options and who handled it parsed, the rest as
/// stored, held to `MessageSchema` only when it is answered.
struct Message {
    row: Vec<Sql>,
    options: Value,
    how: Option<String>,
    handled_by: Value,
}

impl Message {
    fn read(row: Vec<Sql>) -> R<Message> {
        let options = stored_options(&json_column(&row[6], "messages.options")?);
        let recorded = json_column(&row[11], "messages.handled_by")?;
        let how = match &row[9] {
            Sql::Text(how) if matches!(how.as_str(), "answered" | "dismissed" | "resolved") => {
                Some(how.clone())
            }
            _ => None,
        };
        // `handledByOf`: recorded where it parses; otherwise the person, but for a copy of the
        // record's, whose handler is not known.
        let handled_by = match how.as_deref() {
            Some("answered" | "dismissed") => handled_by_of(&recorded).unwrap_or_else(|| {
                if js::drizzle_bool(rusqlite::types::ValueRef::from(&row[12])) {
                    Value::Null
                } else {
                    json!({ "kind": "person" })
                }
            }),
            _ => Value::Null,
        };
        Ok(Message {
            row,
            options,
            how,
            handled_by,
        })
    }

    /// `MessageSchema`, as the answer carries it.
    fn value(&self) -> R<Value> {
        let row = &self.row;
        Ok(json!({
            "id": text(&row[0], "messages.id")?,
            "recipientId": text(&row[1], "messages.recipient_id")?,
            "projectId": optional_text(&row[2], "messages.project_id")?,
            "jobId": optional_text(&row[3], "messages.job_id")?,
            "source": text(&row[4], "messages.source")?,
            "body": text(&row[5], "messages.body")?,
            "options": self.options,
            "createdAt": number(&row[7], "messages.created_at")?,
            "handledAt": optional_number(&row[8], "messages.handled_at")?,
            "handledHow": self.how,
            "answer": optional_text(&row[10], "messages.answer")?,
            "handledBy": self.handled_by,
        }))
    }
}

/// `parseStoredCommentOptions`: a list keeps the entries `CommentOptionSchema` accepts; anything
/// else is no options.
fn stored_options(stored: &Value) -> Value {
    match stored {
        Value::Array(entries) => Value::Array(entries.iter().filter_map(comment_option).collect()),
        _ => Value::Null,
    }
}

/// `CommentOptionSchema`: a string, or an action that opens something.
fn comment_option(option: &Value) -> Option<Value> {
    let fields = match option {
        Value::String(_) => return Some(option.clone()),
        Value::Object(fields) => fields,
        _ => return None,
    };
    if fields.get("kind")? != "open" {
        return None;
    }
    let label = fields
        .get("label")?
        .as_str()
        .filter(|label| !label.is_empty())?;
    let opens = fields.get("opens")?.as_object()?;
    let opens = match opens.get("type")?.as_str()? {
        "updateConflictChat" => {
            let conflict = opens
                .get("conflictId")?
                .as_str()
                .filter(|id| !id.is_empty())?;
            json!({ "type": "updateConflictChat", "conflictId": conflict })
        }
        "runtimeSignIn" => {
            let runtime = opens
                .get("runtime")?
                .as_str()
                .filter(|runtime| *runtime == "claude" || *runtime == "codex")?;
            json!({ "type": "runtimeSignIn", "runtime": runtime })
        }
        _ => return None,
    };
    Some(json!({ "kind": "open", "label": label, "opens": opens }))
}

/// `MessageHandledBySchema`, as it parses: who answered or dismissed it, where that is recorded.
fn handled_by_of(recorded: &Value) -> Option<Value> {
    let fields = recorded.as_object()?;
    match fields.get("kind")?.as_str()? {
        "person" => Some(json!({ "kind": "person" })),
        "mcp_client" => Some(json!({ "kind": "mcp_client" })),
        "assistant" => {
            let agent = fields.get("agentId")?.as_str()?;
            Some(json!({ "kind": "assistant", "agentId": agent }))
        }
        _ => None,
    }
}

/// `handledByWords(by)`, as an agent or a client is told who handled it.
fn handled_by_words(by: &Value) -> &'static str {
    match by.get("kind").and_then(Value::as_str) {
        Some("assistant") => "the assistant",
        Some("mcp_client") => "an outside MCP client",
        _ => "the person",
    }
}

/// `handleMessageHere` on a message this database holds: answered or dismissed, or the refusal
/// in the sentence the person is shown.
fn press_message(writer: &Writer, how: How, press: &Press) -> Result<Value, String> {
    let now = writer.now();
    let refusal = |problem: String| json!({ "message": null, "problem": problem });
    let answered = writer.write(|transaction| {
        // `openMessageOf`.
        let message = first(
            transaction,
            &format!("SELECT {MESSAGE_COLUMNS} FROM messages WHERE id = ?1"),
            &[bound(&press.message_id)],
        )?
        .map(Message::read)
        .transpose()?;
        let Some(message) = message else {
            return Ok(Err(NOT_YOURS.to_owned()));
        };
        let recipients = message_recipients(transaction, &press.acting)?;
        if !recipients.iter().any(|who| who.matches(&message.row[1])) {
            return Ok(Err(NOT_YOURS.to_owned()));
        }
        if message.row[8] != Sql::Null {
            let by = match message.handled_by.get("kind").and_then(Value::as_str) {
                None | Some("person") => String::new(),
                Some(_) => format!(" by {}", handled_by_words(&message.handled_by)),
            };
            let handled = message.how.as_deref().unwrap_or("handled");
            return Ok(Err(format!("That message was already {handled}{by}.")));
        }
        // `answerMessageCommand`: only an answer the message offers.
        if let Some(answer) = &press.answer {
            let offered = message
                .options
                .as_array()
                .is_some_and(|options| options.iter().any(|option| option.as_str() == Some(answer.as_str())));
            if !offered {
                return Ok(Err(format!(
                    "\"{answer}\" is not one of the answers this message offers."
                )));
            }
        }
        // `markMessageHandled`, by the person: the door's stamps never reach a window's call.
        let row = first(
            transaction,
            &format!(
                "UPDATE messages SET handled_at = ?1, handled_how = ?2, answer = ?3, handled_by = ?4 WHERE (id = ?5 AND handled_at IS NULL) RETURNING {MESSAGE_COLUMNS}"
            ),
            &[
                Sql::Integer(now),
                bound(how.word()),
                press.answer.as_deref().map_or(Sql::Null, bound),
                bound(r#"{"kind":"person"}"#),
                bound(&press.message_id),
            ],
        )?;
        let Some(row) = row else {
            return Ok(Err("That message was handled in the meantime.".to_owned()));
        };
        Ok(Ok(Message::read(row)?.value()?))
    })?;
    match answered {
        Err(problem) => Ok(refusal(problem)),
        Ok(message) => {
            writer.push("messages:changed", json!({}));
            Ok(json!({ "message": message, "problem": null }))
        }
    }
}
