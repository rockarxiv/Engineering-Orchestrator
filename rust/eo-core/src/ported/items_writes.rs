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
//!   `isRecordCopy`) is answered there, over the network: by the core's device record where no
//!   backend was spawned ([`register_without_backend`]: `supervisor.handleRecordMessage` through
//!   `Writer::reach`, W8 LF-1), and otherwise handed back to the backend (`with_partial`),
//!   decided from the request and the database alone. So is an answer
//!   to a message whose answering sets something off (`actOnAnswer`): a skipped job's
//!   (`job_skipped`: "Run it now" fires the occurrence, `answerSkipMessage`) and a template
//!   update's agent choice (`template_update_agent_choice`, the one handler `startMain` registers
//!   with `onMessageAnswered`), unless the core set what it sets going on the writer
//!   (`Writer::on_message_answered`, where no backend is spawned): then it is pressed here and the
//!   handler waited for (both are, where the core owns `jobs`: `core::boot::answer_hook` and, since
//!   W8 LF-2, `core::jobs::answer_skip`). Every other request is the local record's `handleMessageHere`
//!   (`messages/messages.ts`): `openMessageOf` (the message, the caller's recipients from
//!   `messageRecipientsFor`, the refusals in their words), the answer checked against the
//!   message's offered answers, `markMessageHandled` (`RETURNING` the row, read back by
//!   `toDomain`), and `messages:changed`. The door stamps (`actingAgentId`, `actingMcpClient`,
//!   `pathsFrom`) are taken off first, as the shell's link takes them off every window's call
//!   (`withActingAgent`), so the handler is always the person.
//! - `items:claim`, `items:takeOver` and `items:assign` — `claimItem`, `takeOverItem`, and
//!   `knowAssignee` then `assignItem` (`ipc/domainCommands.ts`, `ipc/identityCommands.ts`). None
//!   is a transition: the item stays on its step (invariant 1). `isReplica(itemId)` is asked of
//!   the backend first. On an item the organisation's record holds it is `askTheRecord`: the
//!   person asked for shown at once (`setReplicaAssignee`, with `ensurePerson`'s row; for a claim
//!   or a takeover the signed-in person and the name the sign-in kept, `signedInPerson`), a
//!   comment id minted, the `assignmentAsked` effect for the record's queue, and `items:changed`;
//!   nothing is said on the thread. Otherwise `actingCaller` (a desktop's window is its local
//!   person; the operator's key and a device are served), and for a served claim and every
//!   takeover the rule of a group-owned human step (`judgeClaimOutright`, `judgeOnGroupStep`, on
//!   the step as the item's own version has it, `stepForItem`, read with `items.rs`' snapshot):
//!   a refusal is `sayNotPermitted`'s escalation, mentioning the person refused, and answered
//!   with the holder (`holderView`); a stale takeover screen is answered without a comment.
//!   Applied, `writeAssignment` ("Claimed by Anna.", "Assigned to Dana by Anna.", the body's `@`
//!   tokens read) or `writeTakeover` ("Dana took this over from Anna.", mentioning Anna), the
//!   assignee and `updated_at` written, `commentPosted`, and `items:changed`. An item `getItem`
//!   does not find, a person to assign with no row, and a desktop with no local person are each
//!   the TypeScript's throw, answered in the words `handleIpcRequest` gives it (`String(error)`)
//!   with nothing written (rust/W8.md LE-1). Handed back to the backend unchanged
//!   ([`Writer::forward`]), before anything is written: a replica's assignment to a colleague this
//!   machine has no row for (`knowAssignee` asks the organisation's list over the network); and a
//!   sign-in setting that is not a string (`getSetting` hands it on uncast).
//! - `items:moveToVersion` — `moveItemToVersion`, as far as `planVersionMove` refuses before
//!   anything else: an archived item, and one on no pipeline or no step. Every other request is
//!   handed back: past those two, `ensureCurrentVersion` may file the pipeline's first version
//!   (a snapshot of its whole graph), and the engine is asked whether a run holds the item
//!   (`busy`: `engine.itemLock`, in its memory) before anything else is answered — the replica's
//!   `versionMoveAsked` included. An item `getItem` does not find (a throw) is handed back too, as
//!   is a version past a safe integer, which the backend's zod words.
//! - `items:update` — `updateItemCommand` for an edit of the item's own title, body and priority:
//!   a payload, once the door's stamps are off, holding nothing but `itemId`, `title`, `body` and
//!   `priority`, valid. `getItem` (a refusal when it is gone), `actingCaller`'s local person,
//!   `isReplica`, then `updateItem` (the fields and `updated_at`) and `items:changed`, or nothing
//!   for an edit that names nothing. With them, the installed packs' own fields
//!   (`Pack::item_update`: the developer pack's `jiraKey` and `jiraSync`, `applyJiraEdit`, W8 C3),
//!   where the core runs the packs' loops such an edit kicks (`Writer::kicker`): the pack's
//!   refusal before anything is written, its writes, EO's notes it says (posted here, each
//!   announced), the text, then the kick. Elsewhere the backend's own pull is what it kicks, so it
//!   is handed back. Every other payload is handed back: the type, criteria, spec, branch,
//!   reference, reviewers and dependency edits (the type's spec shape, the dependency graph, and on
//!   a replica `record.changeDependencies` over the network), files
//!   named by path (checked and stored on disk, `checkItemUploads`, `storeItemUploads`) or removed
//!   by id, a door-stamped `actingDeviceId` (the record's rule for a browser), and an invalid one,
//!   whose issues are the backend's zod's. So is an edit on a replica (`refusedEditOnReplica`,
//!   which judges the step's group and the record's hold, and may say so on the thread). On a
//!   desktop with no local person it is `localPerson`'s throw, in its words (rust/W8.md LE-1).
//!   Where no backend is spawned none of that is handed back: `routes.rs` puts the core's whole
//!   `items:update` in front of this one (`core::channels::item_update`, rust/W8.md LF-2).
//!
//! [`post_comment`] writes what `postComment` writes for the comments a Rust caller posts: the
//! row (a person's, or EO's own note, `author: { type: "engine" }`), the body's `@` tokens where
//! the caller reads them (`resolveBodyMentions`: `@user` and `@human` are the person, any other the
//! first live agent whose role or name it normalises to) and each explicit mention (a person
//! named, or whoever `viewerFor` says this machine is), deduplicated as `dedupeMentionTargets`
//! does, the author's own open mentions it answers (`resolveMentionsForComment`, a person's only),
//! and the Jira outbox entry, gated on `ours` and never for EO's own note. Then `commentPosted`,
//! and `mentionSettled` for each mention it answered, in that order. Not ported, because no Rust
//! caller has them: an agent's or a module's comment, a comment from Jira, and files
//! (`attachmentRecords`, which are on disk, and their `queueAttachmentUpload`).
//!
//! Left with the backend:
//!
//! - `items:move` — `moveItemChecked` (`ipc/domainCommands.ts`): a transition, which only the
//!   engine makes (invariant 1), after a pipeline's module entry rules (`withModuleEntryChecks`).
//! - `items:decide` — `decideItemChecked`: a decision routes the item onto a step, a transition
//!   the engine makes, after the module entry rules.
//! - `items:hold` — `holdItem`: `engine?.cancelRun`, beside two comments and
//!   `engine?.notifyStateChange()`.
//! - `items:resume` — `resumeHeldItem`: `engine?.cancelRun` and `engine.dispatchBlockerFor`.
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

use super::items;
use super::store::Store;
use super::write::Writer;
use super::{expected, js, js_trim, object, ready, refused};
use crate::core::ids::Ids;
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 10] = [
    "items:setArchived",
    "comments:setPinned",
    "items:setOutput",
    "messages:dismiss",
    "messages:answer",
    "items:claim",
    "items:takeOver",
    "items:assign",
    "items:moveToVersion",
    "items:update",
];

/// `LOCAL_PERSON_ID` (`packages/core`): the person a solo desktop is.
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// `MANAGED_PERSON_ID_KEY` (`identity/viewer.ts`).
const MANAGED_PERSON_ID_KEY: &str = "managed.personId";

/// `MANAGED_PERSON_NAME_KEY` (`identity/viewer.ts`).
const MANAGED_PERSON_NAME_KEY: &str = "managed.personName";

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
    let answering = (store, Arc::clone(&writer));
    let router = held(router, &writer);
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
            handle_message(&dismissing.0, &dismissing.1, request, How::Dismissed, false)
        })
        .with_partial("messages:answer", move |request: &Request| {
            handle_message(&answering.0, &answering.1, request, How::Answered, false)
        })
}

/// `messages:dismiss` and `messages:answer` where no Node backend is spawned (`routes.rs`, W8
/// LF-1): a press on a message copied from the organisation's record is sent there by the core's
/// device record (`supervisor.handleRecordMessage`, asked through [`Writer::reach`]) rather than
/// handed back to a backend that is not there.
pub fn register_without_backend(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let dismissing = (Arc::clone(&store), Arc::clone(&writer));
    let answering = (store, writer);
    router
        .with_partial("messages:dismiss", move |request: &Request| {
            handle_message(&dismissing.0, &dismissing.1, request, How::Dismissed, true)
        })
        .with_partial("messages:answer", move |request: &Request| {
            handle_message(&answering.0, &answering.1, request, How::Answered, true)
        })
}

/// The channels about who holds an item, its version and its text: each asks the backend what
/// it must (`isReplica`) and hands back what the backend must answer ([`Writer::forward`]).
fn held(router: Router, writer: &Arc<Writer>) -> Router {
    let claiming = Arc::clone(writer);
    let taking = Arc::clone(writer);
    let assigning = Arc::clone(writer);
    let moving = Arc::clone(writer);
    let editing = Arc::clone(writer);
    router
        .with("items:claim", move |request: Request| -> Answer {
            let writer = Arc::clone(&claiming);
            Box::pin(async move { claim(&writer, request).await })
        })
        .with("items:takeOver", move |request: Request| -> Answer {
            let writer = Arc::clone(&taking);
            Box::pin(async move { take_over(&writer, request).await })
        })
        .with("items:assign", move |request: Request| -> Answer {
            let writer = Arc::clone(&assigning);
            Box::pin(async move { assign(&writer, request).await })
        })
        .with("items:moveToVersion", move |request: Request| -> Answer {
            let writer = Arc::clone(&moving);
            Box::pin(async move { move_to_version(&writer, request).await })
        })
        .with("items:update", move |request: Request| -> Answer {
            let writer = Arc::clone(&editing);
            Box::pin(async move {
                let packs: Vec<&dyn crate::pack::Pack> =
                    crate::pack::installed().iter().map(AsRef::as_ref).collect();
                update_with(&writer, request, &packs).await
            })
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

/// `getItem`'s miss where the handlers throw.
fn item_not_found<T>(item_id: &str) -> Outcome<T> {
    Outcome::Thrown(format!("Error: ticket {item_id} not found"))
}

/// `localPerson`'s throw on a desktop whose own person has no row.
fn no_local_person<T>() -> Outcome<T> {
    Outcome::Thrown(
        "Error: no local person row — migration 0077 creates it, so this database has not been migrated".into(),
    )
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

/// `ACTING_DEVICE`: `z.string().max(100).nullable().optional()`, its length in code points, as
/// zod counts a string's (not `.length`'s UTF-16 units).
fn acting_field(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Acting {
    match fields.get("actingDeviceId") {
        None => Acting::Absent,
        Some(Value::Null) => Acting::Operator,
        Some(Value::String(id)) => {
            if id.chars().count() > ACTING_DEVICE_MAX {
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

/// A text column, as the Rust string it holds.
fn string(value: &Sql, what: &str) -> R<String> {
    match value {
        Sql::Text(text) => Ok(text.clone()),
        _ => Err(fail(format!("{what} is not text"))),
    }
}

/// A nullable text column.
fn optional_string(value: &Sql, what: &str) -> R<Option<String>> {
    match value {
        Sql::Null => Ok(None),
        other => string(other, what).map(Some),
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
pub(crate) enum Who {
    Id(String),
    Null,
    Number(f64),
}

impl Who {
    pub(crate) fn is(&self, id: &str) -> bool {
        matches!(self, Who::Id(it) if it == id)
    }

    /// As better-sqlite3 binds it.
    pub(crate) fn bound(&self) -> Sql {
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
    pub(crate) fn written(&self) -> String {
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
pub(crate) fn viewer_for(connection: &Connection, item_id: &str) -> R<Who> {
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
pub(crate) fn jira_state(connection: &Connection, item_id: &str) -> R<(Option<String>, bool)> {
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

/// Who said a comment (`PostCommentInput.author`), for the comments a Rust caller posts: a person
/// (named where the door named one, `author.personId`), or EO itself.
#[derive(Clone, PartialEq)]
enum Author {
    Person(Option<String>),
    Engine,
}

/// One mention (`MentionTarget`): a person, named or "whoever this machine is" (`None`), or an
/// agent.
#[derive(Clone, PartialEq)]
enum Target {
    Human(Option<String>),
    Agent(String),
}

impl Target {
    /// `dedupeMentionTargets`' key: the unnamed person is one target however often written.
    fn key(&self) -> String {
        match self {
            Target::Human(None) => "human".to_owned(),
            Target::Human(Some(person)) => format!("human:{person}"),
            Target::Agent(agent) => format!("agent:{agent}"),
        }
    }
}

/// What a comment says about itself (`PostCommentInput`), for the comments a Rust caller posts:
/// never from Jira, never carrying files, never in a run.
struct PostComment<'a> {
    item_id: &'a str,
    author: Author,
    body: &'a str,
    kind: &'a str,
    parent_id: Option<String>,
    /// Explicit mentions, beside the body's `@` tokens.
    mentions: Vec<Target>,
    /// `parseBodyMentions`: whether the body's `@` tokens become mentions.
    parse_body: bool,
    resolve_mentions: bool,
    stays_here: bool,
    /// The id the caller minted (the core's, from its own `Ids`), or one minted here.
    id: Option<String>,
    /// `jiraCommentId`: the Jira comment this one was pulled from, linked in the same
    /// transaction (KAN-148), and never mirrored back.
    jira_comment_id: Option<String>,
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
    ids: &dyn Ids,
    now: i64,
    ours: bool,
    input: PostComment<'_>,
) -> R<Posted> {
    let id = input.id.clone().unwrap_or_else(|| ids.new_id());
    let (author_type, author_id) = match &input.author {
        Author::Person(person) => ("human", person.clone()),
        Author::Engine => ("engine", None),
    };
    connection.execute(
        "INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, created_at) \
         VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, NULL, '[]', 0, ?8)",
        rusqlite::params![
            id,
            input.item_id,
            author_type,
            author_id,
            input.parent_id,
            input.body,
            input.kind,
            now
        ],
    )?;

    if let Some(jira_comment_id) = &input.jira_comment_id {
        connection.execute(
            "INSERT INTO jira_comment_links (comment_id, jira_comment_id) VALUES (?1, ?2)",
            rusqlite::params![id, jira_comment_id],
        )?;
    }

    // The body's tokens, then the explicit mentions, `dedupeMentionTargets`, and one row per
    // target, a named person and "whoever this machine is" written once each however often they
    // are named.
    let mut targets = if input.parse_body {
        body_mentions(connection, input.body)?
    } else {
        Vec::new()
    };
    targets.extend(input.mentions.iter().cloned());
    let mut seen: Vec<String> = Vec::new();
    let mut written: Vec<String> = Vec::new();
    for target in &targets {
        if seen.contains(&target.key()) {
            continue;
        }
        seen.push(target.key());
        let (target_type, target_id) = match target {
            Target::Agent(agent) => ("agent", Who::Id(agent.clone())),
            Target::Human(Some(person)) => ("human", Who::Id(person.clone())),
            Target::Human(None) => ("human", viewer_for(connection, input.item_id)?),
        };
        let key = format!("{target_type}:{}", target_id.written());
        if written.contains(&key) {
            continue;
        }
        written.push(key);
        connection.execute(
            "INSERT INTO comment_mentions (comment_id, target_type, target_id, status, addressed_by) VALUES (?1, ?2, ?3, 'open', NULL)",
            rusqlite::params![id, target_type, target_id.bound()],
        )?;
    }

    // Only the two identities a mention can target answer one: EO's own notes answer nothing.
    // ...and a comment pulled from Jira answers nothing: it was not written here.
    let settled = match (&input.author, input.resolve_mentions) {
        (Author::Person(person), true) if input.jira_comment_id.is_none() => {
            resolve_mentions(connection, now, &id, person, &input)?
        }
        _ => Vec::new(),
    };

    // The Jira mirror: a comment that is not EO's own note, on an item this installation owns,
    // with a key, a workspace and its sync on.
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
    if let (true, Some(_), Some(workspace), true, false, false) = (
        ours,
        key.filter(|key| !key.is_empty()),
        workspace,
        sync,
        input.author == Author::Engine || input.jira_comment_id.is_some(),
        input.stays_here,
    ) {
        let payload = json!({ "commentId": id, "authorType": author_type, "body": input.body });
        connection.execute(
            "INSERT INTO outbox (id, item_id, workspace_id, channel, kind, payload, attempts, next_attempt_at, created_at) \
             VALUES (?1, ?2, ?3, 'jira', 'comment', ?4, 0, ?5, ?5)",
            rusqlite::params![ids.new_id(), input.item_id, workspace, payload.to_string(), now],
        )?;
    }

    Ok(Posted {
        id,
        stays_here: input.stays_here,
        settled,
    })
}

/// `extractMentionTokens` (`packages/core/src/mentions.ts`): every `@token` in the body, in
/// order, as `/@([a-zA-Z0-9_-]+)/g` finds them.
pub(crate) fn mention_tokens(body: &str) -> Vec<&str> {
    let bytes = body.as_bytes();
    let token_byte = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'@' {
            let start = at + 1;
            let mut end = start;
            while end < bytes.len() && token_byte(bytes[end]) {
                end += 1;
            }
            if end > start {
                // ASCII on both sides, so these are character boundaries.
                tokens.push(&body[start..end]);
                at = end;
                continue;
            }
        }
        at += 1;
    }
    tokens
}

/// `normalizeMentionToken`: lower-cased, and only `[a-z0-9]` kept.
pub(crate) fn normalized_mention(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

/// `resolveBodyMentions`: `@user` and `@human` are the person, and any other token is the first
/// live agent (in the table's order) whose role or name it normalises to; anything else is text.
fn body_mentions(connection: &Connection, body: &str) -> R<Vec<Target>> {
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
        if row[3] != Sql::Null {
            continue;
        }
        let id = string(&row[0], "agents.id")?;
        let name = normalized_mention(&string(&row[1], "agents.name")?);
        let role = normalized_mention(&string(&row[2], "agents.role")?);
        agents.push((id, name, role));
    }
    let mut targets = Vec::new();
    for token in tokens {
        let normalized = normalized_mention(token);
        if normalized == "user" || normalized == "human" {
            targets.push(Target::Human(None));
            continue;
        }
        // `mentionMatches`: the empty normalisation identifies no one.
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

/// `resolveMentionsForComment`: a person's comment answers that person's open mentions — under
/// the comment it replies to, or anywhere on the item — but never one on a comment that carries
/// an action, and an output answers nothing.
fn resolve_mentions(
    connection: &Connection,
    now: i64,
    comment_id: &str,
    person_id: &Option<String>,
    input: &PostComment<'_>,
) -> R<Vec<Value>> {
    if input.kind == "output" {
        return Ok(Vec::new());
    }
    let answered_by = match person_id {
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
/// A comment the core posts (rust/CORE.md W2, `core::outbound`): EO's own note, or one pulled
/// from Jira (`author: { type: "human" }` and its `jiraCommentId`), the body's `@` tokens read as
/// `postComment` reads them. Neither is ever mirrored to Jira, so whether this installation owns
/// the item is not asked. Its id and the effects to announce once the transaction commits:
/// `commentPosted`, then each mention it settled.
pub fn post_core_comment(
    connection: &Connection,
    now: i64,
    id: String,
    item_id: &str,
    body: &str,
    jira_comment_id: Option<String>,
) -> R<(String, Vec<Value>)> {
    let posted = post_comment(
        connection,
        // Nothing is minted: the id is the caller's and the comment is never mirrored.
        &crate::core::ids::Uuidv7,
        now,
        false,
        PostComment {
            item_id,
            author: if jira_comment_id.is_some() {
                Author::Person(None)
            } else {
                Author::Engine
            },
            body,
            kind: "note",
            parent_id: None,
            mentions: Vec::new(),
            parse_body: true,
            resolve_mentions: true,
            stays_here: false,
            id: Some(id),
            jira_comment_id,
        },
    )?;
    let mut effects = vec![json!({
        "kind": "commentPosted",
        "commentId": posted.id,
        "staysHere": posted.stays_here,
        "endsRun": false,
    })];
    effects.extend(posted.settled);
    Ok((posted.id, effects))
}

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
            writer,
            now,
            ours,
            PostComment {
                item_id,
                author: Author::Person(None),
                body,
                kind: "output",
                // `postOutputComment`: chained to whichever output is current.
                parent_id: superseded.clone(),
                mentions: Vec::new(),
                // An output is a document, so an `@name` in it is text: `parseBodyMentions` false.
                parse_body: false,
                resolve_mentions: true,
                stays_here: false,
                id: None,
                jira_comment_id: None,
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

// ---------------------------------------------------------------------------------------------
// Who holds an item (`ipc/domainCommands.ts`, `record/assignment.ts`, `record/stepAuthority.ts`).

/// `SOMEONE_ELSE` (`packages/core/src/record.ts`).
const SOMEONE_ELSE: &str = "someone else";

/// What `takeOverItem` answers where there is nobody to take the item from.
const NOBODY_TO_TAKE: &str = "There is nobody to take this over from: only an item somebody else holds, on a step that waits on a group, can be taken over.";

/// A write's outcome where the TypeScript may throw or reach the network: done here, or the
/// request handed back to the backend unchanged before anything was written.
enum Outcome<T> {
    Done(T),
    Forward,
    /// The TypeScript's throw, in the words `handleIpcRequest` gives it (`String(error)`), with
    /// nothing written.
    Thrown(String),
}

/// What a write left to announce once it committed: a comment (`notifyCommentPosted`), what the
/// record was asked (`notifyAssignmentAsked`), and the item (`announceItem`), in that order.
struct Said {
    data: Value,
    posted: Option<Posted>,
    asked: Option<Value>,
    announced: Option<String>,
}

impl Said {
    fn answer(data: Value) -> Said {
        Said {
            data,
            posted: None,
            asked: None,
            announced: None,
        }
    }
}

/// Answers what a write said, or hands the request back.
async fn finish(
    writer: &Writer,
    request: Request,
    outcome: Result<Outcome<Said>, String>,
) -> Value {
    match outcome {
        Err(error) => internal_error(&request.channel, &error),
        Ok(Outcome::Forward) => writer.forward(request).await,
        Ok(Outcome::Thrown(message)) => json!({ "ok": false, "error": { "message": message } }),
        Ok(Outcome::Done(said)) => {
            if let Some(posted) = said.posted {
                announce_posted(writer, posted);
            }
            if let Some(asked) = said.asked {
                writer.effect(json!({ "kind": "assignmentAsked", "asked": asked }));
            }
            if let Some(item_id) = said.announced {
                writer.push("items:changed", json!({ "itemId": item_id }));
            }
            super::ok(said.data)
        }
    }
}

/// `isReplica(itemId)`, asked of the backend.
async fn is_replica(writer: &Writer, item_id: &str) -> Result<bool, String> {
    match writer
        .ask("isReplica", json!({ "itemId": item_id }))
        .await?
    {
        Value::Bool(replica) => Ok(replica),
        other => Err(format!("isReplica answered {other}")),
    }
}

/// What these channels read of an item, as `getItem` reads it.
struct Held {
    id: String,
    key: String,
    pipeline_id: Option<String>,
    step_id: Option<String>,
    version_id: Option<String>,
    assignee_id: Option<String>,
    archived: bool,
}

/// `getItem`: the item joined to its type (a typeless item is none), its `spec` and its
/// extensions parsed as drizzle parses them.
fn held_item(connection: &Connection, item_id: &str) -> R<Option<Held>> {
    if !item_exists(connection, item_id)? {
        return Ok(None);
    }
    let Some(row) = first(
        connection,
        "SELECT key, pipeline_id, step_id, pipeline_version_id, assignee_id, archived_at FROM items WHERE id = ?1",
        &[bound(item_id)],
    )?
    else {
        return Ok(None);
    };
    Ok(Some(Held {
        id: item_id.to_owned(),
        key: written_js(&row[0]),
        pipeline_id: optional_string(&row[1], "items.pipeline_id")?,
        step_id: optional_string(&row[2], "items.step_id")?,
        version_id: optional_string(&row[3], "items.pipeline_version_id")?,
        assignee_id: optional_string(&row[4], "items.assignee_id")?,
        archived: row[5] != Sql::Null,
    }))
}

/// A stored value as a template literal writes it.
fn written_js(value: &Sql) -> String {
    match value {
        Sql::Null => "null".to_owned(),
        Sql::Integer(integer) => integer.to_string(),
        Sql::Real(real) => js::number(*real).to_string(),
        Sql::Text(text) => text.clone(),
        Sql::Blob(_) => String::new(),
    }
}

/// A person, as `getPerson` reads one.
#[derive(Clone)]
struct Person {
    id: String,
    name: String,
    admin: bool,
}

/// `getPerson`.
fn get_person(connection: &Connection, person_id: &str) -> R<Option<Person>> {
    first(
        connection,
        "SELECT id, name, is_admin FROM people WHERE id = ?1",
        &[bound(person_id)],
    )?
    .map(|row| {
        Ok(Person {
            id: string(&row[0], "people.id")?,
            name: string(&row[1], "people.name")?,
            admin: js::drizzle_bool(rusqlite::types::ValueRef::from(&row[2])),
        })
    })
    .transpose()
}

/// `actingCaller`: a desktop's own window is its local person (`localPerson`, which throws
/// where the row is missing: `None`); the operator's key is nobody, served; a device is its
/// person, or nobody where it resolves to none.
enum Caller {
    Desk(Person),
    Served(Option<Person>),
}

fn acting_caller(connection: &Connection, acting: &Acting) -> R<Option<Caller>> {
    match acting {
        Acting::Absent => Ok(get_person(connection, LOCAL_PERSON_ID)?.map(Caller::Desk)),
        Acting::Operator => Ok(Some(Caller::Served(None))),
        Acting::Device(device) => {
            // `getDevice`: the device joined to its person.
            let person = first(
                connection,
                "SELECT devices.person_id FROM devices INNER JOIN people ON people.id = devices.person_id WHERE devices.id = ?1",
                &[bound(device)],
            )?;
            let person = match person {
                Some(row) => get_person(connection, &string(&row[0], "devices.person_id")?)?,
                None => None,
            };
            Ok(Some(Caller::Served(person)))
        }
    }
}

/// `signedInPerson`: the person this machine is signed in as, with the name the sign-in kept,
/// or `None` where it is the local person or kept no name. A setting that is not a string is a
/// value `getSetting` would hand on uncast, which this leaves to the backend (`Outcome::Forward`).
fn signed_in_person(connection: &Connection) -> R<Outcome<Option<(String, String)>>> {
    let setting = |key: &str| -> R<Option<Value>> {
        first(
            connection,
            "SELECT value FROM app_settings WHERE key = ?1",
            &[bound(key)],
        )?
        .map(|row| json_column(&row[0], key))
        .transpose()
    };
    let as_text = |value: Option<Value>| match value {
        None => Some(String::new()),
        Some(Value::String(text)) => Some(text),
        Some(_) => None,
    };
    let (Some(id), Some(name)) = (
        as_text(setting(MANAGED_PERSON_ID_KEY)?),
        as_text(setting(MANAGED_PERSON_NAME_KEY)?),
    ) else {
        return Ok(Outcome::Forward);
    };
    let id = if id.is_empty() {
        LOCAL_PERSON_ID.to_owned()
    } else {
        id
    };
    Ok(Outcome::Done(
        (id != LOCAL_PERSON_ID && !name.is_empty()).then_some((id, name)),
    ))
}

/// `stepForItem`: the step as the item's own version has it (`boundGraphForItem`: an older
/// version whose document parses), else the live row.
fn step_for_item(connection: &Connection, item: &Held) -> R<Option<items::Step>> {
    let Some(step_id) = &item.step_id else {
        return Ok(None);
    };
    if let Some(steps) = bound_steps(connection, item)?
        && let Some(step) = steps.into_iter().find(|step| &step.id == step_id)
    {
        return Ok(Some(step));
    }
    items::get_step(connection, step_id).map_err(fail)
}

/// `boundGraphForItem`'s steps, or `None` for "read the live rows".
fn bound_steps(connection: &Connection, item: &Held) -> R<Option<Vec<items::Step>>> {
    let (Some(pipeline_id), Some(version_id)) = (&item.pipeline_id, &item.version_id) else {
        return Ok(None);
    };
    let Some(pipeline) = first(
        connection,
        "SELECT current_version_id FROM pipelines WHERE id = ?1",
        &[bound(pipeline_id)],
    )?
    else {
        return Ok(None);
    };
    if optional_string(&pipeline[0], "pipelines.current_version_id")?.as_ref() == Some(version_id) {
        return Ok(None);
    }
    let Some(version) = first(
        connection,
        "SELECT steps, routes, entry_step_id, entry_rules FROM pipeline_versions WHERE id = ?1",
        &[bound(version_id)],
    )?
    else {
        return Ok(None);
    };
    let steps = json_column(&version[0], "pipeline_versions.steps")?;
    let routes = json_column(&version[1], "pipeline_versions.routes")?;
    let entry_rules = json_column(&version[3], "pipeline_versions.entry_rules")?;
    Ok(items::snapshot::steps(
        &steps,
        &routes,
        &version[2],
        &entry_rules,
    ))
}

/// The group the item's current human step waits on (`groupStepOf`).
struct Gated {
    name: String,
    members: Vec<String>,
}

fn group_step_of(connection: &Connection, item: &Held) -> R<Option<Gated>> {
    let Some(step) = step_for_item(connection, item)? else {
        return Ok(None);
    };
    let Some(group_id) = step.owner_group_id.filter(|_| step.kind == "user") else {
        return Ok(None);
    };
    let Some(group) = first(
        connection,
        "SELECT name FROM groups WHERE id = ?1",
        &[bound(&group_id)],
    )?
    else {
        return Ok(None);
    };
    let members = all(
        connection,
        "SELECT person_id FROM group_members WHERE group_id = ?1",
        &[bound(&group_id)],
    )?
    .iter()
    .map(|row| string(&row[0], "group_members.person_id"))
    .collect::<R<Vec<_>>>()?;
    Ok(Some(Gated {
        name: string(&group[0], "groups.name")?,
        members,
    }))
}

/// `holderView`: who holds an item, by name, `SOMEONE_ELSE` where there is no name to give.
fn holder_view(connection: &Connection, assignee_id: Option<&str>) -> R<Option<(String, String)>> {
    let Some(assignee_id) = assignee_id else {
        return Ok(None);
    };
    let name = get_person(connection, assignee_id)?
        .map(|person| person.name)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| SOMEONE_ELSE.to_owned());
    Ok(Some((assignee_id.to_owned(), name)))
}

#[derive(Clone, Copy)]
enum Why {
    NotInGroup,
    HeldBy,
    Stale,
    NotGroupStep,
}

/// `StepRefusal`, as far as these channels meet it.
struct Refusal {
    why: Why,
    group_name: String,
    holder: Option<(String, String)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Claim,
    Takeover,
}

impl Act {
    fn word(self) -> &'static str {
        match self {
            Act::Claim => "claim",
            Act::Takeover => "takeover",
        }
    }
}

/// `judgeOnGroupStep`, for a claim or a takeover.
fn judge_on_group_step(
    connection: &Connection,
    item: &Held,
    person_id: Option<&str>,
    act: Act,
    warned_about: Option<&str>,
) -> R<Option<Refusal>> {
    let holder = || holder_view(connection, item.assignee_id.as_deref());
    let Some(gated) = group_step_of(connection, item)? else {
        return Ok(match act {
            Act::Takeover => Some(Refusal {
                why: Why::NotGroupStep,
                group_name: String::new(),
                holder: holder()?,
            }),
            Act::Claim => None,
        });
    };
    let refusal = |why: Why| -> R<Option<Refusal>> {
        Ok(Some(Refusal {
            why,
            group_name: gated.name.clone(),
            holder: holder()?,
        }))
    };
    let Some(person_id) = person_id else {
        return refusal(Why::NotInGroup);
    };
    if !gated.members.iter().any(|member| member == person_id) {
        // An administrator outside the group may take an item over, and nothing else here.
        let admin = get_person(connection, person_id)?.is_some_and(|person| person.admin);
        if !(admin && act == Act::Takeover) {
            return refusal(Why::NotInGroup);
        }
    }
    match act {
        Act::Claim => Ok(None),
        Act::Takeover => {
            let assignee = item.assignee_id.as_deref();
            if assignee.is_some() && assignee == warned_about && assignee != Some(person_id) {
                Ok(None)
            } else {
                refusal(Why::Stale)
            }
        }
    }
}

/// `judgeClaimOutright`: membership, and whether somebody else already holds the item.
fn judge_claim_outright(
    connection: &Connection,
    item: &Held,
    person_id: Option<&str>,
) -> R<Option<Refusal>> {
    let refusal = judge_on_group_step(connection, item, person_id, Act::Claim, None)?;
    if refusal.is_some() || item.assignee_id.is_none() || item.assignee_id.as_deref() == person_id {
        return Ok(refusal);
    }
    let Some(gated) = group_step_of(connection, item)? else {
        return Ok(None);
    };
    Ok(Some(Refusal {
        why: Why::HeldBy,
        group_name: gated.name,
        holder: holder_view(connection, item.assignee_id.as_deref())?,
    }))
}

/// `stepRefusalLine` (`packages/core/src/record.ts`), the record's own port of it
/// (`record_lines`, which the record's drain and its item edits say it with), handed the refusal
/// in the shape `judgeOnGroupStep` returns it.
fn step_refusal_line(key: &str, act: Act, refusal: &Refusal, reader_id: Option<&str>) -> String {
    let why = match refusal.why {
        Why::NotInGroup => "notInGroup",
        Why::HeldBy => "heldBy",
        Why::Stale => "stale",
        Why::NotGroupStep => "notGroupStep",
    };
    let holder = refusal
        .holder
        .as_ref()
        .map_or(Value::Null, |(id, name)| json!({ "id": id, "name": name }));
    crate::core::record::gated::record_lines::step_refusal_line(
        key.to_owned(),
        act.word().to_owned(),
        json!({ "why": why, "groupName": refusal.group_name, "holder": holder }),
        reader_id.map_or(Value::Null, |id| json!(id)),
    )
    .ok()
    .and_then(|line| line.as_str().map(str::to_owned))
    .unwrap_or_default()
}

/// `sayNotPermitted`: the refusal said on the item, an escalation mentioning the person refused
/// (nobody, for the operator's key), and answered with the holder.
fn say_not_permitted(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    item: &Held,
    person: Option<&Person>,
    act: Act,
    refusal: &Refusal,
) -> R<Said> {
    let line = step_refusal_line(
        &item.key,
        act,
        refusal,
        person.map(|person| person.id.as_str()),
    );
    let posted = post_comment(
        connection,
        ids,
        now,
        false,
        PostComment {
            item_id: &item.id,
            author: Author::Engine,
            body: &line,
            kind: "escalation",
            parent_id: None,
            mentions: person
                .map(|person| vec![Target::Human(Some(person.id.clone()))])
                .unwrap_or_default(),
            parse_body: false,
            resolve_mentions: true,
            stays_here: false,
            id: None,
            jira_comment_id: None,
        },
    )?;
    let (holder_id, holder_name) = refusal.holder.clone().unzip();
    Ok(Said {
        data: json!({
            "assigneeId": holder_id,
            "assigneeName": holder_name,
            "commentId": posted.id,
            "problem": line,
        }),
        posted: Some(posted),
        asked: None,
        announced: None,
    })
}

/// How an assignment came about, as the thread says it (`AssignmentHow`): a claim, or an
/// assignment by somebody named where EO can name them.
enum Assignment {
    Claim,
    Assign(Option<String>),
}

/// `assignTo` and `writeAssignment`: the assignee (and `updated_at`), then EO's sentence about
/// it — "Claimed by Anna." or "Assigned to Anna by Dana." — with the body's tokens read, and the
/// item announced. A person with no row is the TypeScript's throw, answered in its words with
/// nothing written.
fn assign_to(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    item: &Held,
    person_id: &str,
    how: &Assignment,
) -> R<Outcome<Said>> {
    let Some(person) = get_person(connection, person_id)? else {
        return Ok(Outcome::Thrown(format!(
            "Error: no person {person_id} — an item cannot be assigned to somebody EO has no row for"
        )));
    };
    connection.execute(
        "UPDATE items SET assignee_id = ?1, updated_at = ?2 WHERE id = ?3",
        rusqlite::params![person.id, now, item.id],
    )?;
    let body = match how {
        Assignment::Claim => format!("Claimed by {}.", person.name),
        Assignment::Assign(None) => format!("Assigned to {}.", person.name),
        Assignment::Assign(Some(by)) => format!("Assigned to {} by {by}.", person.name),
    };
    let posted = post_comment(
        connection,
        ids,
        now,
        false,
        PostComment {
            item_id: &item.id,
            author: Author::Engine,
            body: &body,
            kind: "note",
            parent_id: None,
            mentions: Vec::new(),
            parse_body: true,
            resolve_mentions: true,
            stays_here: false,
            id: None,
            jira_comment_id: None,
        },
    )?;
    let mut data =
        json!({ "assigneeId": person.id, "assigneeName": person.name, "commentId": posted.id });
    if let (Assignment::Claim, Value::Object(fields)) = (how, &mut data) {
        fields.insert("problem".into(), Value::Null);
    }
    Ok(Outcome::Done(Said {
        data,
        posted: Some(posted),
        asked: None,
        announced: Some(item.id.clone()),
    }))
}

/// What a replica asks the record (`AssignmentAsked`).
enum Asked {
    Claim,
    /// The person, and whether `knowAssignee` has already been asked on this side.
    Assign(String, bool),
    Takeover(String),
}

/// `askTheRecord`: on an item the organisation's record holds, who is asked for is shown here at
/// once (`setReplicaAssignee`, which writes them a row where this machine has none and leaves
/// `updated_at` alone), the request is announced for the record's queue under a comment id
/// minted here, and nothing is said on the thread.
async fn ask_the_record(writer: &Writer, request: Request, item_id: String, asked: Asked) -> Value {
    let now = writer.now();
    let comment_id = writer.new_id();
    let outcome = writer.write(|transaction| {
        if held_item(transaction, &item_id)?.is_none() {
            return Ok(Outcome::Forward);
        }
        let person = match &asked {
            Asked::Assign(person_id, known) => match get_person(transaction, person_id)? {
                Some(person) => Some((person.id, person.name)),
                // Nobody the organisation's list or its last answer names: asked by id alone.
                None if *known => None,
                // `knowAssignee` asks the organisation's list over the network.
                None => return Ok(Outcome::Forward),
            },
            Asked::Claim | Asked::Takeover(_) => match signed_in_person(transaction)? {
                Outcome::Done(person) => person,
                Outcome::Forward => return Ok(Outcome::Forward),
                Outcome::Thrown(message) => return Ok(Outcome::Thrown(message)),
            },
        };
        if let Some((id, name)) = &person {
            // `ensurePerson`.
            if get_person(transaction, id)?.is_none() {
                transaction.execute(
                    "INSERT INTO people (id, name, email, created_at, is_admin, invited_at, accepted_at, credential_kind, password_hash, invite_code_hash, invite_expires_at) \
                     VALUES (?1, ?2, NULL, ?3, 0, NULL, NULL, NULL, NULL, NULL, NULL)",
                    rusqlite::params![id, name, now],
                )?;
            }
            transaction.execute(
                "UPDATE items SET assignee_id = ?1 WHERE id = ?2",
                rusqlite::params![id, item_id],
            )?;
        }
        let (assignee_id, assignee_name) = person.unzip();
        let (asked, data) = match &asked {
            Asked::Claim => (
                json!({ "how": "claim", "itemId": item_id, "commentId": comment_id }),
                json!({ "assigneeId": assignee_id, "assigneeName": assignee_name, "commentId": comment_id, "problem": null }),
            ),
            Asked::Takeover(from) => (
                json!({ "how": "takeover", "itemId": item_id, "fromPersonId": from, "commentId": comment_id }),
                json!({ "assigneeId": assignee_id, "assigneeName": assignee_name, "commentId": comment_id, "problem": null }),
            ),
            Asked::Assign(person_id, _) => (
                json!({ "how": "assign", "itemId": item_id, "personId": person_id, "commentId": comment_id }),
                json!({ "assigneeId": assignee_id.unwrap_or_else(|| person_id.clone()), "assigneeName": assignee_name, "commentId": comment_id }),
            ),
        };
        Ok(Outcome::Done(Said {
            data,
            posted: None,
            asked: Some(asked),
            announced: Some(item_id.clone()),
        }))
    });
    finish(writer, request, outcome).await
}

// ---------------------------------------------------------------------------------------------
// Their payloads.

/// `items:claim`'s `z.object({ itemId: z.string(), ...ACTING_DEVICE })`.
fn check_claim(payload: Option<&Value>) -> Result<(String, Acting), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let item_id = string_field(fields, "itemId", &mut issues);
    let acting = acting_field(fields, &mut issues);
    match item_id {
        Some(item_id) if issues.is_empty() => Ok((item_id, acting)),
        _ => Err(issues),
    }
}

/// `items:takeOver`'s `{ itemId, fromPersonId, ...ACTING_DEVICE }`, or `items:assign`'s with
/// `personId`.
fn check_naming(
    payload: Option<&Value>,
    named: &str,
) -> Result<(String, String, Acting), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let item_id = string_field(fields, "itemId", &mut issues);
    let person_id = string_field(fields, named, &mut issues);
    let acting = acting_field(fields, &mut issues);
    match (item_id, person_id) {
        (Some(item_id), Some(person_id)) if issues.is_empty() => Ok((item_id, person_id, acting)),
        _ => Err(issues),
    }
}

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// `items:moveToVersion`'s `z.object({ ...ACTING_DEVICE, itemId: z.string(), version:
/// z.number().int().positive(), comment: z.string().default("") })`: the item it names, or
/// `None` for a version past what a safe integer holds, which is left to the backend's zod.
fn check_move_to_version(payload: Option<&Value>) -> Result<Option<String>, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    acting_field(fields, &mut issues);
    let item_id = string_field(fields, "itemId", &mut issues);
    let mut safe = true;
    match fields.get("version") {
        Some(Value::Number(number)) => {
            let version = number.as_f64().unwrap_or(f64::NAN);
            if version.fract() != 0.0 || !version.is_finite() {
                issues.push("Invalid input: expected int, received number".to_owned());
            } else if version.abs() > MAX_SAFE_INTEGER {
                safe = false;
            } else if version <= 0.0 {
                issues.push("Too small: expected number to be >0".to_owned());
            }
        }
        other => issues.push(expected("number", other)),
    }
    match fields.get("comment") {
        None | Some(Value::String(_)) => {}
        other => issues.push(expected("string", other)),
    }
    match item_id {
        Some(_) if !safe => Ok(None),
        Some(item_id) if issues.is_empty() => Ok(Some(item_id)),
        _ => Err(issues),
    }
}

/// The keys of an `items:update` this module answers: an edit of the item's own text and
/// priority, and the installed packs' own fields ([`crate::pack::Pack::item_update_fields`]).
/// Every other key — the type, criteria, spec, branches, reviewers, what it waits for, its
/// files, who is asking — is left to the backend.
const TEXT_EDIT: [&str; 4] = ["itemId", "title", "body", "priority"];

/// An edit of an item's title, body and priority, and whether it names a pack's fields.
struct TextEdit {
    item_id: String,
    title: Option<String>,
    body: Option<String>,
    priority: Option<i64>,
    /// The payload, for the packs whose fields it names; empty where it names none.
    packs: Map<String, Value>,
}

/// `items:update`'s payload, after the door's stamps are off: a refusal for what is not an
/// object; `None` for anything but a valid [`TEXT_EDIT`] with the packs' fields, which the
/// backend answers.
fn check_update(
    payload: Option<&Value>,
    packs: &[&dyn crate::pack::Pack],
) -> Result<Option<TextEdit>, Vec<String>> {
    let payload = without_door_stamps(payload);
    let fields = object(payload.as_ref())?;
    let packs_own = |key: &str| {
        packs
            .iter()
            .any(|pack| pack.item_update_fields().contains(&key))
    };
    if fields
        .keys()
        .any(|key| !TEXT_EDIT.contains(&key.as_str()) && !packs_own(key))
    {
        return Ok(None);
    }
    let names_a_pack = fields.keys().any(|key| packs_own(key));
    let Some(Value::String(item_id)) = fields.get("itemId") else {
        return Ok(None);
    };
    let title = match fields.get("title") {
        None => None,
        Some(Value::String(title)) if !title.is_empty() => Some(title.clone()),
        Some(_) => return Ok(None),
    };
    let body = match fields.get("body") {
        None => None,
        Some(Value::String(body)) => Some(body.clone()),
        Some(_) => return Ok(None),
    };
    let priority = match fields.get("priority") {
        None => None,
        Some(Value::Number(number)) => match number.as_f64() {
            #[allow(clippy::cast_possible_truncation)]
            Some(priority)
                if priority.fract() == 0.0 && (0.0..=MAX_SAFE_INTEGER).contains(&priority) =>
            {
                Some(priority as i64)
            }
            _ => return Ok(None),
        },
        Some(_) => return Ok(None),
    };
    Ok(Some(TextEdit {
        item_id: item_id.clone(),
        title,
        body,
        priority,
        packs: if names_a_pack {
            fields.clone()
        } else {
            Map::new()
        },
    }))
}

// ---------------------------------------------------------------------------------------------
// The channels.

/// `items:claim` (`claimItem`).
async fn claim(writer: &Writer, request: Request) -> Value {
    let (item_id, acting) = match check_claim(request.payload.as_ref()) {
        Ok(payload) => payload,
        Err(issues) => return refused(&request.channel, issues),
    };
    match is_replica(writer, &item_id).await {
        Err(error) => return internal_error(&request.channel, &error),
        Ok(true) => return ask_the_record(writer, request, item_id, Asked::Claim).await,
        Ok(false) => {}
    }
    let now = writer.now();
    let outcome = writer.write(|transaction| {
        let Some(item) = held_item(transaction, &item_id)? else {
            return Ok(item_not_found(&item_id));
        };
        let Some(caller) = acting_caller(transaction, &acting)? else {
            return Ok(no_local_person());
        };
        // On the record answering a browser, only a member of the step's group may claim, and
        // an item somebody else holds is theirs.
        let claimant = match caller {
            Caller::Desk(person) => person.id,
            Caller::Served(person) => {
                if let Some(refusal) = judge_claim_outright(
                    transaction,
                    &item,
                    person.as_ref().map(|p| p.id.as_str()),
                )? {
                    return Ok(Outcome::Done(say_not_permitted(
                        transaction,
                        writer,
                        now,
                        &item,
                        person.as_ref(),
                        Act::Claim,
                        &refusal,
                    )?));
                }
                // `actingPersonId`: the operator's key, and a device of nobody, claim as the
                // record's own local person.
                person.map_or_else(|| LOCAL_PERSON_ID.to_owned(), |person| person.id)
            }
        };
        assign_to(
            transaction,
            writer,
            now,
            &item,
            &claimant,
            &Assignment::Claim,
        )
    });
    finish(writer, request, outcome).await
}

/// `items:takeOver` (`takeOverItem`).
async fn take_over(writer: &Writer, request: Request) -> Value {
    let (item_id, from, acting) = match check_naming(request.payload.as_ref(), "fromPersonId") {
        Ok(payload) => payload,
        Err(issues) => return refused(&request.channel, issues),
    };
    match is_replica(writer, &item_id).await {
        Err(error) => return internal_error(&request.channel, &error),
        Ok(true) => return ask_the_record(writer, request, item_id, Asked::Takeover(from)).await,
        Ok(false) => {}
    }
    let now = writer.now();
    let outcome = writer.write(|transaction| {
        let Some(item) = held_item(transaction, &item_id)? else {
            return Ok(item_not_found(&item_id));
        };
        let taker = match acting_caller(transaction, &acting)? {
            None => return Ok(no_local_person()),
            Some(Caller::Desk(person)) => Some(person),
            Some(Caller::Served(person)) => person,
        };
        let taker_id = taker.as_ref().map(|person| person.id.as_str());
        if let Some(refusal) =
            judge_on_group_step(transaction, &item, taker_id, Act::Takeover, Some(&from))?
        {
            return Ok(Outcome::Done(say_not_permitted(
                transaction,
                writer,
                now,
                &item,
                taker.as_ref(),
                Act::Takeover,
                &refusal,
            )?));
        }
        let previous = holder_view(transaction, item.assignee_id.as_deref())?;
        let (Some(taker), Some((previous_id, previous_name))) = (&taker, &previous) else {
            return Ok(Outcome::Done(nobody_to_take(previous)));
        };
        if *previous_id != from || *previous_id == taker.id {
            return Ok(Outcome::Done(nobody_to_take(previous)));
        }
        // `writeTakeover`: the assignee, and "Dana took this over from Anna." mentioning Anna.
        transaction.execute(
            "UPDATE items SET assignee_id = ?1, updated_at = ?2 WHERE id = ?3",
            rusqlite::params![taker.id, now, item.id],
        )?;
        let body = format!("{} took this over from {previous_name}.", taker.name);
        let posted = post_comment(
            transaction,
            writer,
            now,
            false,
            PostComment {
                item_id: &item.id,
                author: Author::Engine,
                body: &body,
                kind: "note",
                parent_id: None,
                mentions: vec![Target::Human(Some(previous_id.clone()))],
                parse_body: false,
                resolve_mentions: true,
                stays_here: false,
                id: None,
                jira_comment_id: None,
            },
        )?;
        Ok(Outcome::Done(Said {
            data: json!({ "assigneeId": taker.id, "assigneeName": taker.name, "commentId": posted.id, "problem": null }),
            posted: Some(posted),
            asked: None,
            announced: Some(item.id.clone()),
        }))
    });
    finish(writer, request, outcome).await
}

/// `takeOverItem`'s answer where nothing gates the step or the item is already the taker's.
fn nobody_to_take(previous: Option<(String, String)>) -> Said {
    let (id, name) = previous.unzip();
    Said::answer(
        json!({ "assigneeId": id, "assigneeName": name, "commentId": null, "problem": NOBODY_TO_TAKE }),
    )
}

/// `items:assign` after `knowAssignee` (`core::channels`, where no backend is spawned): a
/// replica's assignment to a colleague this machine still has no row for is asked of the record
/// under the id alone, as `askTheRecord` asks it.
pub async fn assign_known(writer: &Writer, request: Request) -> Value {
    assign_as(writer, request, true).await
}

/// `items:assign`: `knowAssignee`, then `assignItem`.
async fn assign(writer: &Writer, request: Request) -> Value {
    assign_as(writer, request, false).await
}

/// `assignItem`, `known` once `knowAssignee` has run on this side.
async fn assign_as(writer: &Writer, request: Request, known: bool) -> Value {
    let (item_id, person_id, acting) = match check_naming(request.payload.as_ref(), "personId") {
        Ok(payload) => payload,
        Err(issues) => return refused(&request.channel, issues),
    };
    match is_replica(writer, &item_id).await {
        Err(error) => return internal_error(&request.channel, &error),
        Ok(true) => {
            return ask_the_record(writer, request, item_id, Asked::Assign(person_id, known)).await;
        }
        Ok(false) => {}
    }
    let now = writer.now();
    let outcome = writer.write(|transaction| {
        // Named only where it adds something: on a desktop the assigner is its one person.
        let by = match acting_caller(transaction, &acting)? {
            None => return Ok(no_local_person()),
            Some(Caller::Desk(_)) => None,
            Some(Caller::Served(person)) => person.map(|person| person.name),
        };
        let Some(item) = held_item(transaction, &item_id)? else {
            return Ok(item_not_found(&item_id));
        };
        assign_to(
            transaction,
            writer,
            now,
            &item,
            &person_id,
            &Assignment::Assign(by),
        )
    });
    finish(writer, request, outcome).await
}

/// `items:moveToVersion` (`moveItemToVersion`), as far as `planVersionMove` refuses before it
/// files a version or the engine is asked whether a run is on the item.
async fn move_to_version(writer: &Writer, request: Request) -> Value {
    let item_id = match check_move_to_version(request.payload.as_ref()) {
        Ok(Some(item_id)) => item_id,
        Ok(None) => return writer.forward(request).await,
        Err(issues) => return refused(&request.channel, issues),
    };
    let outcome = writer.write(|transaction| {
        let Some(item) = held_item(transaction, &item_id)? else {
            return Ok(Outcome::Forward);
        };
        let problem = if item.archived {
            format!(
                "{} is archived, so there is no version for it to move to. Bring it back first.",
                item.key
            )
        } else if item.pipeline_id.is_none() || item.step_id.is_none() {
            format!(
                "{} is on no pipeline, so there is no version of one to move it to.",
                item.key
            )
        } else {
            return Ok(Outcome::Forward);
        };
        Ok(Outcome::Done(Said::answer(json!({
            "moved": false,
            "queued": false,
            "fromVersion": null,
            "toVersion": null,
            "commentId": null,
            "problem": problem,
        }))))
    });
    finish(writer, request, outcome).await
}

/// `items:update` (`updateItemCommand`, `updateItemText`), for an edit of the item's own title,
/// body and priority on a desktop's own item, and the fields of `packs` (`applyJiraEdit`, the
/// developer pack's, rust/W8.md C3) where the core runs the packs' loops that such an edit kicks
/// ([`Writer::kicker`]); elsewhere the backend's own loops are what it kicks, so it is the
/// backend's to answer.
pub async fn update_with(
    writer: &Writer,
    request: Request,
    packs: &[&dyn crate::pack::Pack],
) -> Value {
    let edit = match check_update(request.payload.as_ref(), packs) {
        Ok(Some(edit)) => edit,
        Ok(None) => return writer.forward(request).await,
        Err(issues) => return refused(&request.channel, issues),
    };
    let kicker = writer.kicker();
    if !edit.packs.is_empty() && kicker.is_none() {
        return writer.forward(request).await;
    }
    // A pack's field the contract refuses is refused in the backend's zod's words.
    let declined = packs.iter().any(|pack| {
        edit.packs
            .keys()
            .any(|key| pack.item_update_fields().contains(&key.as_str()))
            && pack.item_update(&edit.packs).is_none()
    });
    if declined {
        return writer.forward(request).await;
    }
    let gone = || Said::answer(json!({ "updated": false, "problem": NO_ITEM }));
    // `getItem`, then `actingCaller`'s `localPerson` (`refusedOnGroupStep`), before the replica
    // is asked about.
    let opened = writer.write(|transaction| {
        if held_item(transaction, &edit.item_id)?.is_none() {
            return Ok(Some(Outcome::Done(gone())));
        }
        if get_person(transaction, LOCAL_PERSON_ID)?.is_none() {
            return Ok(Some(no_local_person()));
        }
        Ok(None)
    });
    match opened {
        Err(error) => return internal_error(&request.channel, &error),
        Ok(Some(outcome)) => return finish(writer, request, Ok(outcome)).await,
        Ok(None) => {}
    }
    // `refusedEditOnReplica`: on an item the record holds, this machine asks who holds it and
    // how its step is owned, and may say so on the thread.
    match is_replica(writer, &edit.item_id).await {
        Err(error) => return internal_error(&request.channel, &error),
        Ok(true) => return writer.forward(request).await,
        Ok(false) => {}
    }
    let now = writer.now();
    let outcome = writer.write(|transaction| {
        if held_item(transaction, &edit.item_id)?.is_none() {
            return Ok(Outcome::Done((gone(), Vec::new(), Vec::new())));
        }
        // `shapeOf`: the item's type, its two json columns read as drizzle reads them.
        if let Some(row) = first(
            transaction,
            "SELECT item_types.spec_shape, item_types.action_overrides FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE items.id = ?1",
            &[bound(&edit.item_id)],
        )? {
            json_column(&row[0], "item_types.spec_shape")?;
            json_column(&row[1], "item_types.action_overrides")?;
        }
        let texts = edit.title.is_some() || edit.body.is_some() || edit.priority.is_some();
        // Nothing named, nothing done, and no refusal either.
        if !texts && edit.packs.is_empty() {
            return Ok(Outcome::Done((
                Said::answer(json!({ "updated": false, "problem": null })),
                Vec::new(),
                Vec::new(),
            )));
        }
        // The packs' halves next (`applyJiraEdit`), the other edit that can be refused: a
        // refusal leaves the item as it was, its text included.
        let mut notes = Vec::new();
        let mut kicks = Vec::new();
        if !edit.packs.is_empty() {
            for pack in packs {
                if !edit
                    .packs
                    .keys()
                    .any(|key| pack.item_update_fields().contains(&key.as_str()))
                {
                    continue;
                }
                let Some(write) = pack.item_update(&edit.packs) else {
                    return Ok(Outcome::Forward);
                };
                match write(transaction, &edit.item_id, now)? {
                    crate::pack::ItemEdited::Refused(problem) => {
                        return Ok(Outcome::Done((
                            Said::answer(json!({ "updated": false, "problem": problem })),
                            Vec::new(),
                            Vec::new(),
                        )));
                    }
                    crate::pack::ItemEdited::Written { notes: said, kick } => {
                        notes.extend(said);
                        kicks.extend(kick);
                    }
                }
            }
        }
        // EO's notes on what the packs changed, in the order they were said (`postComment`,
        // EO's own, never mirrored).
        let mut posted = Vec::new();
        for note in &notes {
            posted.push(post_comment(
                transaction,
                writer,
                now,
                false,
                PostComment {
                    item_id: &edit.item_id,
                    author: Author::Engine,
                    body: note,
                    kind: "note",
                    parent_id: None,
                    mentions: Vec::new(),
                    parse_body: false,
                    resolve_mentions: true,
                    stays_here: false,
                    id: Some(writer.new_id()),
                    jira_comment_id: None,
                },
            )?);
        }
        let done = Said {
            data: json!({ "updated": true, "problem": null }),
            posted: None,
            asked: None,
            announced: Some(edit.item_id.clone()),
        };
        if !texts {
            return Ok(Outcome::Done((done, posted, kicks)));
        }
        // `updateItem`: the fields sent, and `updated_at`.
        let mut statement = "UPDATE items SET updated_at = ?1".to_owned();
        let mut parameters = vec![Sql::Integer(now)];
        for (column, value) in [
            ("title", edit.title.clone().map(Sql::Text)),
            ("body", edit.body.clone().map(Sql::Text)),
            ("priority", edit.priority.map(Sql::Integer)),
        ] {
            if let Some(value) = value {
                parameters.push(value);
                statement.push_str(&format!(", {column} = ?{}", parameters.len()));
            }
        }
        parameters.push(bound(&edit.item_id));
        statement.push_str(&format!(" WHERE id = ?{}", parameters.len()));
        transaction.execute(&statement, params_from_iter(parameters))?;
        Ok(Outcome::Done((done, posted, kicks)))
    });
    // The notes' announcements as `postComment` made them, then the kick
    // (`requestJiraPullDrain`), then the item's.
    let outcome = outcome.map(|outcome| match outcome {
        Outcome::Forward => Outcome::Forward,
        Outcome::Thrown(message) => Outcome::Thrown(message),
        Outcome::Done((said, posted, kicks)) => {
            for posted in posted {
                announce_posted(writer, posted);
            }
            if let Some(kicker) = &kicker {
                for kick in kicks {
                    kicker(kick);
                }
            }
            Outcome::Done(said)
        }
    });
    finish(writer, request, outcome).await
}

/// `messages:dismiss` and `messages:answer`: answered here unless the message is the
/// organisation's record's, or answering it sets something off in the backend.
fn handle_message(
    store: &Store,
    writer: &Writer,
    request: &Request,
    how: How,
    core_sends_copies: bool,
) -> Option<Answer> {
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
        let source = match &row[1] {
            Sql::Text(source)
                if how == How::Answered && ANSWER_SETS_OFF.contains(&source.as_str()) =>
            {
                Some(source.as_str())
            }
            _ => None,
        };
        if copy && !core_sends_copies {
            return None;
        }
        if copy {
            // `isRecordCopy`: the organisation's record answers it, over the network. Where no
            // backend was spawned the core's device record sends it (W8 LF-1); else the backend's.
            let mut asked = Map::new();
            asked.insert("messageId".into(), json!(press.message_id));
            asked.insert("how".into(), json!(how.word()));
            asked.insert(
                "answer".into(),
                press
                    .answer
                    .as_ref()
                    .map_or(Value::Null, |answer| json!(answer)),
            );
            if let Some(acting) = payload
                .as_ref()
                .and_then(|fields| fields.get("actingDeviceId"))
            {
                asked.insert("actingDeviceId".into(), acting.clone());
            }
            asked.insert("by".into(), json!({ "kind": "person" }));
            let sent = writer.reach("supervisor.handleRecordMessage", Value::Object(asked))?;
            let channel = request.channel.clone();
            return Some(Box::pin(async move {
                match sent.await {
                    Ok(handled) if handled["ok"] == true => {
                        super::ok(json!({ "message": handled["message"], "problem": null }))
                    }
                    Ok(handled) => {
                        super::ok(json!({ "message": null, "problem": handled["problem"] }))
                    }
                    Err(error) => internal_error(&channel, &error),
                }
            }));
        }
        if let Some(source) = source {
            // Where no backend is spawned, what the answer sets going is set here
            // (`Writer::on_message_answered`, rust/W8.md B2), after the press, as `actOnAnswer`
            // runs after `answerMessageCommand`; otherwise the backend answers it.
            let handler = writer.answer_handler(source)?;
            let pressed = press_message(writer, how, &press);
            let channel = request.channel.clone();
            return Some(Box::pin(async move {
                match pressed {
                    Ok(data) => {
                        if data["message"].is_object() {
                            handler(data["message"].clone()).await;
                        }
                        super::ok(data)
                    }
                    Err(error) => internal_error(&channel, &error),
                }
            }));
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
pub(crate) fn stored_options(stored: &Value) -> Value {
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
pub(crate) fn handled_by_of(recorded: &Value) -> Option<Value> {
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

/// `openMessageOf(db, messageId, actingDeviceId)`'s refusal, where it throws one: the message
/// is not the caller's or is gone, or it is no longer open. What the remote record asks before it
/// sends a press on (W8 C1); `actingDeviceId` is absent as `undefined`, the operator's as `null`.
pub(crate) fn open_message_refusal(
    connection: &Connection,
    message_id: &str,
    acting: &Value,
) -> R<Option<String>> {
    let acting = match acting {
        Value::Null => Acting::Operator,
        Value::String(device) => Acting::Device(device.clone()),
        _ => Acting::Absent,
    };
    let message = first(
        connection,
        &format!("SELECT {MESSAGE_COLUMNS} FROM messages WHERE id = ?1"),
        &[bound(message_id)],
    )?
    .map(Message::read)
    .transpose()?;
    let Some(message) = message else {
        return Ok(Some(NOT_YOURS.to_owned()));
    };
    if !message_recipients(connection, &acting)?
        .iter()
        .any(|who| who.matches(&message.row[1]))
    {
        return Ok(Some(NOT_YOURS.to_owned()));
    }
    if message.row[8] == Sql::Null {
        return Ok(None);
    }
    let by = match message.handled_by.get("kind").and_then(Value::as_str) {
        None | Some("person") => String::new(),
        Some(_) => format!(" by {}", handled_by_words(&message.handled_by)),
    };
    let handled = message.how.as_deref().unwrap_or("handled");
    Ok(Some(format!("That message was already {handled}{by}.")))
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
