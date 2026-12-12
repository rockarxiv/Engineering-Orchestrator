//! Items and what hangs off them: the reads of this group that are only the database and the
//! registry the backend builds from its packs (`super::registry`).
//!
//! Ported:
//!
//! - `inbox:list` — `listInbox` (`ipc/domainQueries.ts`), scoped as its registration in
//!   `ipc/handlers.ts` scopes it: `boardProjectId` (`scopedProjectId`, `actingCaller`,
//!   `visibleProjectIds` and `visibleProjects` in `identity/acting.ts`, `activeProjectId` in
//!   `ipc/repositoryCommands.ts`), the reader from `actingReader` and the recipients from
//!   `messageRecipientsFor` (`messages/messages.ts`). The rows are `openMentionsForHuman`
//!   (`db/repos/commentsRepo.ts`, with `whoseInbox`'s per-item identity), each item read as
//!   `getItem` reads it — joined to its type, so a typeless item is no item — and the rest of
//!   `openMentionRows`: `blocking` off the item's runs, `authorName`, `waitingOnFor` over the step
//!   as the item's own version has it (`stepForItem`, `boundGraphForItem`, whose snapshot is
//!   trusted only where `PipelineGraphSnapshotSchema` accepts it, checked here in full), and
//!   "you" from `viewerFor` (`identity/viewer.ts`). The messages are `listOpenMessages` and
//!   `listRecentlyHandledMessages` (`db/repos/messagesRepo.ts`) as `toDomain` reads them back.
//!   The summary's "everything is blocked" is derived exactly as there, over every live item by
//!   its own version (`finishedItemIds`, `stepsByItemVersion`) — nothing about the inbox is
//!   stored (invariant 6).
//! - `costs:getForItem` — `getItemCost` (`ipc/costHandlers.ts`): `sumCostCentsForItem`
//!   (`db/repos/runsRepo.ts`) and `sideCallLinesForItem` (`db/repos/sideCallsRepo.ts`), previews
//!   nought, side calls rounded per spend group.
//!
//! - `items:list` and `items:listArchived` — `listItemSummaries` and `listArchivedSummaries`,
//!   scoped by `boardProjectId` as `inbox:list` is, narrowed by every filter as a term of the one
//!   statement that reads the rows (`itemRowTerms`: the step's name as the item's own version has
//!   it, `boundStepFieldSql`; the title folded by `eo_fold_case`), the board without an archived
//!   project's items or a trial's (`onTheBoard`), and each row through `summarise`: its step by its
//!   own version, a container's progress over its stories, the dependency edges each rule holds
//!   by (`gateArrivals`, `finishedItemIds`), the workspace badge (`resolveItemWorkspace`), the
//!   Jira address (`jiraUrlFor`), `needsAttention` derived as it is there (invariant 6), the
//!   newest run, and the person on a human step. A card's `dispatchHold` is the dispatch gate the
//!   developer pack installs (`installedGateRefusal`), ported in `super::registry`. Recorded in
//!   `ported-items-board.json` ([`BOARD_CHANNELS`]).
//!
//!   Where a backend runs, three boards are handed back to it unchanged
//!   (`Router::with_partial`, [`register`]), decided from the rows before anything is answered:
//!   one with a card on a step that keeps checking and a watch row for its stay
//!   (`currentWatchViews`: the view's `checking` is the supervisor's `checksInFlight`, held in the
//!   backend's memory); one with a card a job filed (`originIndex`); and one where a listed item
//!   declares `touches` (the overlap hold, `touchesHoldsOf`). Where none was spawned the core
//!   answers all three itself ([`register_without_backend`], W8 LF-1, recorded in
//!   `ported-items-beyond.json`): the origin from `super::jobs::origin_index`, the watch from the
//!   core supervisor's `current_watch_views` with `checking` from its own checks in flight
//!   (`ChecksInFlight::running`), and the overlap hold from its `touches_holds_of` over the
//!   registry's `capacityKeyOf`, worded by `touchesHoldLine`.
//!
//! - `items:get` and `items:getSections` — `getItemDetail` and `getItemSections`, every section
//!   the TypeScript builds, recorded in `ported-items-detail.json` ([`DETAIL_CHANNELS`]):
//!   `ownFieldsSection` (the board's own `summarise` of this item alone, `summaryOf`, or the
//!   fallback summary for an item the board does not list; the description, criteria by the
//!   type's criteria field, `typeKey`, the item's own files and their Jira sync, `jiraSync`,
//!   `jiraConnected`, `reference` and `reviewers` as `effectiveReference` and
//!   `effectiveReviewers` read them, `contentRefusal` as `refuseIfUntouchable` decides it, and
//!   `attachmentSync` off the Jira outbox, which this only reads); `threadSection` (the thread
//!   whole, a page of it or the window a caller asked for, each comment as `commentViewer` draws
//!   it, and the output lifted above it, `outputFor`); `transitionsSection`; `runsSection`
//!   through `runView` (`runActionName`, `notCheckedOf`, `providerSteersLiveTurns`);
//!   `decisionsFor`, each result resolved as `resolveDecisionRoute` resolves it — the engine's
//!   pure `resolveRoute` over the item's own version's graph and `handOffTargets`; and
//!   `dependsOnSection`. Nothing in any of these writes: the attachments' sync state is read off
//!   `attachments`, `jira_attachment_links` and `outbox`, and nothing is queued.
//!
//!   Where a backend runs, requests whose `ticket` part needs what the board hands back are
//!   handed back too: an item on a step that keeps checking with a watch row for it
//!   (`itemWatchView`), an item a job filed (`originOfItem`), and an item whose board summary the
//!   board itself hands back (`touches`). Where none was spawned the core answers them
//!   ([`register_without_backend`]): `super::jobs::origin_of_item` and the core supervisor's
//!   `item_watch_view`. A Jira binding whose transition fields `JiraTransitionFieldConfigSchema`
//!   accepts is read as any other; one it refuses is data no writer in EO stores, handed back
//!   where a backend runs and refused in words where none does. A call that leaves the `ticket`
//!   part out is answered.
//!
//! - `items:resolveKey` — `resolveItemKey` (`ipc/domainQueries.ts`): an item's key, trimmed and
//!   upper-cased, as its id, or the sentence saying why there is none; what the MCP host asks for
//!   a key where a tool takes an item's id (rust/W8.md M1c). Recorded in `ported-items-keys.json`
//!   ([`KEY_CHANNELS`]).
//!
//! Left with the backend:
//!
//! - `costs:getDaily` — the day is the backend's *local* calendar day (`startOfDayForKey`,
//!   `endOfLocalDay` in `dateUtils.ts` and `costHandlers.ts`, over `Date`'s time zone), which
//!   this crate has no time-zone database to reproduce, and an omitted `date` is today by the
//!   backend's clock (`Date.now()`).
//!
//! A row the TypeScript could not read — JSON that does not parse, a value its response schema
//! refuses, a database with no local person — is an error here as it is there
//! (`super::answer`). Those are not recorded: an unpackaged backend words them in V8's own
//! messages. The same holds for a `managed.personId` stored as anything but a string, `null` or a
//! number (which no writer in EO stores): better-sqlite3 cannot bind it, and every read here that
//! asks for it is one the backend binds it in.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde_json::{Map, Value, json};

use super::received;
use super::store::Store;
use super::write::Writer;
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 2] = ["inbox:list", "costs:getForItem"];

/// The board's two lists, which the registry unblocked (the dispatch gate the developer pack
/// installs), recorded on their own (`ported-items-board.json`).
pub const BOARD_CHANNELS: [&str; 2] = ["items:list", "items:listArchived"];

/// The item page, whole or in parts, recorded on their own (`ported-items-detail.json`).
pub const DETAIL_CHANNELS: [&str; 2] = ["items:get", "items:getSections"];

/// An item's key turned into its id, which an MCP tool asks wherever it is handed a key for an id
/// (rust/W8.md M1c), recorded on its own (`ported-items-keys.json`).
pub const KEY_CHANNELS: [&str; 1] = ["items:resolveKey"];

/// `LOCAL_PERSON_ID` (`packages/core/src/people.ts`).
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";
/// `ACTIVE_PROJECT_KEY` (`ipc/repositoryCommands.ts`).
const ACTIVE_PROJECT_KEY: &str = "ui.activeProjectId";
/// `MANAGED_PERSON_ID_KEY` (`identity/viewer.ts`).
const MANAGED_PERSON_ID_KEY: &str = "managed.personId";
/// `INBOX_HANDLED_MESSAGES_SHOWN` (`packages/core/src/messages.ts`).
const INBOX_HANDLED_MESSAGES_SHOWN: i64 = 10;
/// `MICROCENTS_PER_CENT` (`packages/core/src/side-calls.ts`).
const MICROCENTS_PER_CENT: f64 = 1_000_000.0;
/// `ACTING_DEVICE`'s `.max(100)`, in code points as EO's zod counts them.
const ACTING_DEVICE_MAX: usize = 100;

pub fn register(router: Router, store: Arc<Store>) -> Router {
    let inbox = Arc::clone(&store);
    let board = Arc::clone(&store);
    let archive = Arc::clone(&store);
    let page = Arc::clone(&store);
    let sections = Arc::clone(&store);
    let keys = Arc::clone(&store);
    router
        .with_partial("items:get", move |request: &Request| {
            detail_answer(&page, request, false)
        })
        .with_partial("items:getSections", move |request: &Request| {
            detail_answer(&sections, request, true)
        })
        .with_partial("items:list", move |request: &Request| {
            board_answer(&board, request, false)
        })
        .with_partial("items:listArchived", move |request: &Request| {
            board_answer(&archive, request, true)
        })
        .with("inbox:list", move |request: Request| -> Answer {
            super::answer(&request, inbox_payload, |payload| {
                inbox.read(|connection| Ok(inbox_list(connection, &payload)))?
            })
        })
        .with("items:resolveKey", move |request: Request| -> Answer {
            super::answer(&request, key_payload, |key| {
                keys.read(|connection| Ok(resolve_key(connection, &key)))?
            })
        })
        .with("costs:getForItem", move |request: Request| -> Answer {
            super::answer(&request, item_id_payload, |item_id| {
                store.read(|connection| Ok(item_cost(connection, &item_id)))?
            })
        })
}

pub(crate) type Read<T> = Result<T, String>;

fn sql<T>(result: rusqlite::Result<T>) -> Read<T> {
    result.map_err(|error| error.to_string())
}

// ── Payloads ────────────────────────────────────────────────────────

/// Who a request acts as (`actingDeviceId`): absent on a desktop, `null` for the operator's key,
/// or a signed-in device.
enum Acting {
    Absent,
    Operator,
    Device(String),
}

struct InboxPayload {
    /// `projectId`, where it is a string: absent and `null` both fall back to the active project.
    project_id: Option<String>,
    acting: Acting,
}

fn expected_string(value: Option<&Value>) -> String {
    format!(
        "Invalid input: expected string, received {}",
        received(value)
    )
}

fn expected_object(value: Option<&Value>) -> Vec<String> {
    vec![format!(
        "Invalid input: expected object, received {}",
        received(value)
    )]
}

/// `z.object({ projectId: z.string().nullable().optional(), ...ACTING_DEVICE }).default({})`.
fn inbox_payload(payload: Option<&Value>) -> Result<InboxPayload, Vec<String>> {
    let fields = match payload {
        None => {
            return Ok(InboxPayload {
                project_id: None,
                acting: Acting::Absent,
            });
        }
        Some(Value::Object(fields)) => fields,
        other => return Err(expected_object(other)),
    };
    let mut issues = Vec::new();
    let project_id = match fields.get("projectId") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(expected_string(other));
            None
        }
    };
    let acting = match fields.get("actingDeviceId") {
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
            issues.push(expected_string(other));
            Acting::Absent
        }
    };
    if issues.is_empty() {
        Ok(InboxPayload { project_id, acting })
    } else {
        Err(issues)
    }
}

/// `z.object({ itemId: z.string() })`.
fn item_id_payload(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let Some(Value::Object(fields)) = payload else {
        return Err(expected_object(payload));
    };
    match fields.get("itemId") {
        Some(Value::String(id)) => Ok(id.clone()),
        other => Err(vec![expected_string(other)]),
    }
}

/// `{ key: z.string() }`.
fn key_payload(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let Some(Value::Object(fields)) = payload else {
        return Err(expected_object(payload));
    };
    match fields.get("key") {
        Some(Value::String(key)) => Ok(key.clone()),
        other => Err(vec![expected_string(other)]),
    }
}

/// `resolveItemKey` (`ipc/domainQueries.ts`): the item a key names, case and padding forgiven,
/// archived ones found — or why there is none. The project is the first by creation to hold the
/// prefix (`listProjects(db).find`); an item on no project is named by a prefix no project holds.
/// The item is read as `getItemByKey` reads it, joined to its type.
fn resolve_key(connection: &Connection, key: &str) -> Read<Value> {
    let wanted = super::js_trim(key).to_uppercase();
    let numbered = wanted.rfind('-').filter(|dash| *dash > 0).and_then(|dash| {
        let number = &wanted[dash + 1..];
        (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())).then_some(dash)
    });
    let Some(dash) = numbered else {
        return Ok(json!({
            "itemId": null,
            "problem": format!("\"{key}\" is not an item key: a key is a project's prefix, a hyphen and a number, like EO-486."),
        }));
    };
    let prefix = &wanted[..dash];
    let project: Option<(String, String)> = sql(
        connection
            .query_row(
                "select \"id\", \"name\" from \"projects\" where \"key_prefix\" = ?1 order by \"created_at\" asc limit 1",
                [prefix],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional(),
    )?;
    let item: Option<(String, Option<String>)> = sql(
        connection
            .query_row(
                "select \"items\".\"id\", \"items\".\"project_id\" from \"items\" inner join \"item_types\" on \"items\".\"type_id\" = \"item_types\".\"id\" where \"items\".\"key\" = ?1",
                [&wanted],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional(),
    )?;
    if project.is_none() && item.as_ref().is_none_or(|(_, project)| project.is_some()) {
        return Ok(json!({
            "itemId": null,
            "problem": format!("\"{key}\" names no item: no project's keys begin \"{prefix}-\". projects_list names every project."),
        }));
    }
    let on = project.as_ref().map(|(id, _)| id.clone());
    match item {
        Some((id, project_id)) if project_id == on => Ok(json!({ "itemId": id, "problem": null })),
        _ => {
            let place = project.map_or_else(
                || "nothing".to_owned(),
                |(_, name)| format!("nothing on {name}"),
            );
            Ok(json!({
                "itemId": null,
                "problem": format!("\"{key}\" names no item: {place} has that key. items_list lists the keys there are."),
            }))
        }
    }
}

// ── What JavaScript makes of a stored value ─────────────────────────

/// A number as `JSON.stringify` writes it: integral values without a fraction, `-0` as `0`.
pub(crate) fn js_number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9.2e18 {
        // In range and integral, so the conversion is exact.
        #[allow(clippy::cast_possible_truncation)]
        let integral = value as i64;
        json!(integral)
    } else {
        json!(value)
    }
}

/// A stored number as better-sqlite3 hands it to JavaScript.
fn stored_number(value: &Sql) -> Option<f64> {
    match value {
        #[allow(clippy::cast_precision_loss)]
        Sql::Integer(integer) => Some(*integer as f64),
        Sql::Real(real) => Some(*real),
        _ => None,
    }
}

/// A column a response schema holds to `z.number()`: anything else fails the answer.
fn number(value: &Sql, what: &str) -> Read<Value> {
    stored_number(value)
        .map(js_number)
        .ok_or_else(|| format!("{what} is not a number"))
}

/// `z.number().nullable()`.
fn nullable_number(value: &Sql, what: &str) -> Read<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        other => number(other, what),
    }
}

/// `Math.round`: halves go up, towards positive infinity.
fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// JavaScript's `StrWhiteSpaceChar`: white space and line terminators.
fn js_space(character: char) -> bool {
    character == '\u{feff}' || (character.is_whitespace() && character != '\u{85}')
}

/// `Number(text)`.
pub(crate) fn js_text_number(text: &str) -> f64 {
    let trimmed = text.trim_matches(js_space);
    if trimmed.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = trimmed.strip_prefix(prefix) {
            if digits.is_empty() {
                return f64::NAN;
            }
            let mut total = 0.0_f64;
            for digit in digits.chars() {
                match digit.to_digit(radix) {
                    Some(value) => total = total * f64::from(radix) + f64::from(value),
                    None => return f64::NAN,
                }
            }
            return total;
        }
    }
    let unsigned = trimmed
        .strip_prefix('+')
        .or_else(|| trimmed.strip_prefix('-'))
        .unwrap_or(trimmed);
    if unsigned == "Infinity" {
        return if trimmed.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    // Rust's grammar is JavaScript's, but for the words it also accepts ("inf", "nan").
    if !unsigned.starts_with(|first: char| first.is_ascii_digit() || first == '.') {
        return f64::NAN;
    }
    trimmed.parse().unwrap_or(f64::NAN)
}

/// A boolean column as drizzle reads it: `Number(value) === 1`.
pub(crate) fn js_bool(value: &Sql) -> bool {
    match value {
        Sql::Integer(integer) => *integer == 1,
        Sql::Real(real) => *real == 1.0,
        Sql::Text(text) => js_text_number(text) == 1.0,
        Sql::Null | Sql::Blob(_) => false,
    }
}

/// A json column as drizzle reads it: `JSON.parse` of the text, which throws on anything else.
pub(crate) fn json_column(value: &Sql, what: &str) -> Read<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        Sql::Text(text) => {
            serde_json::from_str(text).map_err(|error| format!("{what} is not JSON: {error}"))
        }
        _ => Err(format!("{what} is not JSON text")),
    }
}

/// A text column that may be null.
pub(crate) fn optional_text(value: Sql, what: &str) -> Read<Option<String>> {
    match value {
        Sql::Null => Ok(None),
        Sql::Text(text) => Ok(Some(text)),
        _ => Err(format!("{what} is not text")),
    }
}

/// A text column that may not.
pub(crate) fn text(value: Sql, what: &str) -> Read<String> {
    optional_text(value, what)?.ok_or_else(|| format!("{what} is null"))
}

/// Every column of one row, as SQLite holds them.
fn values(row: &rusqlite::Row<'_>, count: usize) -> rusqlite::Result<Vec<Sql>> {
    (0..count).map(|index| row.get::<_, Sql>(index)).collect()
}

/// Every row a statement answers, raw.
pub(crate) fn all(
    connection: &Connection,
    statement: &str,
    parameters: &[Sql],
) -> Read<Vec<Vec<Sql>>> {
    let mut prepared = sql(connection.prepare_cached(statement))?;
    let count = prepared.column_count();
    let rows = sql(prepared.query_map(params_from_iter(parameters), |row| values(row, count)))?;
    sql(rows.collect())
}

/// Takes column `index` out of a raw row.
pub(crate) fn take(row: &mut [Sql], index: usize) -> Sql {
    std::mem::replace(&mut row[index], Sql::Null)
}

/// `(?1, ?2, …)` for `count` parameters starting at `from`.
pub(crate) fn marks(from: usize, count: usize) -> String {
    let marks: Vec<String> = (from..from + count)
        .map(|index| format!("?{index}"))
        .collect();
    format!("({})", marks.join(", "))
}

/// `getSetting` before its fallback: the stored JSON, or `None` with no row. Read on the
/// connection already held, so as not to take the store's lock a second time.
pub(crate) fn setting(connection: &Connection, key: &str) -> Read<Option<Value>> {
    let stored: Option<Sql> = sql(connection
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional())?;
    stored.map(|value| json_column(&value, key)).transpose()
}

// ── Who is asking ───────────────────────────────────────────────────

/// A person id as JavaScript holds one where it came from a setting: usually a string, but
/// `getSetting` casts rather than checks, so `null` and a number pass through as themselves.
#[derive(Clone, Debug, PartialEq)]
enum Who {
    Id(String),
    Null,
    Number(f64),
}

impl Who {
    /// `=== id`.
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
}

/// `signedInPersonId`: the organisation's person this desktop is signed in as, or the local one.
fn signed_in_person_id(connection: &Connection) -> Read<Who> {
    match setting(connection, MANAGED_PERSON_ID_KEY)? {
        None => Ok(Who::Id(LOCAL_PERSON_ID.into())),
        Some(Value::String(id)) if id.is_empty() => Ok(Who::Id(LOCAL_PERSON_ID.into())),
        Some(Value::String(id)) => Ok(Who::Id(id)),
        Some(Value::Null) => Ok(Who::Null),
        Some(Value::Number(number)) => Ok(Who::Number(number.as_f64().unwrap_or(f64::NAN))),
        Some(_) => Err(format!("{MANAGED_PERSON_ID_KEY} cannot be bound")),
    }
}

/// `viewerIds`: both of this machine's identities, the signed-in one first.
fn viewer_ids(connection: &Connection) -> Read<Vec<Who>> {
    let signed_in = signed_in_person_id(connection)?;
    Ok(if signed_in.is(LOCAL_PERSON_ID) {
        vec![signed_in]
    } else {
        vec![signed_in, Who::Id(LOCAL_PERSON_ID.into())]
    })
}

#[derive(Clone)]
struct Person {
    id: String,
    name: String,
    is_admin: bool,
}

const PERSON_COLUMNS: &str = "id, name, is_admin";

fn person(mut row: Vec<Sql>) -> Read<Person> {
    Ok(Person {
        id: text(take(&mut row, 0), "people.id")?,
        name: text(take(&mut row, 1), "people.name")?,
        is_admin: js_bool(&row[2]),
    })
}

/// `listPeople`: oldest first.
fn list_people(connection: &Connection) -> Read<Vec<Person>> {
    all(
        connection,
        &format!("SELECT {PERSON_COLUMNS} FROM people ORDER BY created_at, id"),
        &[],
    )?
    .into_iter()
    .map(person)
    .collect()
}

/// `getPerson`.
fn get_person(connection: &Connection, id: &str) -> Read<Option<Person>> {
    all(
        connection,
        &format!("SELECT {PERSON_COLUMNS} FROM people WHERE id = ?1"),
        &[Sql::Text(id.into())],
    )?
    .into_iter()
    .next()
    .map(person)
    .transpose()
}

/// `ActingCaller`.
struct Caller {
    person: Option<Person>,
    admin: bool,
    served: bool,
}

/// `actingCaller`.
fn acting_caller(connection: &Connection, acting: &Acting) -> Read<Caller> {
    match acting {
        Acting::Absent => {
            let local = get_person(connection, LOCAL_PERSON_ID)?.ok_or_else(|| {
                "no local person row — migration 0077 creates it, so this database has not been migrated".to_owned()
            })?;
            Ok(Caller {
                person: Some(local),
                admin: true,
                served: false,
            })
        }
        Acting::Operator => Ok(Caller {
            person: None,
            admin: true,
            served: true,
        }),
        Acting::Device(device) => {
            let owner = all(
                connection,
                "SELECT devices.person_id FROM devices INNER JOIN people ON people.id = devices.person_id WHERE devices.id = ?1",
                &[Sql::Text(device.clone())],
            )?
            .into_iter()
            .next();
            let Some(mut owner) = owner else {
                return Ok(Caller {
                    person: None,
                    admin: false,
                    served: true,
                });
            };
            let person = get_person(connection, &text(take(&mut owner, 0), "devices.person_id")?)?;
            Ok(Caller {
                admin: person.as_ref().is_some_and(|person| person.is_admin),
                person,
                served: true,
            })
        }
    }
}

/// `visibleProjectIds`: `None` is every project.
fn visible_project_ids(connection: &Connection, caller: &Caller) -> Read<Option<HashSet<String>>> {
    if !caller.served || caller.admin {
        return Ok(None);
    }
    let Some(person) = &caller.person else {
        return Ok(Some(HashSet::new()));
    };
    if list_people(connection)?.len() <= 1 {
        return Ok(None);
    }
    let groups: Vec<Sql> = all(
        connection,
        "SELECT group_id FROM group_members WHERE person_id IN (?1)",
        &[Sql::Text(person.id.clone())],
    )?
    .into_iter()
    .map(|mut row| take(&mut row, 0))
    .collect();
    let mut visible = HashSet::new();
    let me = Sql::Text(person.id.clone());
    for mut row in all(
        connection,
        "SELECT DISTINCT project_id FROM items WHERE (project_id IS NOT NULL AND (created_by = ?1 OR assignee_id = ?1))",
        std::slice::from_ref(&me),
    )? {
        if let Some(project) = optional_text(take(&mut row, 0), "items.project_id")? {
            visible.insert(project);
        }
    }
    let owned = if groups.is_empty() {
        "pipeline_steps.owner_person_id = ?1".to_owned()
    } else {
        format!(
            "(pipeline_steps.owner_person_id = ?1 OR pipeline_steps.owner_group_id IN {})",
            marks(2, groups.len())
        )
    };
    let mut parameters = vec![me];
    parameters.extend(groups);
    for mut row in all(
        connection,
        &format!(
            "SELECT DISTINCT pipelines.project_id FROM pipeline_steps INNER JOIN pipelines ON pipelines.id = pipeline_steps.pipeline_id WHERE (pipelines.project_id IS NOT NULL AND {owned})"
        ),
        &parameters,
    )? {
        if let Some(project) = optional_text(take(&mut row, 0), "pipelines.project_id")? {
            visible.insert(project);
        }
    }
    Ok(Some(visible))
}

/// Every project that is not archived, oldest first (`listProjects`, filtered).
fn live_project_ids(connection: &Connection) -> Read<Vec<String>> {
    let mut live = Vec::new();
    for mut row in all(
        connection,
        "SELECT id, archived_at FROM projects ORDER BY created_at ASC",
        &[],
    )? {
        if row[1] == Sql::Null {
            live.push(text(take(&mut row, 0), "projects.id")?);
        }
    }
    Ok(live)
}

/// `visibleProjects`.
fn visible_projects(connection: &Connection, caller: &Caller) -> Read<Vec<String>> {
    let allowed = visible_project_ids(connection, caller)?;
    let every = live_project_ids(connection)?;
    Ok(match allowed {
        None => every,
        Some(allowed) => every
            .into_iter()
            .filter(|id| allowed.contains(id))
            .collect(),
    })
}

/// `activeProjectId`: the setting where it names a live project, else the oldest live one.
pub(crate) fn active_project_id(connection: &Connection) -> Read<Option<String>> {
    let projects = live_project_ids(connection)?;
    if projects.is_empty() {
        return Ok(None);
    }
    let stored = setting(connection, ACTIVE_PROJECT_KEY)?;
    let chosen = projects
        .iter()
        .find(|id| matches!(&stored, Some(Value::String(stored)) if stored == *id))
        .unwrap_or(&projects[0]);
    Ok(Some(chosen.clone()))
}

/// `scopedProjectId`.
fn scoped_project_id(
    connection: &Connection,
    caller: &Caller,
    requested: Option<String>,
) -> Read<Option<String>> {
    let allowed = visible_project_ids(connection, caller)?;
    match allowed {
        None => Ok(requested),
        Some(allowed) if requested.as_ref().is_some_and(|id| allowed.contains(id)) => Ok(requested),
        Some(_) => Ok(visible_projects(connection, caller)?.into_iter().next()),
    }
}

// ── Items, steps and versions ───────────────────────────────────────

struct Item {
    id: String,
    key: String,
    title: String,
    type_label: String,
    step_id: Option<String>,
    held: bool,
    trial: bool,
    preview: bool,
    pipeline_id: Option<String>,
    version_id: Option<String>,
    assignee_id: Option<String>,
}

/// `selectItems`: every item read is joined to its type.
const ITEM_COLUMNS: &str = "items.id, items.key, items.title, item_types.label, items.step_id, items.held_at, items.trial_at, items.preview_at, items.pipeline_id, items.pipeline_version_id, items.assignee_id, items.spec";
const ITEM_FROM: &str = "items INNER JOIN item_types ON items.type_id = item_types.id";

/// One item as `toDomain` reads it, with the json drizzle parses on the way.
fn item(connection: &Connection, mut row: Vec<Sql>) -> Read<Item> {
    json_column(&row[11], "items.spec")?;
    let id = text(take(&mut row, 0), "items.id")?;
    for mut extension in all(
        connection,
        "SELECT data FROM item_extensions WHERE item_id = ?1",
        &[Sql::Text(id.clone())],
    )? {
        json_column(&take(&mut extension, 0), "item_extensions.data")?;
    }
    Ok(Item {
        id,
        key: text(take(&mut row, 1), "items.key")?,
        title: text(take(&mut row, 2), "items.title")?,
        type_label: text(take(&mut row, 3), "item_types.label")?,
        step_id: optional_text(take(&mut row, 4), "items.step_id")?,
        held: row[5] != Sql::Null,
        trial: row[6] != Sql::Null,
        preview: row[7] != Sql::Null,
        pipeline_id: optional_text(take(&mut row, 8), "items.pipeline_id")?,
        version_id: optional_text(take(&mut row, 9), "items.pipeline_version_id")?,
        assignee_id: optional_text(take(&mut row, 10), "items.assignee_id")?,
    })
}

/// `getItem`.
fn get_item(connection: &Connection, id: &str) -> Read<Option<Item>> {
    all(
        connection,
        &format!("SELECT {ITEM_COLUMNS} FROM {ITEM_FROM} WHERE items.id = ?1"),
        &[Sql::Text(id.into())],
    )?
    .into_iter()
    .next()
    .map(|row| item(connection, row))
    .transpose()
}

/// Which live items a read takes: every one (`listItems`), or one project's, `None` being the
/// items on no project (`listItemsForProject`).
#[derive(Clone, Copy)]
enum Owner<'a> {
    Every,
    Project(Option<&'a str>),
}

/// The live items, without any on an archived project (`withoutArchivedProjects`).
fn live_items(connection: &Connection, owner: Owner<'_>) -> Read<Vec<Item>> {
    let (term, parameters) = match owner {
        Owner::Every => (String::new(), Vec::new()),
        Owner::Project(None) => (" AND items.project_id IS NULL".to_owned(), Vec::new()),
        Owner::Project(Some(project)) => (
            " AND items.project_id = ?1".to_owned(),
            vec![Sql::Text(project.into())],
        ),
    };
    let rows = all(
        connection,
        &format!("SELECT {ITEM_COLUMNS} FROM {ITEM_FROM} WHERE (items.archived_at IS NULL{term})"),
        &parameters,
    )?;
    let items = rows
        .into_iter()
        .map(|row| item(connection, row))
        .collect::<Read<Vec<_>>>()?;
    let archived: HashSet<String> = all(
        connection,
        "SELECT items.id FROM items INNER JOIN projects ON projects.id = items.project_id WHERE projects.archived_at IS NOT NULL",
        &[],
    )?
    .into_iter()
    .map(|mut row| text(take(&mut row, 0), "items.id"))
    .collect::<Read<_>>()?;
    Ok(items
        .into_iter()
        .filter(|item| !archived.contains(&item.id))
        .collect())
}

/// One live item as the archive sweep reads it (`archive/sweep.ts`): `listItems(db)`, every item
/// not archived whatever its project, in that read's order, with `finishedItemIds`' answer.
pub(crate) struct SweepItem {
    pub(crate) id: String,
    pub(crate) step_id: Option<String>,
    pub(crate) parent_id: Option<String>,
    pub(crate) finished: bool,
}

/// `listItems(db)` and `finishedItemIds(db, rows)`, and the steps a finished item may have
/// entered: every live terminal step, and each finished item's own (`sweepArchive`'s
/// `terminalStepIds`).
pub(crate) fn sweep_items(connection: &Connection) -> Read<(Vec<SweepItem>, Vec<String>)> {
    let rows = all(
        connection,
        &format!("SELECT {ITEM_COLUMNS} FROM {ITEM_FROM} WHERE items.archived_at IS NULL"),
        &[],
    )?;
    let items = rows
        .into_iter()
        .map(|row| item(connection, row))
        .collect::<Read<Vec<_>>>()?;
    let parents: HashMap<String, Option<String>> = all(
        connection,
        "SELECT id, parent_id FROM items WHERE archived_at IS NULL",
        &[],
    )?
    .into_iter()
    .map(|mut row| {
        Ok((
            text(take(&mut row, 0), "items.id")?,
            optional_text(take(&mut row, 1), "items.parent_id")?,
        ))
    })
    .collect::<Read<_>>()?;
    let states = live_steps(connection)?;
    let bound = steps_by_item_version(connection, &items)?;
    let mut terminal: Vec<String> = states
        .values()
        .filter(|step| step.is_terminal)
        .map(|step| step.id.clone())
        .collect();
    let mut swept = Vec::with_capacity(items.len());
    for item in items {
        let finished = match &item.step_id {
            None => false,
            Some(step_id) => match bound.get(&item.id) {
                Some(own) => own.is_terminal,
                None => states.get(step_id).is_some_and(|step| step.is_terminal),
            },
        };
        if finished && let Some(step_id) = &item.step_id {
            terminal.push(step_id.clone());
        }
        swept.push(SweepItem {
            parent_id: parents.get(&item.id).cloned().flatten(),
            id: item.id,
            step_id: item.step_id,
            finished,
        });
    }
    terminal.sort();
    terminal.dedup();
    Ok((swept, terminal))
}

/// What of a step these reads ask.
#[derive(Clone)]
pub(crate) struct Step {
    pub(crate) id: String,
    pub(crate) pipeline_id: String,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) agent_id: Option<String>,
    pub(crate) entry_action: Option<String>,
    pub(crate) workspace_id: Option<String>,
    /// `workspaceMode`: `isolated` unless the step reads only.
    pub(crate) workspace_mode: String,
    pub(crate) owner_group_id: Option<String>,
    pub(crate) is_terminal: bool,
    pub(crate) off_board: bool,
    /// `watchOf`: the keep-checking settings, or `None` for a step that runs once.
    pub(crate) watch: Option<Value>,
    pub(crate) position: f64,
    /// `StepResultsSchema.safeParse(results).data ?? []`: each `{ key, label, tone,
    /// requiresComment }`, defaults filled.
    pub(crate) results: Vec<Value>,
}

impl Step {
    fn is_user(&self) -> bool {
        self.kind == "user"
    }
}

pub(crate) const STEP_COLUMNS: &str = "id, type, owner_group_id, is_terminal, off_board, inputs, results, brief, pipeline_id, name, agent_id, entry_action, workspace_id, watch_every_minutes, watch_give_up_hours, watch_never_gives_up, workspace_mode, position";

/// A live row, as `toStep` reads it.
pub(crate) fn live_step(mut row: Vec<Sql>) -> Read<Step> {
    json_column(&row[5], "pipeline_steps.inputs")?;
    let results =
        step_results(&json_column(&row[6], "pipeline_steps.results")?).unwrap_or_default();
    json_column(&row[7], "pipeline_steps.brief")?;
    let position = number(&row[17], "pipeline_steps.position")?
        .as_f64()
        .unwrap_or_default();
    let watch = match (&row[13], &row[14]) {
        (Sql::Null, _) | (_, Sql::Null) => None,
        (every, give_up) => {
            let mut watch = serde_json::Map::new();
            watch.insert("everyMinutes".into(), stored_js(every));
            watch.insert("giveUpAfterHours".into(), stored_js(give_up));
            if js_bool(&row[15]) {
                watch.insert("neverGivesUp".into(), Value::Bool(true));
            }
            Some(Value::Object(watch))
        }
    };
    Ok(Step {
        id: text(take(&mut row, 0), "pipeline_steps.id")?,
        pipeline_id: text(take(&mut row, 8), "pipeline_steps.pipeline_id")?,
        name: text(take(&mut row, 9), "pipeline_steps.name")?,
        kind: text(take(&mut row, 1), "pipeline_steps.type")?,
        agent_id: optional_text(take(&mut row, 10), "pipeline_steps.agent_id")?,
        entry_action: optional_text(take(&mut row, 11), "pipeline_steps.entry_action")?,
        workspace_id: optional_text(take(&mut row, 12), "pipeline_steps.workspace_id")?,
        workspace_mode: match &row[16] {
            Sql::Text(mode) if mode == "read" => "read".into(),
            _ => "isolated".into(),
        },
        owner_group_id: optional_text(take(&mut row, 2), "pipeline_steps.owner_group_id")?,
        is_terminal: js_bool(&row[3]),
        off_board: js_bool(&row[4]),
        watch,
        position,
        results,
    })
}

/// `StepResultsSchema.safeParse(value).data`: every result `StepResultSchema` accepts, its
/// defaults filled and nothing else kept; `None` where any is out of shape.
pub(crate) fn step_results(value: &Value) -> Option<Vec<Value>> {
    value
        .as_array()?
        .iter()
        .map(|result| {
            let result = result.as_object()?;
            let key = result.get("key")?.as_str().filter(|key| !key.is_empty())?;
            let label = result
                .get("label")?
                .as_str()
                .filter(|label| !label.is_empty())?;
            let tone = match result.get("tone") {
                None => "info",
                Some(Value::String(tone))
                    if ["success", "warning", "info", "danger"].contains(&tone.as_str()) =>
                {
                    tone.as_str()
                }
                Some(_) => return None,
            };
            let requires_comment = match result.get("requiresComment") {
                None => false,
                Some(Value::Bool(flag)) => *flag,
                Some(_) => return None,
            };
            Some(json!({ "key": key, "label": label, "tone": tone, "requiresComment": requires_comment }))
        })
        .collect()
}

/// A stored value as better-sqlite3 hands it to JavaScript, then as JSON writes it.
pub(crate) fn stored_js(value: &Sql) -> Value {
    match value {
        Sql::Null => Value::Null,
        #[allow(clippy::cast_precision_loss)]
        Sql::Integer(integer) => js_number(*integer as f64),
        Sql::Real(real) => js_number(*real),
        Sql::Text(text) => Value::String(text.clone()),
        Sql::Blob(_) => Value::Null,
    }
}

/// `listPipelineSteps`, by id.
pub(crate) fn live_steps(connection: &Connection) -> Read<HashMap<String, Step>> {
    let mut steps = HashMap::new();
    for row in all(
        connection,
        &format!(
            "SELECT {STEP_COLUMNS} FROM pipeline_steps ORDER BY pipeline_id ASC, position ASC"
        ),
        &[],
    )? {
        let step = live_step(row)?;
        steps.insert(step.id.clone(), step);
    }
    Ok(steps)
}

/// `getStep`.
pub(crate) fn get_step(connection: &Connection, id: &str) -> Read<Option<Step>> {
    all(
        connection,
        &format!("SELECT {STEP_COLUMNS} FROM pipeline_steps WHERE id = ?1"),
        &[Sql::Text(id.into())],
    )?
    .into_iter()
    .next()
    .map(live_step)
    .transpose()
}

/// `boundGraphForItem`'s steps: the older version's document, where the item is on one and it
/// parses; `None` means "read the live rows".
fn bound_steps(connection: &Connection, item: &Item) -> Read<Option<Vec<Step>>> {
    Ok(bound_graph(connection, item)?.map(|(steps, _)| steps))
}

/// One route as `toRoute` reads it, as much as `resolveRoute` asks of it.
pub(crate) struct Route {
    from_step_id: String,
    result_key: String,
    target: String,
    position: f64,
}

/// `boundGraphForItem`: the older version's steps and routes, where the item is on one and its
/// document parses; `None` means "read the live rows".
fn bound_graph(connection: &Connection, item: &Item) -> Read<Option<(Vec<Step>, Vec<Route>)>> {
    let (Some(pipeline_id), Some(version_id)) = (&item.pipeline_id, &item.version_id) else {
        return Ok(None);
    };
    let current = all(
        connection,
        "SELECT current_version_id FROM pipelines WHERE id = ?1",
        &[Sql::Text(pipeline_id.clone())],
    )?
    .into_iter()
    .next();
    let Some(mut current) = current else {
        return Ok(None);
    };
    if optional_text(take(&mut current, 0), "pipelines.current_version_id")?.as_ref()
        == Some(version_id)
    {
        return Ok(None);
    }
    let version = all(
        connection,
        "SELECT steps, routes, entry_step_id, entry_rules FROM pipeline_versions WHERE id = ?1",
        &[Sql::Text(version_id.clone())],
    )?
    .into_iter()
    .next();
    let Some(version) = version else {
        return Ok(None);
    };
    let steps = json_column(&version[0], "pipeline_versions.steps")?;
    let routes = json_column(&version[1], "pipeline_versions.routes")?;
    let entry_rules = json_column(&version[3], "pipeline_versions.entry_rules")?;
    Ok(snapshot::graph(&steps, &routes, &version[2], &entry_rules))
}

/// `stepForItem`: the step as the item's own version has it, else the live row.
fn step_for_item(connection: &Connection, item: &Item) -> Read<Option<Step>> {
    let Some(step_id) = &item.step_id else {
        return Ok(None);
    };
    if let Some(steps) = bound_steps(connection, item)?
        && let Some(step) = steps.into_iter().find(|step| &step.id == step_id)
    {
        return Ok(Some(step));
    }
    get_step(connection, step_id)
}

/// `stepsByItemVersion`: the bound step of each item on an older version that has it. Each
/// version's graph is read once, by the first item on it, as there.
fn steps_by_item_version(connection: &Connection, items: &[Item]) -> Read<HashMap<String, Step>> {
    let mut by_version: HashMap<String, Option<Vec<Step>>> = HashMap::new();
    let mut resolved = HashMap::new();
    for item in items {
        let (Some(version_id), Some(step_id)) = (&item.version_id, &item.step_id) else {
            continue;
        };
        if !by_version.contains_key(version_id) {
            by_version.insert(version_id.clone(), bound_steps(connection, item)?);
        }
        if let Some(Some(steps)) = by_version.get(version_id)
            && let Some(step) = steps.iter().find(|step| &step.id == step_id)
        {
            resolved.insert(item.id.clone(), step.clone());
        }
    }
    Ok(resolved)
}

// ── The inbox ───────────────────────────────────────────────────────

/// One `openMentionsForHuman` row's comment, as `commentToDomain` reads it.
struct Comment {
    id: String,
    item_id: String,
    author_type: String,
    author_id: Option<String>,
    body: String,
    kind: String,
    options: Value,
    created_at: Sql,
}

/// Whose mentions: this machine's (`None`, per item), or one person's.
fn open_mentions(connection: &Connection, viewer: Option<&str>) -> Read<Vec<Comment>> {
    open_mentions_whose(connection, viewer.map_or(Whose::Machine, Whose::Person))
}

/// `whoseInbox(db, viewer)`'s three answers.
#[derive(Clone, Copy)]
enum Whose<'a> {
    /// `undefined`: this machine's, per item (EO-325).
    Machine,
    /// One person's.
    Person(&'a str),
    /// `"anybody"`: every open mention (`mentions:open`, W8 C2).
    Anybody,
}

/// `openMentionsForHuman(db, viewer)`.
fn open_mentions_whose(connection: &Connection, whose: Whose<'_>) -> Read<Vec<Comment>> {
    let viewer = match whose {
        Whose::Anybody => {
            return open_mentions_where(connection, "1 = 1".to_owned(), Vec::new());
        }
        Whose::Person(person) => Some(person),
        Whose::Machine => None,
    };
    let (whose, parameters) = match viewer {
        Some(person) => (
            "comment_mentions.target_id = ?1".to_owned(),
            vec![Sql::Text(person.into())],
        ),
        None => (
            "CASE WHEN items.project_id IS NULL OR projects.managed_at IS NOT NULL THEN comment_mentions.target_id = ?1 ELSE comment_mentions.target_id = ?2 END".to_owned(),
            vec![
                signed_in_person_id(connection)?.bound(),
                Sql::Text(LOCAL_PERSON_ID.into()),
            ],
        ),
    };
    open_mentions_where(connection, whose, parameters)
}

/// The open mentions of a human matching `whose`, newest first.
fn open_mentions_where(
    connection: &Connection,
    whose: String,
    parameters: Vec<Sql>,
) -> Read<Vec<Comment>> {
    let rows = all(
        connection,
        &format!(
            "SELECT comments.id, comments.item_id, comments.author_type, comments.author_id, comments.body, comments.kind, comments.options, comments.attachments, comments.created_at \
             FROM comment_mentions \
             INNER JOIN comments ON comments.id = comment_mentions.comment_id \
             LEFT JOIN jira_comment_links ON jira_comment_links.comment_id = comments.id \
             INNER JOIN items ON items.id = comments.item_id \
             LEFT JOIN projects ON projects.id = items.project_id \
             WHERE (comment_mentions.target_type = 'human' AND comment_mentions.status = 'open' AND {whose}) \
             ORDER BY comments.created_at DESC, comments.id DESC"
        ),
        &parameters,
    )?;
    rows.into_iter()
        .map(|mut row| {
            json_column(&row[7], "comments.attachments")?;
            Ok(Comment {
                id: text(take(&mut row, 0), "comments.id")?,
                item_id: text(take(&mut row, 1), "comments.item_id")?,
                author_type: text(take(&mut row, 2), "comments.author_type")?,
                author_id: optional_text(take(&mut row, 3), "comments.author_id")?,
                body: text(take(&mut row, 4), "comments.body")?,
                kind: text(take(&mut row, 5), "comments.kind")?,
                options: stored_options(&json_column(&row[6], "comments.options")?),
                created_at: take(&mut row, 8),
            })
        })
        .collect()
}

/// `parseStoredCommentOptions`: a list keeps the entries `CommentOptionSchema` accepts, as it
/// parses them; anything else is no options.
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

/// `agentIndex`: every agent's name, by id.
fn agent_names(connection: &Connection) -> Read<HashMap<String, String>> {
    let mut names = HashMap::new();
    for mut row in all(connection, "SELECT id, name, config FROM agents", &[])? {
        json_column(&row[2], "agents.config")?;
        names.insert(
            text(take(&mut row, 0), "agents.id")?,
            text(take(&mut row, 1), "agents.name")?,
        );
    }
    Ok(names)
}

/// `onTheRecord`: on no project, or on one handed to the organisation.
fn on_the_record(connection: &Connection, item_id: &str) -> Read<bool> {
    let row = all(
        connection,
        "SELECT items.project_id, projects.managed_at FROM items LEFT JOIN projects ON projects.id = items.project_id WHERE items.id = ?1",
        &[Sql::Text(item_id.into())],
    )?
    .into_iter()
    .next();
    Ok(match row {
        None => true,
        Some(row) => row[0] == Sql::Null || row[1] != Sql::Null,
    })
}

/// `viewerFor`: which of this machine's identities holds this item.
fn viewer_for(connection: &Connection, item_id: &str) -> Read<Who> {
    if !on_the_record(connection, item_id)? {
        return Ok(Who::Id(LOCAL_PERSON_ID.into()));
    }
    let signed_in = signed_in_person_id(connection)?;
    if !signed_in.is(LOCAL_PERSON_ID) {
        return Ok(signed_in);
    }
    let owner = all(
        connection,
        "SELECT jobs.owner_id FROM job_occurrences INNER JOIN jobs ON jobs.id = job_occurrences.job_id WHERE (job_occurrences.item_id = ?1 AND job_occurrences.status = 'fired')",
        &[Sql::Text(item_id.into())],
    )?
    .into_iter()
    .next();
    match owner {
        Some(mut row) => Ok(Who::Id(text(take(&mut row, 0), "jobs.owner_id")?)),
        None => Ok(Who::Id(LOCAL_PERSON_ID.into())),
    }
}

/// Whether the item has a run parked awaiting input, its runs read as `listRunsForItem` reads them.
fn blocking(connection: &Connection, item_id: &str) -> Read<bool> {
    let mut parked = false;
    for mut row in all(
        connection,
        "SELECT status, result, verification, checks, dispatched_in FROM runs WHERE item_id = ?1 ORDER BY id ASC",
        &[Sql::Text(item_id.into())],
    )? {
        for (index, what) in [
            (1, "runs.result"),
            (2, "runs.verification"),
            (3, "runs.checks"),
            (4, "runs.dispatched_in"),
        ] {
            json_column(&row[index], what)?;
        }
        parked |= text(take(&mut row, 0), "runs.status")? == "awaiting_input";
    }
    Ok(parked)
}

/// `authorName`, as the reader `reader` reads it.
fn author_name(
    comment: &Comment,
    agents: &HashMap<String, String>,
    people: &HashMap<String, Person>,
    reader: &Who,
) -> String {
    match comment.author_type.as_str() {
        "human" => match &comment.author_id {
            None => "you".into(),
            Some(author) if reader.is(author) => "you".into(),
            Some(author) => people
                .get(author)
                .map_or_else(|| "somebody else".into(), |person| person.name.clone()),
        },
        "engine" => "EO".into(),
        "module" => "a module".into(),
        _ => match &comment.author_id {
            // `(authorId && …) ?? "unknown agent"`: an empty id is falsy, and not nullish.
            Some(author) if author.is_empty() => String::new(),
            Some(author) => agents
                .get(author)
                .cloned()
                .unwrap_or_else(|| "unknown agent".into()),
            None => "unknown agent".into(),
        },
    }
}

/// `waitingOnFor`.
fn waiting_on(
    item: &Item,
    step: Option<&Step>,
    people: &HashMap<String, Person>,
    solo: bool,
    reader: &Who,
) -> Value {
    let user = step.is_some_and(Step::is_user);
    // `personOnStep`: only a person's step names the assignee.
    let person = match (&item.assignee_id, user) {
        (Some(assignee), true) => people.get(assignee),
        _ => None,
    };
    if let Some(person) = person
        && !reader.is(&person.id)
    {
        return json!({ "who": "person", "personId": person.id, "name": person.name });
    }
    let team = user && step.is_some_and(|step| step.owner_group_id.is_some());
    if person.is_none() && user && (!solo || team) {
        return json!({ "who": "unclaimed" });
    }
    json!({ "who": "you" })
}

const MESSAGE_COLUMNS: &str = "id, recipient_id, project_id, job_id, source, body, options, created_at, handled_at, handled_how, answer, handled_by, from_record";

/// `listOpenMessages`: newest first, each with its project.
fn open_messages(
    connection: &Connection,
    recipients: &[Who],
) -> Read<Vec<(Option<String>, Value)>> {
    if recipients.is_empty() {
        return Ok(Vec::new());
    }
    let parameters: Vec<Sql> = recipients.iter().map(Who::bound).collect();
    all(
        connection,
        &format!(
            "SELECT {MESSAGE_COLUMNS} FROM messages WHERE (recipient_id IN {} AND handled_at IS NULL) ORDER BY created_at DESC, id DESC",
            marks(1, recipients.len())
        ),
        &parameters,
    )?
    .into_iter()
    .map(message)
    .collect()
}

/// `listRecentlyHandledMessages(…, INBOX_HANDLED_MESSAGES_SHOWN, projectId)`: newest handled
/// first, those about the project and those about none — or, for no project, about none.
fn handled_messages(
    connection: &Connection,
    recipients: &[Who],
    project_id: Option<&str>,
) -> Read<Vec<Value>> {
    if recipients.is_empty() {
        return Ok(Vec::new());
    }
    let mut parameters: Vec<Sql> = recipients.iter().map(Who::bound).collect();
    let in_project = match project_id {
        None => " AND project_id IS NULL".to_owned(),
        Some(project) => {
            parameters.push(Sql::Text(project.into()));
            format!(
                " AND (project_id IS NULL OR project_id = ?{})",
                parameters.len()
            )
        }
    };
    parameters.push(Sql::Integer(INBOX_HANDLED_MESSAGES_SHOWN));
    all(
        connection,
        &format!(
            "SELECT {MESSAGE_COLUMNS} FROM messages WHERE (recipient_id IN {} AND handled_at IS NOT NULL{in_project}) ORDER BY handled_at DESC, id DESC LIMIT ?{}",
            marks(1, recipients.len()),
            parameters.len()
        ),
        &parameters,
    )?
    .into_iter()
    .map(|row| message(row).map(|(_, message)| message))
    .collect()
}

/// One message as `toDomain` reads it back, and its project.
fn message(mut row: Vec<Sql>) -> Read<(Option<String>, Value)> {
    let options = stored_options(&json_column(&row[6], "messages.options")?);
    let handled_by = json_column(&row[11], "messages.handled_by")?;
    let project = optional_text(take(&mut row, 2), "messages.project_id")?;
    let how = optional_text(take(&mut row, 9), "messages.handled_how")?
        .filter(|how| matches!(how.as_str(), "answered" | "dismissed" | "resolved"));
    let handled_by = match how.as_deref() {
        Some("answered" | "dismissed") => handled_by_of(&handled_by).unwrap_or_else(|| {
            if js_bool(&row[12]) {
                Value::Null
            } else {
                json!({ "kind": "person" })
            }
        }),
        _ => Value::Null,
    };
    let value = json!({
        "id": text(take(&mut row, 0), "messages.id")?,
        "recipientId": text(take(&mut row, 1), "messages.recipient_id")?,
        "projectId": project,
        "jobId": optional_text(take(&mut row, 3), "messages.job_id")?,
        "source": text(take(&mut row, 4), "messages.source")?,
        "body": text(take(&mut row, 5), "messages.body")?,
        "options": options,
        "createdAt": number(&row[7], "messages.created_at")?,
        "handledAt": nullable_number(&row[8], "messages.handled_at")?,
        "handledHow": how,
        "answer": optional_text(take(&mut row, 10), "messages.answer")?,
        "handledBy": handled_by,
    });
    Ok((project, value))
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

/// `inbox:list`: `boardProjectId`, `actingReader` and `messageRecipientsFor`, then `listInbox`.
fn inbox_list(connection: &Connection, payload: &InboxPayload) -> Read<Value> {
    let caller = acting_caller(connection, &payload.acting)?;
    let requested = match &payload.project_id {
        Some(project) => Some(project.clone()),
        None => active_project_id(connection)?,
    };
    let project_id = scoped_project_id(connection, &caller, requested)?;
    let reader = if caller.served {
        caller.person.as_ref().map(|person| person.id.clone())
    } else {
        None
    };
    let recipients = if caller.served {
        caller
            .person
            .iter()
            .map(|person| Who::Id(person.id.clone()))
            .collect()
    } else {
        viewer_ids(connection)?
    };
    list_inbox(
        connection,
        Owner::Project(project_id.as_deref()),
        reader.as_deref(),
        &recipients,
    )
}

/// `listInbox(db)`, unscoped, as the badge and the notifications read it (`notifications.ts`):
/// every item on a live project, every open message to this machine's people, and no handled
/// messages, which nothing unscoped reads.
pub(crate) fn unscoped_inbox(connection: &Connection) -> Read<Value> {
    let recipients = viewer_ids(connection)?;
    list_inbox(connection, Owner::Every, None, &recipients)
}

/// `listInbox`, for a project, for the items on none, or (`Owner::Every`) for every item.
fn list_inbox(
    connection: &Connection,
    owner: Owner<'_>,
    viewer: Option<&str>,
    recipients: &[Who],
) -> Read<Value> {
    let project_id = match owner {
        Owner::Project(project_id) => Some(project_id),
        Owner::Every => None,
    };
    let states = live_steps(connection)?;
    let in_scope: HashSet<String> = live_items(connection, owner)?
        .into_iter()
        .map(|item| item.id)
        .collect();

    // `openMentionRows`.
    let agents = agent_names(connection)?;
    let people_list = list_people(connection)?;
    let solo = people_list.len() <= 1;
    let people: HashMap<String, Person> = people_list
        .into_iter()
        .map(|person| (person.id.clone(), person))
        .collect();
    let mut rows = Vec::new();
    for comment in open_mentions(connection, viewer)? {
        let Some(item) = get_item(connection, &comment.item_id)? else {
            continue;
        };
        if item.held || item.trial || !in_scope.contains(&item.id) {
            continue;
        }
        let blocking = blocking(connection, &item.id)?;
        let reader = match viewer {
            Some(viewer) => Who::Id(viewer.into()),
            None => viewer_for(connection, &item.id)?,
        };
        let step = step_for_item(connection, &item)?;
        rows.push((
            item.id.clone(),
            blocking,
            item.preview,
            json!({
                "commentId": comment.id,
                "itemId": item.id,
                "itemKey": item.key,
                "itemTitle": item.title,
                "itemTypeLabel": item.type_label,
                "itemState": item.step_id,
                "authorName": author_name(&comment, &agents, &people, &reader),
                "body": comment.body,
                "kind": comment.kind,
                "options": comment.options,
                "createdAt": number(&comment.created_at, "comments.created_at")?,
                "blocking": blocking,
                "waitingOn": waiting_on(&item, step.as_ref(), &people, solo, &reader),
                "preview": item.preview,
            }),
        ));
    }

    let open: Vec<Value> = open_messages(connection, recipients)?
        .into_iter()
        .filter(|(project, _)| match project_id {
            Some(project_id) => project.is_none() || project.as_deref() == project_id,
            None => true,
        })
        .map(|(_, message)| message)
        .collect();
    let handled = match project_id {
        Some(project_id) => handled_messages(connection, recipients, project_id)?,
        None => Vec::new(),
    };

    // Everything is blocked when every item the engine could still move waits on an answer.
    let every = live_items(connection, Owner::Every)?;
    let bound = steps_by_item_version(connection, &every)?;
    let live_terminal: HashSet<&str> = states
        .values()
        .filter(|step| step.is_terminal)
        .map(|step| step.id.as_str())
        .collect();
    let finished = |item: &Item| match &item.step_id {
        None => false,
        Some(step_id) => match bound.get(&item.id) {
            Some(own) => own.is_terminal,
            None => live_terminal.contains(step_id.as_str()),
        },
    };
    let live: Vec<&Item> = every
        .iter()
        .filter(|item| {
            let Some(step_id) = &item.step_id else {
                return false;
            };
            if item.held || item.preview || item.trial || finished(item) {
                return false;
            }
            let step = bound.get(&item.id).or_else(|| states.get(step_id));
            !step.is_some_and(|step| step.off_board)
        })
        .collect();
    let real: Vec<&(String, bool, bool, Value)> =
        rows.iter().filter(|(_, _, preview, _)| !preview).collect();
    let blocked: HashSet<&str> = real
        .iter()
        .filter(|(_, blocking, _, _)| *blocking)
        .map(|(item_id, _, _, _)| item_id.as_str())
        .collect();
    let everything_blocked =
        !live.is_empty() && live.iter().all(|item| blocked.contains(item.id.as_str()));

    Ok(json!({
        "summary": {
            "openCount": real.len() + open.len(),
            "blockingCount": blocked.len(),
            "everythingBlocked": everything_blocked,
        },
        "items": rows.into_iter().map(|(_, _, _, row)| row).collect::<Vec<_>>(),
        "messages": open,
        "handledMessages": handled,
    }))
}

// ── Costs ───────────────────────────────────────────────────────────

/// `SIDE_CALL_SPEND_GROUPS`, in declared order, with the purposes each holds.
const SPEND_GROUPS: [(&str, &str, &[&str]); 2] = [
    (
        "memory_upkeep",
        "Memory upkeep",
        &[
            "memory_select",
            "memory_extract",
            "memory_consolidate",
            "learning_review",
        ],
    ),
    (
        "suggested_replies",
        "Suggested replies",
        &["prompt_suggestion"],
    ),
];

/// `spendGroupOf`: a purpose no group names counts as memory upkeep.
fn spend_group_of(purpose: &str) -> &'static str {
    SPEND_GROUPS
        .iter()
        .find(|(_, _, purposes)| purposes.contains(&purpose))
        .map_or("memory_upkeep", |(group, _, _)| group)
}

/// `centsOfMicrocents`.
fn cents_of_microcents(microcents: f64) -> f64 {
    js_round(microcents / MICROCENTS_PER_CENT)
}

/// A `sum(…)` as JavaScript reads it: `None` where there was nothing to sum.
fn sum(connection: &Connection, statement: &str, item_id: &str) -> Read<Option<f64>> {
    let total = all(connection, statement, &[Sql::Text(item_id.into())])?
        .into_iter()
        .next()
        .and_then(|row| row.into_iter().next())
        .unwrap_or(Sql::Null);
    match total {
        Sql::Null => Ok(None),
        other => stored_number(&other)
            .map(Some)
            .ok_or_else(|| "a sum is not a number".into()),
    }
}

/// `getItemCost`.
fn item_cost(connection: &Connection, item_id: &str) -> Read<Value> {
    let runs = sum(
        connection,
        "select sum(\"runs\".\"cost_cents\") as total from \"runs\" join \"items\" on \"items\".\"id\" = \"runs\".\"item_id\" where \"runs\".\"item_id\" = ?1 and \"items\".\"preview_at\" is null",
        item_id,
    )?;
    let side = sum(
        connection,
        "SELECT sum(side_calls.cost_microcents) FROM side_calls INNER JOIN items ON items.id = side_calls.item_id WHERE (side_calls.item_id = ?1 AND items.preview_at IS NULL)",
        item_id,
    )?;
    let cost = runs.unwrap_or(0.0) + cents_of_microcents(side.unwrap_or(0.0));
    let lines = spend_lines(
        connection,
        "SELECT side_calls.purpose, sum(side_calls.cost_microcents) FROM side_calls INNER JOIN items ON items.id = side_calls.item_id WHERE (side_calls.item_id = ?1 AND items.preview_at IS NULL) GROUP BY side_calls.purpose",
        &[Sql::Text(item_id.into())],
    )?;
    Ok(json!({ "itemId": item_id, "costCents": js_number(cost), "sideCalls": lines }))
}

/// `linesOf(rows)`: micro-cents by spend group, rounded once each group is summed, in the
/// groups' declared order, a group with nothing spent left out.
fn spend_lines(connection: &Connection, statement: &str, parameters: &[Sql]) -> Read<Vec<Value>> {
    let mut by_group: HashMap<&str, f64> = HashMap::new();
    for mut row in all(connection, statement, parameters)? {
        let group = spend_group_of(&text(take(&mut row, 0), "side_calls.purpose")?);
        let total = match &row[1] {
            Sql::Null => 0.0,
            other => stored_number(other).ok_or_else(|| "a sum is not a number".to_owned())?,
        };
        *by_group.entry(group).or_insert(0.0) += total;
    }
    Ok(SPEND_GROUPS
        .iter()
        .filter_map(|(group, label, _)| {
            let cents = cents_of_microcents(by_group.get(group).copied().unwrap_or(0.0));
            (cents > 0.0)
                .then(|| json!({ "group": group, "label": label, "costCents": js_number(cents) }))
        })
        .collect())
}

/// A `sum(…)` over `[start, end)`, as JavaScript reads it: `0` where there was nothing to sum.
fn sum_between(connection: &Connection, statement: &str, start: f64, end: f64) -> Read<f64> {
    let total = all(connection, statement, &[Sql::Real(start), Sql::Real(end)])?
        .into_iter()
        .next()
        .and_then(|row| row.into_iter().next())
        .unwrap_or(Sql::Null);
    match total {
        Sql::Null => Ok(0.0),
        other => stored_number(&other).ok_or_else(|| "a sum is not a number".into()),
    }
}

/// `getDailyCost` (`costHandlers.ts`) over `[start, end)`, the local day `date` names:
/// `sumCostCentsBetween`, `sideCallLinesBetween` and `trialCostCentsBetween` (W8 C2).
pub(crate) fn daily_cost(connection: &Connection, date: &str, start: f64, end: f64) -> Read<Value> {
    let runs = sum_between(
        connection,
        "select sum(\"runs\".\"cost_cents\") as total from \"runs\" join \"items\" on \"items\".\"id\" = \"runs\".\"item_id\" where \"items\".\"preview_at\" is null and \"runs\".\"started_at\" >= ?1 and \"runs\".\"started_at\" < ?2",
        start,
        end,
    )?;
    let side = sum_between(
        connection,
        "SELECT sum(side_calls.cost_microcents) FROM side_calls LEFT JOIN items ON items.id = side_calls.item_id WHERE ((side_calls.item_id IS NULL OR items.preview_at IS NULL) AND side_calls.started_at >= ?1 AND side_calls.started_at < ?2)",
        start,
        end,
    )?;
    let lines = spend_lines(
        connection,
        "SELECT side_calls.purpose, sum(side_calls.cost_microcents) FROM side_calls LEFT JOIN items ON items.id = side_calls.item_id WHERE ((side_calls.item_id IS NULL OR items.preview_at IS NULL) AND side_calls.started_at >= ?1 AND side_calls.started_at < ?2) GROUP BY side_calls.purpose",
        &[Sql::Real(start), Sql::Real(end)],
    )?;
    let trial_runs = sum_between(
        connection,
        "select sum(\"runs\".\"cost_cents\") as total from \"runs\" join \"items\" on \"items\".\"id\" = \"runs\".\"item_id\" where \"items\".\"trial_at\" is not null and \"items\".\"preview_at\" is null and \"runs\".\"started_at\" >= ?1 and \"runs\".\"started_at\" < ?2",
        start,
        end,
    )?;
    let trial_side = sum_between(
        connection,
        "SELECT sum(side_calls.cost_microcents) FROM side_calls INNER JOIN items ON items.id = side_calls.item_id WHERE (items.trial_at IS NOT NULL AND items.preview_at IS NULL AND side_calls.started_at >= ?1 AND side_calls.started_at < ?2)",
        start,
        end,
    )?;
    Ok(json!({
        "date": date,
        "costCents": js_number(runs + cents_of_microcents(side)),
        "sideCalls": lines,
        "trialCostCents": js_number(trial_runs + cents_of_microcents(trial_side)),
    }))
}

// ── Where no backend is spawned (rust/W8.md LF-1) ─────────────────

/// The board and the item page where no Node backend is spawned (`routes.rs`, rust/W8.md L1),
/// answered whole: what [`register`] hands back is the core's own here (rust/W8.md LF-1) — the
/// job that filed a card (`originIndex`, `originOfItem`), the watch on a step that keeps checking
/// (`currentWatchViews`, `itemWatchView`, whose `checking` is the core's own supervisor's,
/// [`ChecksInFlight::running`]), the overlap hold of an item that declares `touches`
/// (`touchesHoldsOf` over `installedCapacityKeyOf`, the core's [`touches_holds_of`]) and a Jira
/// binding with transition fields. Read over `writer`'s connection where the core's own ports read
/// (`core::repo`). Only a binding `JiraBindingConfigSchema` refuses, where the TypeScript throws,
/// is still handed back, to be refused by name.
///
/// [`ChecksInFlight::running`]: crate::core::supervisor::watches::ChecksInFlight::running
/// [`touches_holds_of`]: crate::core::supervisor::build_tick_input::touches_holds_of
pub fn register_without_backend(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let reads = CoreReads(writer);
    let (board, archive, page, sections) = (
        (Arc::clone(&store), reads.clone()),
        (Arc::clone(&store), reads.clone()),
        (Arc::clone(&store), reads.clone()),
        (store, reads),
    );
    router
        .with_partial("items:get", move |request: &Request| {
            page.1.during(|| detail_answer(&page.0, request, false))
        })
        .with_partial("items:getSections", move |request: &Request| {
            sections
                .1
                .during(|| detail_answer(&sections.0, request, true))
        })
        .with_partial("items:list", move |request: &Request| {
            board.1.during(|| board_answer(&board.0, request, false))
        })
        .with_partial("items:listArchived", move |request: &Request| {
            archive.1.during(|| board_answer(&archive.0, request, true))
        })
}

/// The writer the core's own ports read through, for the length of one answer.
#[derive(Clone)]
pub struct CoreReads(Arc<Writer>);

thread_local! {
    static CORE_READS: std::cell::RefCell<Option<Arc<Writer>>> = const { std::cell::RefCell::new(None) };
}

impl CoreReads {
    /// `work` with the core's reads in reach, and out of reach again after it, however it ends.
    fn during<T>(&self, work: impl FnOnce() -> T) -> T {
        struct Restore(Option<Arc<Writer>>);
        impl Drop for Restore {
            fn drop(&mut self) {
                let before = self.0.take();
                CORE_READS.with(|held| *held.borrow_mut() = before);
            }
        }
        let before = CORE_READS.with(|held| held.borrow_mut().replace(Arc::clone(&self.0)));
        let _restore = Restore(before);
        work()
    }

    /// The writer, where an answer is being made with the core's reads in reach.
    fn current() -> Option<Arc<Writer>> {
        CORE_READS.with(|held| held.borrow().clone())
    }
}

/// What `core::repo` does not answer, asked by a port these reads call: never, as the core's own
/// supervisor asks the same names of the same rows; a throw naming it if it ever is.
struct Unanswered;

impl crate::core::unported::Unported for Unanswered {
    fn call(&self, function: &str, _: Vec<Value>) -> crate::core::store::Outcome<Value> {
        Err(crate::core::store::Thrown(format!(
            "{function} is not answered where the board is read"
        )))
    }
}

/// What a board's cards carry beyond the rows, read as the core's own supervisor reads it.
#[derive(Default)]
struct Beyond {
    origins: HashMap<String, Value>,
    watches: HashMap<String, Value>,
    holds: HashMap<String, Value>,
}

/// The core's store over `writer`, for a port that reads through one.
fn core_store(writer: &Arc<Writer>) -> crate::core::store::Store {
    crate::core::store::Store::new(
        Arc::clone(writer),
        std::rc::Rc::new(crate::core::store::Recorder::default()),
    )
}

/// `installedCapacityKeyOf(db)(item)`, for an item as `getItem` reads it.
fn capacity_of(connection: &Connection, item: &Value) -> Read<Value> {
    let text = |key: &str| item.get(key).and_then(Value::as_str);
    let step = crate::core::repo::versions::step_for_item(connection, item)
        .map_err(|error| error.to_string())?;
    let subject = super::registry::Subject {
        id: text("id").unwrap_or_default(),
        type_id: text("typeId").unwrap_or_default(),
        spec: item.get("spec").filter(|spec| !spec.is_null()),
        container: item.get("container") == Some(&Value::Bool(true)),
        preview: item.get("previewAt").is_some_and(|at| !at.is_null()),
        workspace_id: text("workspaceId"),
        project_id: text("projectId"),
    };
    let at = step.as_ref().map(|step| super::registry::SubjectStep {
        entry_action: step.get("entryAction").and_then(Value::as_str),
        workspace_id: step.get("workspaceId").and_then(Value::as_str),
        off_board: step.get("offBoard") == Some(&Value::Bool(true)),
    });
    Ok(
        super::registry::capacity_key_of(connection, &subject, at.as_ref())?
            .map_or(Value::Null, Value::String),
    )
}

/// `originIndex`, `currentWatchViews` and `touchesHoldsOf` over the listed cards, by item id.
fn beyond_the_rows(writer: &Arc<Writer>, connection: &Connection, ids: &[String]) -> Read<Beyond> {
    use crate::core::supervisor::{asked::JsMap, build_tick_input, watches};
    let origins = super::jobs::origin_index(connection, ids)?;
    let store = core_store(writer);
    let unported = crate::core::repo::StoreUnported::new(&store, &Unanswered);
    let deps = crate::core::unported::Deps::new(&store, &unported);
    let thrown = |crate::core::store::Thrown(said)| said;
    let items: Vec<Value> = store
        .read(|connection| {
            let mut items = Vec::with_capacity(ids.len());
            for id in ids {
                if let Some(item) = crate::core::store::items::get_item(connection, id)? {
                    items.push(item);
                }
            }
            Ok(items)
        })
        .map_err(thrown)?;
    let step_of = |item: &Value| -> crate::core::store::Outcome<Option<Value>> {
        store.read(|connection| crate::core::repo::versions::step_for_item(connection, item))
    };
    let views =
        watches::current_watch_views(deps, &watches::ChecksInFlight::running(), &items, &step_of)
            .map_err(thrown)?;
    let capacity = |item: &Value| -> crate::core::store::Outcome<Value> {
        writer
            .read(|connection| Ok(capacity_of(connection, item)))
            .and_then(|read| read)
            .map_err(crate::core::store::Thrown)
    };
    let holds =
        build_tick_input::touches_holds_of(deps, &items, Some(&capacity)).map_err(thrown)?;
    let by_id = |map: &JsMap| -> HashMap<String, Value> {
        map.iter()
            .filter_map(|(key, value)| Some((key.as_str()?.to_owned(), value.clone())))
            .collect()
    };
    Ok(Beyond {
        origins,
        watches: by_id(&JsMap::of(&views)),
        holds: by_id(&holds),
    })
}

// ── The board: items:list and items:listArchived ───────────────────

/// What a board read answers when part of its answer is something this does not hold: the
/// request is handed back to the backend, unchanged (`Router::with_partial`).
const HAND_BACK: &str = "hand back to the backend";

/// `items:list` and `items:listArchived`, payloads checked. `None` hands the request back.
fn board_answer(store: &Store, request: &Request, archived: bool) -> Option<Answer> {
    let payload = match list_payload(request.payload.as_ref(), archived) {
        Err(issues) => {
            return Some(super::ready(super::refused(&request.channel, issues)));
        }
        Ok(payload) => payload,
    };
    match store.read(|connection| Ok(list_board(connection, &payload, archived))) {
        Ok(Err(error)) if error == HAND_BACK => None,
        Ok(Ok(items)) => Some(super::ready(super::ok(json!({ "items": items })))),
        Ok(Err(error)) | Err(error) => {
            eprintln!("[eo-shell] {} could not be read: {error}", request.channel);
            Some(super::ready(
                json!({ "ok": false, "error": { "message": "Internal error" } }),
            ))
        }
    }
}

/// `ItemRowFilters`: what a list is narrowed by, each a term of the statement that reads it.
#[derive(Default, Clone)]
struct Filters {
    step_id: Option<String>,
    step_name: Option<String>,
    pipeline_id: Option<String>,
    kind: Option<String>,
    parent_key: Option<String>,
    keys: Option<Vec<String>>,
    text: Option<String>,
    created_since: Option<f64>,
    updated_since: Option<f64>,
    at_terminal_step: Option<bool>,
    /// Internal: the stories under the containers a narrowed list kept.
    parent_ids: Option<Vec<String>>,
}

impl Filters {
    /// `isNarrowed`: any filter the caller named.
    fn narrowed(&self) -> bool {
        self.step_id.is_some()
            || self.step_name.is_some()
            || self.pipeline_id.is_some()
            || self.kind.is_some()
            || self.parent_key.is_some()
            || self.keys.is_some()
            || self.text.is_some()
            || self.created_since.is_some()
            || self.updated_since.is_some()
            || self.at_terminal_step.is_some()
    }
}

struct ListPayload {
    project_id: Option<String>,
    acting: Acting,
    filters: Filters,
}

/// `z.string().min(1).optional()`, as zod words its refusals (`runs.rs` holds the same).
fn non_empty_string(value: &Value, issues: &mut Vec<String>) -> Option<String> {
    match value {
        Value::String(text) if text.is_empty() => {
            issues.push("Too small: expected string to have >=1 characters".into());
            None
        }
        Value::String(text) => Some(text.clone()),
        other => {
            issues.push(expected_string(Some(other)));
            // zod's length check runs after a refusal of the type all the same, on anything
            // with a `length`.
            match other {
                Value::Array(values) if values.is_empty() => {
                    issues.push("Too small: expected array to have >=1 items".into());
                }
                Value::Object(fields)
                    if fields.get("length").is_some_and(|length| {
                        super::js::to_number(length)
                            .partial_cmp(&1.0)
                            .is_none_or(std::cmp::Ordering::is_lt)
                    }) =>
                {
                    issues.push("Too small: expected unknown to be >=1".into());
                }
                _ => {}
            }
            None
        }
    }
}

/// `z.number().int().nonnegative().optional()`.
fn non_negative_int(value: &Value, issues: &mut Vec<String>) -> Option<f64> {
    let Value::Number(number) = value else {
        issues.push(format!(
            "Invalid input: expected number, received {}",
            received(Some(value))
        ));
        return None;
    };
    let Some(x) = number
        .as_f64()
        .filter(|x| x.is_finite() && x.fract() == 0.0)
    else {
        issues.push("Invalid input: expected int, received number".into());
        return None;
    };
    let before = issues.len();
    if x > 9_007_199_254_740_991.0 {
        issues.push("Too big: expected int to be <=9007199254740991".into());
    }
    if x < -9_007_199_254_740_991.0 {
        issues.push("Too small: expected int to be >=-9007199254740991".into());
    }
    if x < 0.0 {
        issues.push("Too small: expected number to be >=0".into());
    }
    (issues.len() == before).then_some(x)
}

/// `z.array(z.string().min(1)).min(1).max(1000).optional()`, for the shapes whose refusal is
/// one sentence: not a list, an empty list, or entries refused one by one.
fn keys_filter(value: &Value, issues: &mut Vec<String>) -> Option<Vec<String>> {
    let Value::Array(entries) = value else {
        issues.push(format!(
            "Invalid input: expected array, received {}",
            received(Some(value))
        ));
        return None;
    };
    let before = issues.len();
    let keys: Vec<String> = entries
        .iter()
        .filter_map(|entry| non_empty_string(entry, issues))
        .collect();
    if entries.is_empty() {
        issues.push("Too small: expected array to have >=1 items".into());
    }
    if entries.len() > 1000 {
        issues.push("Too big: expected array to have <=1000 items".into());
    }
    (issues.len() == before).then_some(keys)
}

/// `z.object({ projectId, ...filters, ...ACTING_DEVICE }).default({})`, issues in the shape's
/// order. `items:listArchived` takes no `atTerminalStep`, which its object drops unread.
fn list_payload(payload: Option<&Value>, archived: bool) -> Result<ListPayload, Vec<String>> {
    let fields = match payload {
        None => {
            return Ok(ListPayload {
                project_id: None,
                acting: Acting::Absent,
                filters: Filters::default(),
            });
        }
        Some(Value::Object(fields)) => fields,
        other => return Err(expected_object(other)),
    };
    let mut issues = Vec::new();
    let project_id = match fields.get("projectId") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(expected_string(other));
            None
        }
    };
    let mut filters = Filters::default();
    let text_field = |key: &str, issues: &mut Vec<String>| {
        fields
            .get(key)
            .and_then(|value| non_empty_string(value, issues))
    };
    filters.step_id = text_field("stepId", &mut issues);
    filters.step_name = text_field("stepName", &mut issues);
    filters.pipeline_id = text_field("pipelineId", &mut issues);
    filters.kind = text_field("type", &mut issues);
    filters.parent_key = text_field("parentKey", &mut issues);
    filters.keys = fields
        .get("keys")
        .and_then(|value| keys_filter(value, &mut issues));
    filters.text = text_field("text", &mut issues);
    filters.created_since = fields
        .get("createdSince")
        .and_then(|value| non_negative_int(value, &mut issues));
    filters.updated_since = fields
        .get("updatedSince")
        .and_then(|value| non_negative_int(value, &mut issues));
    if !archived {
        filters.at_terminal_step = match fields.get("atTerminalStep") {
            None => None,
            Some(Value::Bool(flag)) => Some(*flag),
            other => {
                issues.push(format!(
                    "Invalid input: expected boolean, received {}",
                    received(other)
                ));
                None
            }
        };
    }
    let acting = match fields.get("actingDeviceId") {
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
            issues.push(expected_string(other));
            Acting::Absent
        }
    };
    if issues.is_empty() {
        Ok(ListPayload {
            project_id,
            acting,
            filters,
        })
    } else {
        Err(issues)
    }
}

/// An item as `toDomain` (`db/repos/itemsRepo.ts`) reads it, joined to its type, with its
/// extensions.
#[derive(Clone)]
struct Card {
    id: String,
    key: String,
    type_id: String,
    kind: String,
    type_label: String,
    container: bool,
    parent_id: Option<String>,
    workspace_id: Option<String>,
    project_id: Option<String>,
    title: String,
    spec: Value,
    pipeline_id: Option<String>,
    step_id: Option<String>,
    version_id: Option<String>,
    priority: Value,
    held_at: Value,
    preview: bool,
    trial: bool,
    assignee_id: Option<String>,
    created_at: Value,
    updated_at: Value,
    body: Option<String>,
    archived_at: Value,
    extensions: HashMap<String, Value>,
}

impl Card {
    /// `Item` as the readers of `items.rs`'s inbox take it.
    fn as_item(&self) -> Item {
        Item {
            id: self.id.clone(),
            key: self.key.clone(),
            title: self.title.clone(),
            type_label: self.type_label.clone(),
            step_id: self.step_id.clone(),
            held: !self.held_at.is_null(),
            trial: self.trial,
            preview: self.preview,
            pipeline_id: self.pipeline_id.clone(),
            version_id: self.version_id.clone(),
            assignee_id: self.assignee_id.clone(),
        }
    }

    fn subject(&self) -> super::registry::Subject<'_> {
        super::registry::Subject {
            id: &self.id,
            type_id: &self.type_id,
            spec: (!self.spec.is_null()).then_some(&self.spec),
            container: self.container,
            preview: self.preview,
            workspace_id: self.workspace_id.as_deref(),
            project_id: self.project_id.as_deref(),
        }
    }
}

const CARD_COLUMNS: &str = "items.id, items.key, items.type_id, item_types.slug, item_types.label, item_types.container, items.parent_id, items.workspace_id, items.project_id, items.title, items.spec, items.pipeline_id, items.step_id, items.pipeline_version_id, items.priority, items.held_at, items.preview_at, items.trial_at, items.assignee_id, items.created_at, items.updated_at, items.body, items.archived_at";

/// `selectItems(db).where(…)`, hydrated: every row's extensions, each `JSON.parse`d.
fn cards(connection: &Connection, terms: &str, parameters: &[Sql], order: &str) -> Read<Vec<Card>> {
    let rows = all(
        connection,
        &format!("SELECT {CARD_COLUMNS} FROM {ITEM_FROM}{terms}{order}"),
        parameters,
    )?;
    let mut cards = Vec::with_capacity(rows.len());
    for mut row in rows {
        let spec = json_column(&row[10], "items.spec")?;
        let id = text(take(&mut row, 0), "items.id")?;
        let mut extensions = HashMap::new();
        for mut extension in all(
            connection,
            "SELECT extension, data FROM item_extensions WHERE item_id = ?1",
            &[Sql::Text(id.clone())],
        )? {
            let data = json_column(&extension[1], "item_extensions.data")?;
            extensions.insert(
                text(take(&mut extension, 0), "item_extensions.extension")?,
                data,
            );
        }
        cards.push(Card {
            id,
            key: text(take(&mut row, 1), "items.key")?,
            type_id: text(take(&mut row, 2), "items.type_id")?,
            kind: text(take(&mut row, 3), "item_types.slug")?,
            type_label: text(take(&mut row, 4), "item_types.label")?,
            container: js_bool(&row[5]),
            parent_id: optional_text(take(&mut row, 6), "items.parent_id")?,
            workspace_id: optional_text(take(&mut row, 7), "items.workspace_id")?,
            project_id: optional_text(take(&mut row, 8), "items.project_id")?,
            title: text(take(&mut row, 9), "items.title")?,
            spec,
            pipeline_id: optional_text(take(&mut row, 11), "items.pipeline_id")?,
            step_id: optional_text(take(&mut row, 12), "items.step_id")?,
            version_id: optional_text(take(&mut row, 13), "items.pipeline_version_id")?,
            priority: number(&row[14], "items.priority")?,
            held_at: nullable_number(&row[15], "items.held_at")?,
            preview: row[16] != Sql::Null,
            trial: row[17] != Sql::Null,
            assignee_id: optional_text(take(&mut row, 18), "items.assignee_id")?,
            created_at: number(&row[19], "items.created_at")?,
            updated_at: number(&row[20], "items.updated_at")?,
            body: optional_text(take(&mut row, 21), "items.body")?,
            archived_at: nullable_number(&row[22], "items.archived_at")?,
            extensions,
        });
    }
    Ok(cards)
}

/// `boundStepFieldSql(field)`: the step's field as the item's own version has it, else the live
/// row's, else the step id (a name) or `0`.
fn bound_step_field(field: &str) -> String {
    let (path, live, fallback) = if field == "name" {
        (
            "'$.name'",
            "\"live_step\".\"name\"",
            "\"items\".\"step_id\"",
        )
    } else {
        ("'$.isTerminal'", "\"live_step\".\"is_terminal\"", "0")
    };
    format!(
        "coalesce((select json_extract(\"bound_step\".\"value\", {path}) \
         from \"pipeline_versions\" as \"bound_version\" \
         inner join \"pipelines\" as \"bound_pipeline\" on \"bound_pipeline\".\"id\" = \"items\".\"pipeline_id\" \
         inner join json_each(\"bound_version\".\"steps\") as \"bound_step\" \
         where \"bound_version\".\"id\" = \"items\".\"pipeline_version_id\" \
           and \"bound_pipeline\".\"current_version_id\" is not \"bound_version\".\"id\" \
           and json_extract(\"bound_step\".\"value\", '$.id') = \"items\".\"step_id\" \
         limit 1), (select {live} from \"pipeline_steps\" as \"live_step\" where \"live_step\".\"id\" = \"items\".\"step_id\"), {fallback})"
    )
}

/// `itemRowTerms(filters)`, after the terms `first` gives, as one `where (… and …)`.
fn row_terms(first: Vec<(String, Vec<Sql>)>, filters: &Filters) -> (String, Vec<Sql>) {
    let mut terms: Vec<(String, Vec<Sql>)> = first;
    let one = |term: &str, value: Sql| (term.to_owned(), vec![value]);
    if let Some(step) = &filters.step_id {
        terms.push(one("items.step_id = ?", Sql::Text(step.clone())));
    }
    if let Some(name) = &filters.step_name {
        terms.push(one(
            &format!(
                "(items.step_id is not null and eo_fold_case({}) = ?)",
                bound_step_field("name")
            ),
            Sql::Text(super::store::fold_case(name)),
        ));
    }
    match filters.at_terminal_step {
        Some(true) => terms.push((
            format!(
                "(items.step_id is not null and {} = 1)",
                bound_step_field("isTerminal")
            ),
            Vec::new(),
        )),
        Some(false) => terms.push((
            format!(
                "(items.step_id is null or {} <> 1)",
                bound_step_field("isTerminal")
            ),
            Vec::new(),
        )),
        None => {}
    }
    if let Some(pipeline) = &filters.pipeline_id {
        terms.push(one("items.pipeline_id = ?", Sql::Text(pipeline.clone())));
    }
    if let Some(kind) = &filters.kind {
        terms.push(one("item_types.slug = ?", Sql::Text(kind.clone())));
    }
    if let Some(parent) = &filters.parent_key {
        terms.push(one(
            "items.parent_id in (select \"parent\".\"id\" from \"items\" as \"parent\" where \"parent\".\"key\" = ?)",
            Sql::Text(parent.clone()),
        ));
    }
    for (column, list) in [
        ("items.parent_id", &filters.parent_ids),
        ("items.key", &filters.keys),
    ] {
        if let Some(list) = list {
            if list.is_empty() {
                terms.push(("0".into(), Vec::new()));
            } else {
                let marks = vec!["?"; list.len()].join(", ");
                terms.push((
                    format!("{column} in ({marks})"),
                    list.iter().map(|value| Sql::Text(value.clone())).collect(),
                ));
            }
        }
    }
    if let Some(text) = &filters.text {
        terms.push(one(
            "instr(eo_fold_case(items.title), ?) > 0",
            Sql::Text(super::store::fold_case(text)),
        ));
    }
    if let Some(since) = filters.created_since {
        terms.push(one("items.created_at >= ?", Sql::Real(since)));
    }
    if let Some(since) = filters.updated_since {
        terms.push(one("items.updated_at >= ?", Sql::Real(since)));
    }
    let mut parameters = Vec::new();
    let mut sql_terms = Vec::new();
    for (term, values) in terms {
        sql_terms.push(term);
        parameters.extend(values);
    }
    // Numbered marks, in order, as better-sqlite3 binds drizzle's `?`s.
    let mut numbered = String::new();
    let mut next = 0;
    for character in sql_terms.join(" and ").chars() {
        if character == '?' {
            next += 1;
            numbered.push_str(&format!("?{next}"));
        } else {
            numbered.push(character);
        }
    }
    (format!(" WHERE ({numbered})"), parameters)
}

/// A number filter bound as better-sqlite3 binds a JavaScript number: an integer where it is one.
fn bound_number(value: f64) -> Sql {
    if value.fract() == 0.0 && value.abs() < 9.2e18 {
        #[allow(clippy::cast_possible_truncation)]
        Sql::Integer(value as i64)
    } else {
        Sql::Real(value)
    }
}

/// `listItemsForProject(db, projectId, filters)`.
fn items_for_project(
    connection: &Connection,
    project: Option<&str>,
    filters: &Filters,
) -> Read<Vec<Card>> {
    let owner = match project {
        None => ("items.project_id is null".to_owned(), Vec::new()),
        Some(project) => (
            "items.project_id = ?".to_owned(),
            vec![Sql::Text(project.into())],
        ),
    };
    let (terms, parameters) = row_terms(
        vec![("items.archived_at is null".into(), Vec::new()), owner],
        filters,
    );
    cards(connection, &terms, &bind_numbers(parameters), "")
}

/// `listArchivedItems(db, projectId, filters)`: newest put away first, never a preview or a
/// trial's.
fn archived_items(
    connection: &Connection,
    project: Option<&str>,
    filters: &Filters,
) -> Read<Vec<Card>> {
    let owner = match project {
        None => ("items.project_id is null".to_owned(), Vec::new()),
        Some(project) => (
            "items.project_id = ?".to_owned(),
            vec![Sql::Text(project.into())],
        ),
    };
    let (terms, parameters) = row_terms(
        vec![
            (
                "(items.archived_at is not null and items.preview_at is null and items.trial_at is null)".into(),
                Vec::new(),
            ),
            owner,
        ],
        filters,
    );
    cards(
        connection,
        &terms,
        &bind_numbers(parameters),
        " ORDER BY items.archived_at DESC",
    )
}

fn bind_numbers(parameters: Vec<Sql>) -> Vec<Sql> {
    parameters
        .into_iter()
        .map(|value| match value {
            Sql::Real(number) => bound_number(number),
            other => other,
        })
        .collect()
}

/// `itemsOnArchivedProjects`.
fn on_archived_projects(connection: &Connection) -> Read<HashSet<String>> {
    all(
        connection,
        "SELECT items.id FROM items INNER JOIN projects ON projects.id = items.project_id WHERE projects.archived_at IS NOT NULL",
        &[],
    )?
    .into_iter()
    .map(|mut row| text(take(&mut row, 0), "items.id"))
    .collect()
}

/// `withoutArchivedProjects`, and for the board (`onTheBoard`) no trial item either.
fn shown(connection: &Connection, cards: Vec<Card>, board: bool) -> Read<Vec<Card>> {
    let archived = on_archived_projects(connection)?;
    Ok(cards
        .into_iter()
        .filter(|card| !archived.contains(&card.id) && !(board && card.trial))
        .collect())
}

/// `listItemSummaries` and `listArchivedSummaries`, through `boardProjectId`.
fn list_board(connection: &Connection, payload: &ListPayload, archived: bool) -> Read<Vec<Value>> {
    let caller = acting_caller(connection, &payload.acting)?;
    let requested = match &payload.project_id {
        Some(project) => Some(project.clone()),
        None => active_project_id(connection)?,
    };
    let project = scoped_project_id(connection, &caller, requested)?;
    let project = project.as_deref();
    let read = |filters: &Filters| -> Read<Vec<Card>> {
        let rows = if archived {
            archived_items(connection, project, filters)?
        } else {
            items_for_project(connection, project, filters)?
        };
        shown(connection, rows, !archived)
    };
    let filters = &payload.filters;
    if !filters.narrowed() {
        let rows = read(&Filters::default())?;
        return summarise(connection, &rows, None);
    }
    let rows = read(filters)?;
    // `containerStories`: the stories a narrowed list's containers count their progress over.
    let containers: Vec<String> = rows
        .iter()
        .filter(|card| card.step_id.is_none())
        .map(|card| card.id.clone())
        .collect();
    let stories = if containers.is_empty() {
        None
    } else {
        Some(read(&Filters {
            parent_ids: Some(containers),
            ..Filters::default()
        })?)
    };
    summarise(connection, &rows, stories.as_deref())
}

/// One `item_deps` row as `toDomain` reads it: an unknown wait is `finished`, and a step only
/// on a `reached` edge.
struct Edge {
    item_id: String,
    depends_on_id: String,
    wait: String,
    wait_step_id: Option<String>,
}

/// `listAllDependencies`.
fn all_edges(connection: &Connection) -> Read<Vec<Edge>> {
    all(
        connection,
        "SELECT item_id, depends_on_id, wait, wait_step_id FROM item_deps",
        &[],
    )?
    .into_iter()
    .map(|mut row| {
        let wait = match text(take(&mut row, 2), "item_deps.wait")?.as_str() {
            wait @ ("finished" | "reached" | "none") => wait.to_owned(),
            _ => "finished".to_owned(),
        };
        Ok(Edge {
            item_id: text(take(&mut row, 0), "item_deps.item_id")?,
            depends_on_id: text(take(&mut row, 1), "item_deps.depends_on_id")?,
            wait_step_id: if wait == "reached" {
                optional_text(take(&mut row, 3), "item_deps.wait_step_id")?
            } else {
                None
            },
            wait,
        })
    })
    .collect()
}

/// `finishedItemIds(db, rows)`: standing on a terminal step of its own version.
fn finished_ids(
    connection: &Connection,
    cards: &[&Card],
    live: &HashMap<String, Step>,
) -> Read<HashSet<String>> {
    let items: Vec<Item> = cards.iter().map(|card| card.as_item()).collect();
    let bound = steps_by_item_version(connection, &items)?;
    let mut finished = HashSet::new();
    for card in cards {
        let Some(step_id) = &card.step_id else {
            continue;
        };
        let terminal = match bound.get(&card.id) {
            Some(own) => own.is_terminal,
            None => live.get(step_id).is_some_and(|step| step.is_terminal),
        };
        if terminal {
            finished.insert(card.id.clone());
        }
    }
    Ok(finished)
}

/// `featureProgress(db, featureId, stories)`.
fn feature_progress(
    connection: &Connection,
    feature: &str,
    stories: &[Card],
    live: &HashMap<String, Step>,
) -> Read<(usize, usize)> {
    let children: Vec<&Card> = stories
        .iter()
        .filter(|story| story.parent_id.as_deref() == Some(feature))
        .collect();
    let finished = finished_ids(connection, &children, live)?;
    Ok((
        children
            .iter()
            .filter(|story| finished.contains(&story.id))
            .count(),
        children.len(),
    ))
}

/// `featureIsDone`.
fn feature_done((done, total): (usize, usize)) -> bool {
    total > 0 && done == total
}

/// `readGitState(data)` whole, as `GitItemStateSchema` parses it: its defaults filled and
/// nothing else kept, or `NO_GIT_STATE` where any field is out of shape.
pub(crate) fn git_state(data: Option<&Value>) -> Value {
    let none = json!({
        "branch": null, "pullRequest": null, "baseBranch": null, "namedBranch": false,
        "attachedAt": null, "reference": null, "reviewers": null, "stackedOn": null,
        "restacked": false, "pushedHead": null,
    });
    let Some(Value::Object(fields)) = data else {
        return none;
    };
    let mut state = Map::new();
    for key in [
        "branch",
        "pullRequest",
        "baseBranch",
        "attachedAt",
        "reference",
    ] {
        match fields.get(key) {
            None | Some(Value::Null) => state.insert(key.into(), Value::Null),
            Some(Value::String(text)) => state.insert(key.into(), json!(text)),
            Some(_) => return none,
        };
    }
    for key in ["namedBranch", "restacked"] {
        match fields.get(key) {
            None => state.insert(key.into(), Value::Bool(false)),
            Some(Value::Bool(flag)) => state.insert(key.into(), Value::Bool(*flag)),
            Some(_) => return none,
        };
    }
    match fields.get("reviewers") {
        None | Some(Value::Null) => state.insert("reviewers".into(), Value::Null),
        Some(Value::Array(names)) if names.iter().all(Value::is_string) => {
            state.insert("reviewers".into(), Value::Array(names.clone()))
        }
        Some(_) => return none,
    };
    match fields.get("stackedOn") {
        None | Some(Value::Null) => state.insert("stackedOn".into(), Value::Null),
        Some(Value::Object(stack)) => match (stack.get("itemId"), stack.get("commit")) {
            (Some(Value::String(item)), Some(Value::String(commit))) => state.insert(
                "stackedOn".into(),
                json!({ "itemId": item, "commit": commit }),
            ),
            _ => return none,
        },
        Some(_) => return none,
    };
    match fields.get("pushedHead") {
        None | Some(Value::Null) => state.insert("pushedHead".into(), Value::Null),
        Some(Value::Object(head)) => match (head.get("commit"), head.get("pushUrl")) {
            (Some(Value::String(commit)), Some(url @ (Value::String(_) | Value::Null))) => state
                .insert(
                    "pushedHead".into(),
                    json!({ "commit": commit, "pushUrl": url }),
                ),
            _ => return none,
        },
        Some(_) => return none,
    };
    Value::Object(state)
}

/// `readJiraState(data).key`: the key where `JiraItemStateSchema` accepts the whole extension.
fn jira_key(data: Option<&Value>) -> Option<String> {
    let Some(Value::Object(fields)) = data else {
        return None;
    };
    let nullable =
        |key: &str| matches!(fields.get(key), None | Some(Value::Null | Value::String(_)));
    let flag = |key: &str| matches!(fields.get(key), None | Some(Value::Bool(_)));
    if !(nullable("key") && nullable("id") && flag("sync") && flag("pullPending")) {
        return None;
    }
    fields.get("key").and_then(Value::as_str).map(str::to_owned)
}

/// `jiraUrlFor`: the issue's address on the connection the project's binding names. A binding
/// `JiraBindingConfigSchema` would refuse makes the TypeScript throw; one this cannot vouch for
/// is handed back.
fn jira_url(connection: &Connection, card: &Card) -> Read<Value> {
    let (Some(key), Some(project)) = (jira_key(card.extensions.get("jira")), &card.project_id)
    else {
        return Ok(Value::Null);
    };
    if key.is_empty() || project.is_empty() {
        return Ok(Value::Null);
    }
    let Some(config) = jira_binding(connection, project)? else {
        return Ok(Value::Null);
    };
    let Some(connection_id) = config
        .get("connectionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    else {
        return Ok(Value::Null);
    };
    let base = all(
        connection,
        "SELECT base_url FROM jira_connections WHERE id = ?1",
        &[Sql::Text(connection_id.into())],
    )?
    .into_iter()
    .next();
    match base {
        Some(mut row) => match optional_text(take(&mut row, 0), "jira_connections.base_url")? {
            Some(base) if !base.is_empty() => Ok(json!(format!("{base}/browse/{key}"))),
            _ => Ok(Value::Null),
        },
        None => Ok(Value::Null),
    }
}

/// `getJiraBinding(db, projectId)?.config`: the project's binding, where it has one. A binding
/// `JiraBindingConfigSchema` would refuse makes the TypeScript throw, and is handed back.
fn jira_binding(connection: &Connection, project: &str) -> Read<Option<Map<String, Value>>> {
    let Some(mut binding) = all(
        connection,
        "SELECT config FROM connector_bindings WHERE (project_id = ?1 AND connector = 'jira')",
        &[Sql::Text(project.into())],
    )?
    .into_iter()
    .next() else {
        return Ok(None);
    };
    let config = json_column(&take(&mut binding, 0), "connector_bindings.config")?;
    let Value::Object(config) = config else {
        return Err(HAND_BACK.into());
    };
    let nullable =
        |key: &str| matches!(config.get(key), None | Some(Value::Null | Value::String(_)));
    let empty_or_null = |key: &str| match config.get(key) {
        None | Some(Value::Null) => true,
        Some(Value::Object(entries)) => entries.is_empty(),
        Some(_) => false,
    };
    let plain = [
        "connectionId",
        "projectKey",
        "featureIssueType",
        "storyIssueType",
    ]
    .iter()
    .all(|key| nullable(key))
        && matches!(
            config.get("fields"),
            None | Some(Value::Null | Value::Object(_))
        )
        && match config.get("statusMap") {
            None | Some(Value::Null) => true,
            Some(Value::Object(entries)) => entries.values().all(Value::is_string),
            Some(_) => false,
        }
        && (empty_or_null("transitionFields") || transition_fields(config.get("transitionFields")))
        && matches!(config.get("createByDefault"), None | Some(Value::Bool(_)));
    if !plain {
        return Err(HAND_BACK.into());
    }
    Ok(Some(config))
}

/// `z.record(z.string(), JiraTransitionFieldConfigSchema)` accepts it (J-05, rust/W8.md LF-1):
/// each entry `{ requires: [{ id, name, schemaType, allowedValues: [{ id, value }] }], values }`,
/// every name a string.
fn transition_fields(value: Option<&Value>) -> bool {
    let strings = |entry: &Value, keys: &[&str]| {
        entry.is_object()
            && keys
                .iter()
                .all(|key| entry.get(*key).is_some_and(Value::is_string))
    };
    let Some(Value::Object(entries)) = value else {
        return false;
    };
    entries.values().all(|entry| {
        entry.get("values").is_some_and(Value::is_object)
            && entry
                .get("requires")
                .and_then(Value::as_array)
                .is_some_and(|requires| {
                    requires.iter().all(|field| {
                        strings(field, &["id", "name", "schemaType"])
                            && field
                                .get("allowedValues")
                                .and_then(Value::as_array)
                                .is_some_and(|allowed| {
                                    allowed.iter().all(|value| strings(value, &["id", "value"]))
                                })
                    })
                })
    })
}

/// `needsAttention(db, itemId)`: an open mention of the person who holds the item, on an item
/// that is neither a preview nor a trial's.
fn needs_attention(connection: &Connection, item_id: &str) -> Read<bool> {
    let viewer = viewer_for(connection, item_id)?;
    let row = all(
        connection,
        "select exists (select 1 from comment_mentions m join comments c on c.id = m.comment_id join items i on i.id = c.item_id \
         where c.item_id = ?1 and i.preview_at is null and i.trial_at is null and m.target_type = 'human' and m.target_id = ?2 and m.status = 'open') as \"needsAttention\"",
        &[Sql::Text(item_id.into()), viewer.bound()],
    )?;
    Ok(row
        .first()
        .and_then(|row| row.first())
        .is_some_and(|exists| matches!(exists, Sql::Integer(1))))
}

/// `latestRunForItem`'s status and agent: the latest to start, an unstarted one oldest, ties
/// to the larger id. Every JSON column of the row is parsed, as `toDomain` parses it.
fn latest_run(connection: &Connection, item_id: &str) -> Read<Option<(String, Option<String>)>> {
    let Some(mut row) = all(
        connection,
        "SELECT status, agent_id, result, verification, checks, dispatched_in FROM runs WHERE item_id = ?1 ORDER BY coalesce(started_at, 0) DESC, id DESC LIMIT 1",
        &[Sql::Text(item_id.into())],
    )?
    .into_iter()
    .next() else {
        return Ok(None);
    };
    for (index, what) in [
        (2, "runs.result"),
        (3, "runs.verification"),
        (4, "runs.checks"),
        (5, "runs.dispatched_in"),
    ] {
        json_column(&row[index], what)?;
    }
    Ok(Some((
        text(take(&mut row, 0), "runs.status")?,
        optional_text(take(&mut row, 1), "runs.agent_id")?,
    )))
}

/// `listWorkspaces(db)`, by id: what to call each (`workspaceLabel`), its kind, and a git
/// workspace's base branch.
struct Disk {
    label: String,
    base_branch: Option<String>,
    /// A git workspace's `forgeReviewers`; `None` on any other kind (`asGitWorkspace`).
    forge_reviewers: Option<Vec<Value>>,
}

fn disks(connection: &Connection) -> Read<HashMap<String, Disk>> {
    let mut disks = HashMap::new();
    for mut row in all(
        connection,
        "SELECT id, kind, config FROM workspaces ORDER BY created_at ASC",
        &[],
    )? {
        let config = json_column(&row[2], "workspaces.config")?;
        let id = text(take(&mut row, 0), "workspaces.id")?;
        let kind = text(take(&mut row, 1), "workspaces.kind")?;
        let disk = disk(&id, &kind, &config)?;
        disks.insert(id, disk);
    }
    Ok(disks)
}

/// `getWorkspace(db, id)`, as much of it as these reads ask.
fn get_disk(connection: &Connection, id: &str) -> Read<Option<Disk>> {
    let Some(mut row) = all(
        connection,
        "SELECT id, kind, config FROM workspaces WHERE id = ?1",
        &[Sql::Text(id.into())],
    )?
    .into_iter()
    .next() else {
        return Ok(None);
    };
    let config = json_column(&row[2], "workspaces.config")?;
    let kind = text(take(&mut row, 1), "workspaces.kind")?;
    disk(id, &kind, &config).map(Some)
}

/// One workspace row's config, read by its kind's schema (`parseWorkspaceConfig`, which throws
/// where the kind's schema refuses it).
fn disk(id: &str, kind: &str, config: &Value) -> Read<Disk> {
    let refused = || format!("workspace {id}'s config does not parse");
    Ok(match kind {
        "git-worktree" => {
            let name = git_config(config).ok_or_else(refused)?;
            let base = config
                .get("baseBranch")
                .and_then(Value::as_str)
                .unwrap_or("main")
                .to_owned();
            let reviewers = config
                .get("forgeReviewers")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Disk {
                label: name,
                base_branch: Some(base),
                forge_reviewers: Some(reviewers),
            }
        }
        "folder" => {
            let path = config
                .as_object()
                .filter(|config| config.get("perItemSubfolder").is_none_or(Value::is_boolean))
                .and_then(|config| config.get("path"))
                .and_then(Value::as_str)
                .ok_or_else(refused)?;
            Disk {
                label: path.to_owned(),
                base_branch: None,
                forge_reviewers: None,
            }
        }
        _ => Disk {
            label: kind.to_owned(),
            base_branch: None,
            forge_reviewers: None,
        },
    })
}

/// `GitWorkspaceConfigSchema.parse(config).name`.
fn git_config(config: &Value) -> Option<String> {
    let config = config.as_object()?;
    let absent_or = |key: &str, holds: &dyn Fn(&Value) -> bool| config.get(key).is_none_or(holds);
    let text_or_null = |value: &Value| value.is_null() || value.is_string();
    let holds = config.get("repoPath").is_some_and(Value::is_string)
        && absent_or("description", &text_or_null)
        && absent_or("baseBranch", &Value::is_string)
        && absent_or("testCommand", &text_or_null)
        && absent_or("lintCommand", &text_or_null)
        && absent_or("buildCommand", &text_or_null)
        && absent_or("checkTimeoutMinutes", &|value| {
            value
                .as_f64()
                .is_some_and(|minutes| minutes.fract() == 0.0 && (1.0..=120.0).contains(&minutes))
        })
        && absent_or("forgeOpenPr", &Value::is_boolean)
        && absent_or("forgeKind", &|value| {
            value.is_null() || value == "github" || value == "gitlab"
        })
        && absent_or("forgeRemote", &Value::is_string)
        && absent_or("forgeDraft", &Value::is_boolean)
        && absent_or("forgeTemplatePath", &text_or_null)
        && absent_or("forgeReviewers", &|value| {
            value
                .as_array()
                .is_some_and(|reviewers| reviewers.iter().all(Value::is_string))
        })
        && absent_or("extraWritablePaths", &|value| {
            value.as_array().is_some_and(Vec::is_empty)
        });
    config
        .get("name")
        .and_then(Value::as_str)
        .filter(|_| holds)
        .map(str::to_owned)
}

/// `workspaceBadge`: the kind the item's workspace resolves to (`resolveItemWorkspace`), and on
/// a git workspace the mode and the branch an agent works on — the base branch in read mode.
fn workspace_badge(
    connection: &Connection,
    card: &Card,
    step: Option<&Step>,
    base_branch: &dyn Fn(&str) -> Read<Option<String>>,
) -> Read<Value> {
    let subject_step = step.map(|step| super::registry::SubjectStep {
        entry_action: step.entry_action.as_deref(),
        workspace_id: step.workspace_id.as_deref(),
        off_board: step.off_board,
    });
    let workspace =
        super::registry::workspace_for(connection, &card.subject(), subject_step.as_ref())?;
    let Some((id, kind)) = workspace else {
        return Ok(json!({ "kind": "none", "mode": null, "label": null }));
    };
    if kind != "git-worktree" {
        return Ok(json!({ "kind": kind, "mode": null, "label": null }));
    }
    let read = card.container || step.is_some_and(|step| step.off_board);
    let mode = if read {
        "read".to_owned()
    } else {
        step.map_or_else(|| "isolated".to_owned(), |step| step.workspace_mode.clone())
    };
    let label = if mode == "read" {
        base_branch(&id)?.map_or(Value::Null, Value::String)
    } else {
        git_state(card.extensions.get("git"))["branch"].clone()
    };
    Ok(json!({ "kind": kind, "mode": mode, "label": label }))
}

/// `touchesOf(item)`: the paths a plan says the item changes.
fn declares_touches(card: &Card) -> bool {
    card.spec
        .get("touches")
        .and_then(Value::as_array)
        .is_some_and(|paths| {
            paths.iter().any(|path| {
                path.as_str()
                    .is_some_and(|path| !super::js_trim(path).is_empty())
            })
        })
}

/// `summarise(db, rows, stories)`, with the board's reads (`boardReads`).
fn summarise(connection: &Connection, rows: &[Card], stories: Option<&[Card]>) -> Read<Vec<Value>> {
    let stories = stories.unwrap_or(rows);
    let live = live_steps(connection)?;
    let disks = disks(connection)?;
    let off_board: HashSet<&String> = live
        .values()
        .filter(|step| step.off_board)
        .map(|step| &step.id)
        .collect();
    let people = list_people(connection)?;
    let solo = people.len() <= 1;
    let people: HashMap<String, Person> = people
        .into_iter()
        .map(|person| (person.id.clone(), person))
        .collect();
    let cards: Vec<&Card> = rows
        .iter()
        .filter(|card| {
            card.step_id
                .as_ref()
                .is_none_or(|step| !off_board.contains(step))
        })
        .collect();
    let edges = all_edges(connection)?;
    let agents = agent_names(connection)?;
    let ids: Vec<Sql> = cards
        .iter()
        .map(|card| Sql::Text(card.id.clone()))
        .collect();

    // Where no backend is spawned the core reads the rest itself (rust/W8.md LF-1). Elsewhere,
    // what only the backend can answer is handed back to it: a card filed by a job (`origin`,
    // whose trigger is read through `JobTriggerSchema`), a card on a step that keeps checking
    // (`watch.checking` is the supervisor's `checksInFlight`, held in memory), and a board with
    // an item that declares `touches` (the overlap hold, `touchesHoldsOf`).
    let core = CoreReads::current();
    let beyond = match &core {
        Some(writer) => {
            let listed: Vec<String> = cards.iter().map(|card| card.id.clone()).collect();
            beyond_the_rows(writer, connection, &listed)?
        }
        None => Beyond::default(),
    };
    if core.is_none() && cards.iter().any(|card| declares_touches(card)) {
        return Err(HAND_BACK.into());
    }
    if core.is_none() && !ids.is_empty() {
        let fired = all(
            connection,
            &format!(
                "SELECT count(*) FROM job_occurrences WHERE (item_id IN {} AND status = 'fired')",
                marks(1, ids.len())
            ),
            &ids,
        )?;
        if fired.first().and_then(|row| row.first()) != Some(&Sql::Integer(0)) {
            return Err(HAND_BACK.into());
        }
    }

    let items: Vec<Item> = cards.iter().map(|card| card.as_item()).collect();
    let bound = steps_by_item_version(connection, &items)?;
    let step_of = |card: &Card| -> Option<Step> {
        let step = card.step_id.as_ref()?;
        bound.get(&card.id).or_else(|| live.get(step)).cloned()
    };
    if core.is_none() && !ids.is_empty() {
        let watched: Vec<&Card> = cards
            .iter()
            .copied()
            .filter(|card| step_of(card).is_some_and(|step| step.watch.is_some()))
            .collect();
        if !watched.is_empty() {
            let marked: Vec<Sql> = watched
                .iter()
                .map(|card| Sql::Text(card.id.clone()))
                .collect();
            let rows = all(
                connection,
                &format!(
                    "SELECT count(*) FROM item_watches INNER JOIN items ON (items.id = item_watches.item_id AND items.step_id = item_watches.step_id) WHERE item_watches.item_id IN {}",
                    marks(1, marked.len())
                ),
                &marked,
            )?;
            if rows.first().and_then(|row| row.first()) != Some(&Sql::Integer(0)) {
                return Err(HAND_BACK.into());
            }
        }
    }

    // `stepEntryTimes`: when each card arrived on the step it stands on.
    let mut entered: HashMap<String, Value> = HashMap::new();
    if !ids.is_empty() {
        for mut row in all(
            connection,
            &format!(
                "SELECT transitions.item_id, max(transitions.ts) FROM transitions INNER JOIN items ON (items.id = transitions.item_id AND items.step_id = transitions.to_step_id) WHERE transitions.item_id IN {} GROUP BY transitions.item_id",
                marks(1, ids.len())
            ),
            &ids,
        )? {
            let id = text(take(&mut row, 0), "transitions.item_id")?;
            entered.insert(id, stored_js(&row[1]));
        }
    }

    // `olderVersionIndex`: version id → number, for every version not its pipeline's current.
    let mut older: HashMap<String, Value> = HashMap::new();
    let mut pipelines: Vec<&String> = Vec::new();
    for card in &cards {
        if let Some(pipeline) = &card.pipeline_id
            && !pipelines.contains(&pipeline)
        {
            pipelines.push(pipeline);
        }
    }
    for pipeline in pipelines {
        let current = all(
            connection,
            "SELECT pipeline_versions.id FROM pipelines INNER JOIN pipeline_versions ON pipeline_versions.id = pipelines.current_version_id WHERE pipelines.id = ?1",
            &[Sql::Text(pipeline.clone())],
        )?
        .into_iter()
        .next()
        .map(|mut row| text(take(&mut row, 0), "pipeline_versions.id"))
        .transpose()?;
        for mut row in all(
            connection,
            "SELECT id, number, steps, routes, entry_rules FROM pipeline_versions WHERE pipeline_id = ?1 ORDER BY number ASC",
            &[Sql::Text(pipeline.clone())],
        )? {
            for (index, what) in [
                (2, "pipeline_versions.steps"),
                (3, "pipeline_versions.routes"),
                (4, "pipeline_versions.entry_rules"),
            ] {
                json_column(&row[index], what)?;
            }
            let id = text(take(&mut row, 0), "pipeline_versions.id")?;
            if current.as_ref() != Some(&id) {
                older.insert(id, stored_js(&row[1]));
            }
        }
    }

    // The edges out of each listed card, what they point at (archived or not), and which of
    // those, and of the cards, are finished by their own versions.
    let listed: HashSet<&String> = cards.iter().map(|card| &card.id).collect();
    let mut edges_out: HashMap<&String, Vec<&Edge>> = HashMap::new();
    for edge in &edges {
        if listed.contains(&edge.item_id) {
            edges_out.entry(&edge.item_id).or_default().push(edge);
        }
    }
    let mut dependency_ids: Vec<String> = Vec::new();
    for edge in edges_out.values().flatten() {
        if !dependency_ids.contains(&edge.depends_on_id) {
            dependency_ids.push(edge.depends_on_id.clone());
        }
    }
    let dependencies: HashMap<String, Card> = if dependency_ids.is_empty() {
        HashMap::new()
    } else {
        let parameters: Vec<Sql> = dependency_ids
            .iter()
            .map(|id| Sql::Text(id.clone()))
            .collect();
        cards_where(
            connection,
            &format!(" WHERE items.id in {}", marks(1, parameters.len())),
            &parameters,
        )?
        .into_iter()
        .map(|card| (card.id.clone(), card))
        .collect()
    };
    let mut judged: Vec<&Card> = dependencies.values().collect();
    judged.extend(
        cards
            .iter()
            .copied()
            .filter(|card| !dependencies.contains_key(&card.id)),
    );
    let finished = finished_ids(connection, &judged, &live)?;
    let arrivals = gate_arrivals(connection, edges_out.values().flatten().copied())?;

    // Every live item, by parent, read only once a container is asked about.
    let mut live_stories: Option<HashMap<String, Vec<Card>>> = None;
    let mut stories_of = |feature: &str| -> Read<Vec<Card>> {
        if live_stories.is_none() {
            let mut by_parent: HashMap<String, Vec<Card>> = HashMap::new();
            for card in cards_where(connection, " WHERE items.archived_at is null", &[])? {
                if let Some(parent) = &card.parent_id {
                    by_parent.entry(parent.clone()).or_default().push(card);
                }
            }
            live_stories = Some(by_parent);
        }
        Ok(live_stories
            .as_ref()
            .and_then(|by_parent| by_parent.get(feature).cloned())
            .unwrap_or_default())
    };

    let mut summaries = Vec::with_capacity(cards.len());
    for card in &cards {
        let step = step_of(card);
        let mut open = Vec::new();
        for edge in edges_out
            .get(&card.id)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let Some(dependency) = dependencies.get(&edge.depends_on_id) else {
                continue;
            };
            if edge.wait == "none" {
                continue;
            }
            if edge.wait == "reached"
                && let Some(stop) = &edge.wait_step_id
                && arrivals
                    .get(&edge.depends_on_id)
                    .is_some_and(|steps| steps.contains(stop))
            {
                continue;
            }
            let done = if dependency.step_id.is_some() {
                finished.contains(&dependency.id)
            } else {
                feature_done(feature_progress(
                    connection,
                    &dependency.id,
                    &stories_of(&dependency.id)?,
                    &live,
                )?)
            };
            if !done {
                open.push((*edge, dependency));
            }
        }
        let mut gates = Vec::new();
        for (edge, dependency) in &open {
            if edge.wait != "reached" {
                continue;
            }
            let now_at = step_for_item(connection, &dependency.as_item())?.map(|step| step.name);
            let gate = match &edge.wait_step_id {
                None => None,
                Some(stop) => get_step(connection, stop)?.map(|step| step.name),
            };
            gates.push(json!(format!(
                "Waits for {} to reach {} (now at {})",
                dependency.key,
                gate.as_deref()
                    .unwrap_or("a step its pipeline no longer has"),
                now_at.as_deref().unwrap_or("no step")
            )));
        }

        let latest = latest_run(connection, &card.id)?;
        let parent = match &card.parent_id {
            None => None,
            Some(parent) => cards_where(
                connection,
                " WHERE items.id = ?1",
                &[Sql::Text(parent.clone())],
            )?
            .into_iter()
            .next(),
        };
        let step_name = match &card.step_id {
            Some(step_id) => {
                let named = match &step {
                    Some(step) => Some(step.name.clone()),
                    None => step_for_item(connection, &card.as_item())?.map(|step| step.name),
                };
                named.unwrap_or_else(|| step_id.clone())
            }
            None => {
                let progress =
                    feature_progress(connection, &card.id, &stories_of(&card.id)?, &live)?;
                if progress.1 == 0 {
                    "No stories yet".to_owned()
                } else if feature_done(progress) {
                    "Done".to_owned()
                } else {
                    format!("{} of {} done", progress.0, progress.1)
                }
            }
        };
        let progress = match &card.step_id {
            Some(_) => Value::Null,
            None => {
                let (done, total) = feature_progress(connection, &card.id, stories, &live)?;
                json!({ "done": done, "total": total })
            }
        };
        let dispatch_hold = match &step {
            Some(step) if !step.is_terminal => {
                let subject_step = super::registry::SubjectStep {
                    entry_action: step.entry_action.as_deref(),
                    workspace_id: step.workspace_id.as_deref(),
                    off_board: step.off_board,
                };
                let refusal = super::registry::gate_refusal(
                    connection,
                    &card.subject(),
                    &subject_step,
                    |stacked| gate_dependency(connection, stacked, &live),
                )?;
                match refusal {
                    Some(super::registry::GateRefusal::NoAcceptanceCriteria) => {
                        json!("Declares no acceptance criteria to review against")
                    }
                    Some(super::registry::GateRefusal::DependencyPullRequestPending {
                        dependency_key,
                    }) => json!(format!(
                        "Waits for {dependency_key} to open its pull request"
                    )),
                    // `touchesHoldLine(overlap)`, where the overlap hold keeps it back.
                    None => match beyond.holds.get(&card.id) {
                        Some(hold) => json!(
                            crate::core::supervisor::dispatch_blockers::touches_hold_line(hold)
                                .map_err(|crate::core::store::Thrown(said)| said)?
                        ),
                        None => Value::Null,
                    },
                }
            }
            _ => Value::Null,
        };
        let assignee_name = match &latest {
            None => Value::Null,
            Some((_, None)) => json!("EO"),
            Some((_, Some(agent))) => agents.get(agent).map_or(Value::Null, |name| json!(name)),
        };
        let user_step = step.as_ref().is_some_and(Step::is_user);
        let team = user_step
            && step
                .as_ref()
                .is_some_and(|step| step.owner_group_id.is_some());
        let (assignee_person, claimable) = if solo && !team {
            (Value::Null, false)
        } else {
            let person = match (&card.assignee_id, user_step) {
                (Some(assignee), true) => people.get(assignee),
                _ => None,
            };
            (
                person.map_or(
                    Value::Null,
                    |person| json!({ "id": person.id, "name": person.name }),
                ),
                user_step && person.is_none(),
            )
        };
        summaries.push(json!({
            "id": card.id,
            "key": card.key,
            "type": card.kind,
            "typeLabel": card.type_label,
            "container": card.container,
            "parentId": card.parent_id,
            "parentKey": parent.as_ref().map(|parent| parent.key.clone()),
            "parentTitle": parent.as_ref().map(|parent| parent.title.clone()),
            "repositoryId": card.workspace_id,
            "repositoryName": card.workspace_id.as_ref().and_then(|id| disks.get(id)).map(|disk| disk.label.clone()),
            "projectId": card.project_id,
            "title": card.title,
            "pipelineId": card.pipeline_id,
            "stepId": card.step_id,
            "pipelineVersion": card.version_id.as_ref().and_then(|id| older.get(id)).cloned().unwrap_or(Value::Null),
            "stepName": step_name,
            "progress": progress,
            "priority": card.priority,
            "git": git_state(card.extensions.get("git")),
            "workspace": workspace_badge(connection, card, step.as_ref(), &|id| {
                Ok(disks.get(id).and_then(|disk| disk.base_branch.clone()))
            })?,
            "jiraKey": jira_key(card.extensions.get("jira")),
            "jiraUrl": jira_url(connection, card)?,
            "updatedAt": card.updated_at,
            "stepEnteredAt": entered.get(&card.id).cloned().unwrap_or_else(|| card.created_at.clone()),
            "heldAt": card.held_at,
            "origin": beyond.origins.get(&card.id).cloned().unwrap_or(Value::Null),
            "needsAttention": needs_attention(connection, &card.id)?,
            "atTerminalStep": finished.contains(&card.id),
            "openDependencyCount": open.len(),
            "openDependencyGates": gates,
            "dispatchHold": dispatch_hold,
            "latestRunStatus": latest.as_ref().map(|(status, _)| status.clone()),
            "watch": beyond.watches.get(&card.id).cloned().unwrap_or(Value::Null),
            "assigneeName": assignee_name,
            "assigneePerson": assignee_person,
            "claimable": claimable,
            "preview": card.preview,
        }));
    }
    Ok(summaries)
}

/// `selectItems(db).where(…)` with a statement's own terms (`getItem`, `listItemsByIds`,
/// `listItems`).
fn cards_where(connection: &Connection, terms: &str, parameters: &[Sql]) -> Read<Vec<Card>> {
    cards(connection, terms, parameters, "")
}

/// What the gate asks of the dependency an item's branch is stacked on: `getItem`, its pull
/// request, and `finishedItemIds(db, [dependency])`.
fn gate_dependency(
    connection: &Connection,
    id: &str,
    live: &HashMap<String, Step>,
) -> Read<Option<super::registry::GateDependency>> {
    let Some(dependency) =
        cards_where(connection, " WHERE items.id = ?1", &[Sql::Text(id.into())])?
            .into_iter()
            .next()
    else {
        return Ok(None);
    };
    let finished = finished_ids(connection, &[&dependency], live)?.contains(&dependency.id);
    Ok(Some(super::registry::GateDependency {
        pull_request: super::registry::read_git_state(dependency.extensions.get("git"))
            .pull_request
            .is_some(),
        finished,
        key: dependency.key,
    }))
}

/// `gateArrivals`: for each `reached` edge's dependency, which of the steps its edges wait for
/// it has stood on — moved to, moved from, or stands on now.
fn gate_arrivals<'a>(
    connection: &Connection,
    edges: impl Iterator<Item = &'a Edge>,
) -> Read<HashMap<String, HashSet<String>>> {
    let mut gates: Vec<(String, Vec<String>)> = Vec::new();
    for edge in edges {
        let (true, Some(stop)) = (edge.wait == "reached", &edge.wait_step_id) else {
            continue;
        };
        match gates.iter_mut().find(|(id, _)| *id == edge.depends_on_id) {
            Some((_, steps)) => {
                if !steps.contains(stop) {
                    steps.push(stop.clone());
                }
            }
            None => gates.push((edge.depends_on_id.clone(), vec![stop.clone()])),
        }
    }
    let mut arrivals: HashMap<String, HashSet<String>> = HashMap::new();
    if gates.is_empty() {
        return Ok(arrivals);
    }
    let mut note = |item: String, step: Option<String>| {
        let Some(step) = step else {
            return;
        };
        if gates
            .iter()
            .any(|(id, steps)| *id == item && steps.contains(&step))
        {
            arrivals.entry(item).or_default().insert(step);
        }
    };
    let item_ids: Vec<Sql> = gates.iter().map(|(id, _)| Sql::Text(id.clone())).collect();
    let mut step_ids: Vec<String> = Vec::new();
    for (_, steps) in &gates {
        for step in steps {
            if !step_ids.contains(step) {
                step_ids.push(step.clone());
            }
        }
    }
    let mut parameters = item_ids.clone();
    parameters.extend(step_ids.iter().map(|id| Sql::Text(id.clone())));
    parameters.extend(step_ids.iter().map(|id| Sql::Text(id.clone())));
    let (items_from, steps_from) = (1, item_ids.len() + 1);
    let froms_from = steps_from + step_ids.len();
    for mut row in all(
        connection,
        &format!(
            "SELECT item_id, to_step_id, from_step_id FROM transitions WHERE (item_id IN {} AND (to_step_id IN {} OR from_step_id IN {}))",
            marks(items_from, item_ids.len()),
            marks(steps_from, step_ids.len()),
            marks(froms_from, step_ids.len())
        ),
        &parameters,
    )? {
        let item = text(take(&mut row, 0), "transitions.item_id")?;
        note(
            item.clone(),
            optional_text(take(&mut row, 1), "transitions.to_step_id")?,
        );
        note(
            item,
            optional_text(take(&mut row, 2), "transitions.from_step_id")?,
        );
    }
    for mut row in all(
        connection,
        &format!(
            "SELECT id, step_id FROM items WHERE id IN {}",
            marks(1, item_ids.len())
        ),
        &item_ids,
    )? {
        let item = text(take(&mut row, 0), "items.id")?;
        note(item, optional_text(take(&mut row, 1), "items.step_id")?);
    }
    Ok(arrivals)
}

// ── The item page: items:get and items:getSections ─────────────────

/// `ITEM_COMMENTS_PAGE` (`packages/core/src/ipc-schemas.ts`).
const ITEM_COMMENTS_PAGE: i64 = 5;
/// `ITEM_SECTIONS` (`packages/core/src/ipc.ts`).
const ITEM_SECTIONS: [&str; 6] = [
    "ticket",
    "comments",
    "runs",
    "transitions",
    "dependsOn",
    "decision",
];
/// `USER_ATTENTION_TARGET` and `TERMINAL_TARGET` (`packages/core`): the two route sentinels.
const USER_ATTENTION_TARGET: &str = "user_attention";
const TERMINAL_TARGET: &str = "terminal";
/// `REVIEW_ACTION` (`packages/core`).
const REVIEW_ACTION: &str = "review";
/// `Number.MAX_SAFE_INTEGER`, the bound zod's `.int()` holds a number to.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// What a detail read was asked for.
enum DetailAsk {
    /// `items:get`: the page, its thread the newest few or from `from` on.
    Page { from: Option<String> },
    /// `items:getSections`.
    Sections(Sections),
}

/// `ItemSectionsRequestSchema`, past its id.
struct Sections {
    include: Option<Vec<String>>,
    comments_limit: Option<i64>,
    comments_since: Option<i64>,
    pinned_only: Option<bool>,
    runs_limit: Option<i64>,
}

impl Sections {
    /// A call naming none of them is answered with the whole item (`wholeItemDetail`).
    fn names_nothing(&self) -> bool {
        self.include.is_none()
            && self.comments_limit.is_none()
            && self.comments_since.is_none()
            && self.pinned_only.is_none()
            && self.runs_limit.is_none()
    }
}

struct DetailPayload {
    item_id: String,
    ask: DetailAsk,
}

/// A required `z.string()` field.
fn required_string(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> String {
    match fields.get(key) {
        Some(Value::String(text)) => text.clone(),
        other => {
            issues.push(expected_string(other));
            String::new()
        }
    }
}

/// `z.object({ itemId: z.string(), from: z.string().optional() })`.
fn page_payload(payload: Option<&Value>) -> Result<DetailPayload, Vec<String>> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let item_id = required_string(fields, "itemId", &mut issues);
    let from = match fields.get("from") {
        None => None,
        Some(Value::String(from)) => Some(from.clone()),
        other => {
            issues.push(expected_string(other));
            None
        }
    };
    if issues.is_empty() {
        Ok(DetailPayload {
            item_id,
            ask: DetailAsk::Page { from },
        })
    } else {
        Err(issues)
    }
}

/// A check after `.int()`.
enum Bound {
    NonNegative,
    Positive,
    AtMost(i64),
}

/// `z.number().int()` and its bounds, `.optional()`: zod's words, in its order.
fn optional_int(value: Option<&Value>, bounds: &[Bound], issues: &mut Vec<String>) -> Option<i64> {
    let value = value?;
    let Value::Number(number) = value else {
        issues.push(super::expected("number", Some(value)));
        return None;
    };
    let Some(x) = number
        .as_f64()
        .filter(|x| x.is_finite() && x.fract() == 0.0)
    else {
        issues.push("Invalid input: expected int, received number".into());
        return None;
    };
    let before = issues.len();
    if x > MAX_SAFE {
        issues.push("Too big: expected int to be <=9007199254740991".into());
    }
    if x < -MAX_SAFE {
        issues.push("Too small: expected int to be >=-9007199254740991".into());
    }
    for bound in bounds {
        match bound {
            Bound::NonNegative if x < 0.0 => {
                issues.push("Too small: expected number to be >=0".into());
            }
            Bound::Positive if x <= 0.0 => {
                issues.push("Too small: expected number to be >0".into());
            }
            #[allow(clippy::cast_precision_loss)]
            Bound::AtMost(most) if x > *most as f64 => {
                issues.push(format!("Too big: expected number to be <={most}"));
            }
            _ => {}
        }
    }
    // Within the safe range, so exact.
    #[allow(clippy::cast_possible_truncation)]
    (issues.len() == before).then_some(x as i64)
}

/// `ItemSectionsRequestSchema`.
fn sections_payload(payload: Option<&Value>) -> Result<DetailPayload, Vec<String>> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let item_id = required_string(fields, "itemId", &mut issues);
    let include = match fields.get("include") {
        None => None,
        Some(Value::Array(parts)) => {
            let mut include = Vec::new();
            for part in parts {
                match part.as_str().filter(|part| ITEM_SECTIONS.contains(part)) {
                    Some(part) => include.push(part.to_owned()),
                    None => issues.push(format!(
                        "Invalid option: expected one of {}",
                        ITEM_SECTIONS
                            .iter()
                            .map(|part| format!("\"{part}\""))
                            .collect::<Vec<_>>()
                            .join("|")
                    )),
                }
            }
            if parts.is_empty() {
                issues.push("Too small: expected array to have >=1 items".into());
            }
            Some(include)
        }
        other => {
            issues.push(super::expected("array", other));
            None
        }
    };
    let comments_limit = optional_int(
        fields.get("commentsLimit"),
        &[Bound::Positive, Bound::AtMost(1000)],
        &mut issues,
    );
    let comments_since = optional_int(
        fields.get("commentsSince"),
        &[Bound::NonNegative],
        &mut issues,
    );
    let pinned_only = match fields.get("pinnedOnly") {
        None => None,
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(super::expected("boolean", other));
            None
        }
    };
    let runs_limit = optional_int(
        fields.get("runsLimit"),
        &[Bound::Positive, Bound::AtMost(1000)],
        &mut issues,
    );
    if issues.is_empty() {
        Ok(DetailPayload {
            item_id,
            ask: DetailAsk::Sections(Sections {
                include,
                comments_limit,
                comments_since,
                pinned_only,
                runs_limit,
            }),
        })
    } else {
        Err(issues)
    }
}

/// `items:get` and `items:getSections`, payloads checked. `None` hands the request back.
fn detail_answer(store: &Store, request: &Request, sections: bool) -> Option<Answer> {
    let checked = if sections {
        sections_payload(request.payload.as_ref())
    } else {
        page_payload(request.payload.as_ref())
    };
    let payload = match checked {
        Err(issues) => {
            return Some(super::ready(super::refused(&request.channel, issues)));
        }
        Ok(payload) => payload,
    };
    match store.read(|connection| Ok(item_detail(connection, &payload))) {
        Ok(Err(error)) if error == HAND_BACK => None,
        Ok(Ok(detail)) => Some(super::ready(super::ok(detail))),
        Ok(Err(error)) | Err(error) => {
            eprintln!("[eo-shell] {} could not be read: {error}", request.channel);
            Some(super::ready(
                json!({ "ok": false, "error": { "message": "Internal error" } }),
            ))
        }
    }
}

/// An agent as `agentIndex` holds it, as much as the detail names of it.
struct Agent {
    name: String,
    role: String,
}

/// `agentIndex`: every agent, by id, each row read as `toDomain` reads it.
fn agent_index(connection: &Connection) -> Read<HashMap<String, Agent>> {
    let mut agents = HashMap::new();
    for mut row in all(connection, "SELECT id, name, role, config FROM agents", &[])? {
        json_column(&row[3], "agents.config")?;
        agents.insert(
            text(take(&mut row, 0), "agents.id")?,
            Agent {
                name: text(take(&mut row, 1), "agents.name")?,
                role: text(take(&mut row, 2), "agents.role")?,
            },
        );
    }
    Ok(agents)
}

/// `ItemDetailContext`: the item, the step it stands on by its own version, and the agents.
struct DetailContext {
    card: Card,
    step: Option<Step>,
    agents: HashMap<String, Agent>,
}

/// `getItem`: the item joined to its type, with its extensions.
fn get_card(connection: &Connection, id: &str) -> Read<Option<Card>> {
    Ok(
        cards_where(connection, " WHERE items.id = ?1", &[Sql::Text(id.into())])?
            .into_iter()
            .next(),
    )
}

/// `itemDetailContext`.
fn detail_context(connection: &Connection, item_id: &str) -> Read<Option<DetailContext>> {
    let Some(card) = get_card(connection, item_id)? else {
        return Ok(None);
    };
    let step = step_for_item(connection, &card.as_item())?;
    let agents = agent_index(connection)?;
    Ok(Some(DetailContext { card, step, agents }))
}

/// `CommentWindow`, as these reads narrow a thread.
#[derive(Default)]
struct Window {
    since: Option<i64>,
    pinned_only: bool,
    newest: Option<i64>,
    from: Option<String>,
    /// `before`: only what is older than this comment (`items:earlierComments`, W8 C2).
    before: Option<String>,
}

/// `getItemDetail` and `getItemSections`.
fn item_detail(connection: &Connection, payload: &DetailPayload) -> Read<Value> {
    let Some(context) = detail_context(connection, &payload.item_id)? else {
        return Ok(Value::Null);
    };
    let sections = match &payload.ask {
        DetailAsk::Page { from } => {
            let anchored = match from {
                Some(from) if comment_anchor(connection, &context.card.id, from)?.is_some() => {
                    Some(from.clone())
                }
                _ => None,
            };
            let window = match anchored {
                Some(from) => Window {
                    from: Some(from),
                    ..Window::default()
                },
                None => Window {
                    newest: Some(ITEM_COMMENTS_PAGE),
                    ..Window::default()
                },
            };
            let mut detail = whole_detail(connection, &context, Some(&window))?;
            let first = detail
                .get("comments")
                .and_then(|comments| comments.get(0))
                .and_then(|comment| comment.get("id"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            let earlier = match first {
                None => 0,
                Some(first) => count_older(connection, &context.card.id, &first)?,
            };
            detail.insert("earlierComments".into(), json!(earlier));
            return Ok(Value::Object(detail));
        }
        DetailAsk::Sections(sections) => sections,
    };
    if sections.names_nothing() {
        return Ok(Value::Object(whole_detail(connection, &context, None)?));
    }
    let wanted: HashSet<&str> = match &sections.include {
        Some(include) => include.iter().map(String::as_str).collect(),
        None => ITEM_SECTIONS.into_iter().collect(),
    };
    let mut answer = Map::new();
    let own = if wanted.contains("ticket") {
        Some(own_fields(connection, &context)?)
    } else {
        None
    };
    let thread = if wanted.contains("comments") {
        let window = Window {
            since: sections.comments_since,
            pinned_only: sections.pinned_only == Some(true),
            newest: sections.comments_limit,
            from: None,
            before: None,
        };
        Some(thread_section(connection, &context, Some(&window))?)
    } else {
        None
    };
    if wanted.contains("transitions") {
        answer.insert(
            "transitions".into(),
            transitions_section(connection, &context.card.id)?,
        );
    }
    if wanted.contains("runs") {
        answer.insert(
            "runs".into(),
            runs_section(connection, &context, sections.runs_limit)?,
        );
    }
    if wanted.contains("decision") {
        answer.insert(
            "decision".into(),
            decisions_for(connection, &context.card, context.step.as_ref())?,
        );
    }
    if wanted.contains("dependsOn") {
        answer.insert(
            "dependsOn".into(),
            depends_on_section(connection, &context.card.id)?,
        );
    }
    if let Some((comments, current)) = thread {
        answer.insert("comments".into(), comments);
        answer.insert("currentOutput".into(), current);
    }
    if let Some(own) = own {
        answer.insert("item".into(), own.item);
        answer.insert("watch".into(), own.watch);
        answer.insert("attachmentSync".into(), own.attachment_sync);
    }
    Ok(Value::Object(answer))
}

/// `itemDetail`: every section, the thread as `window` narrows it.
fn whole_detail(
    connection: &Connection,
    context: &DetailContext,
    window: Option<&Window>,
) -> Read<Map<String, Value>> {
    let own = own_fields(connection, context)?;
    let (comments, current) = thread_section(connection, context, window)?;
    let mut detail = Map::new();
    detail.insert("item".into(), own.item);
    detail.insert("comments".into(), comments);
    detail.insert(
        "transitions".into(),
        transitions_section(connection, &context.card.id)?,
    );
    detail.insert("runs".into(), runs_section(connection, context, None)?);
    detail.insert(
        "decision".into(),
        decisions_for(connection, &context.card, context.step.as_ref())?,
    );
    detail.insert("currentOutput".into(), current);
    detail.insert(
        "dependsOn".into(),
        depends_on_section(connection, &context.card.id)?,
    );
    detail.insert("watch".into(), own.watch);
    detail.insert("attachmentSync".into(), own.attachment_sync);
    Ok(detail)
}

/// The `ticket` section.
struct OwnFields {
    item: Value,
    watch: Value,
    attachment_sync: Value,
}

/// Whether a job filed this item (`occurrenceForItem`): its origin is read through
/// `JobTriggerSchema`, which `jobs.rs` holds and this group does not, so the request is handed
/// back.
fn filed_by_a_job(connection: &Connection, item_id: &str) -> Read<bool> {
    let rows = all(
        connection,
        "SELECT count(*) FROM job_occurrences WHERE (item_id = ?1 AND status = 'fired')",
        &[Sql::Text(item_id.into())],
    )?;
    Ok(rows.first().and_then(|row| row.first()) != Some(&Sql::Integer(0)))
}

/// Whether the item may be watching its step (`itemWatchView`): a step that keeps checking and a
/// watch row on it. The view's `checking` is the supervisor's `checksInFlight`, held in the
/// backend's memory, so the request is handed back.
fn may_be_watching(connection: &Connection, item_id: &str, step: Option<&Step>) -> Read<bool> {
    let Some(step) = step.filter(|step| step.watch.is_some()) else {
        return Ok(false);
    };
    let rows = all(
        connection,
        "SELECT count(*) FROM item_watches WHERE (item_id = ?1 AND step_id = ?2)",
        &[Sql::Text(item_id.into()), Sql::Text(step.id.clone())],
    )?;
    Ok(rows.first().and_then(|row| row.first()) != Some(&Sql::Integer(0)))
}

/// `summaryOf`: the board's summary of this item alone, or `None` for an item the board does not
/// list (archived, on an archived project, or on an off-board step).
fn summary_of(connection: &Connection, card: &Card) -> Read<Option<Map<String, Value>>> {
    let project = card.project_id.as_deref();
    let rows = shown(
        connection,
        items_for_project(
            connection,
            project,
            &Filters {
                keys: Some(vec![card.key.clone()]),
                ..Filters::default()
            },
        )?,
        false,
    )?;
    let containers: Vec<String> = rows
        .iter()
        .filter(|row| row.step_id.is_none())
        .map(|row| row.id.clone())
        .collect();
    let stories = if containers.is_empty() {
        None
    } else {
        Some(shown(
            connection,
            items_for_project(
                connection,
                project,
                &Filters {
                    parent_ids: Some(containers),
                    ..Filters::default()
                },
            )?,
            false,
        )?)
    };
    Ok(summarise(connection, &rows, stories.as_deref())?
        .into_iter()
        .find_map(|summary| match summary {
            Value::Object(fields) if fields.get("id") == Some(&json!(card.id)) => Some(fields),
            _ => None,
        }))
}

/// `stepEntryTimes(db, [itemId]).get(itemId)`.
fn step_entered_at(connection: &Connection, item_id: &str) -> Read<Option<Value>> {
    Ok(all(
        connection,
        "SELECT transitions.item_id, max(transitions.ts) FROM transitions INNER JOIN items ON (items.id = transitions.item_id AND items.step_id = transitions.to_step_id) WHERE transitions.item_id IN (?1) GROUP BY transitions.item_id",
        &[Sql::Text(item_id.into())],
    )?
    .into_iter()
    .next()
    .map(|row| stored_js(&row[1])))
}

/// `listItems(db)`: every live item.
fn live_cards(connection: &Connection) -> Read<Vec<Card>> {
    cards_where(connection, " WHERE items.archived_at is null", &[])
}

/// `stepLabel(db, item)`: the step's name by the item's own version, or a container's progress
/// over every live item.
fn step_label(connection: &Connection, card: &Card) -> Read<String> {
    if let Some(step_id) = &card.step_id {
        return Ok(step_for_item(connection, &card.as_item())?
            .map_or_else(|| step_id.clone(), |step| step.name));
    }
    let progress = feature_progress(
        connection,
        &card.id,
        &live_cards(connection)?,
        &live_steps(connection)?,
    )?;
    Ok(if progress.1 == 0 {
        "No stories yet".to_owned()
    } else if feature_done(progress) {
        "Done".to_owned()
    } else {
        format!("{} of {} done", progress.0, progress.1)
    })
}

/// `personAssignment`: the person on a person's step, and whether it offers "Claim".
fn person_assignment(
    assignee: Option<&String>,
    step: Option<&Step>,
    people: &HashMap<String, Person>,
    solo: bool,
) -> (Value, bool) {
    let user_step = step.is_some_and(Step::is_user);
    let team = user_step && step.is_some_and(|step| step.owner_group_id.is_some());
    if solo && !team {
        return (Value::Null, false);
    }
    let person = match (assignee, user_step) {
        (Some(assignee), true) => people.get(assignee),
        _ => None,
    };
    (
        person.map_or(
            Value::Null,
            |person| json!({ "id": person.id, "name": person.name }),
        ),
        user_step && person.is_none(),
    )
}

/// The summary `ownFieldsSection` builds for an item the board does not summarise.
fn fallback_summary(
    connection: &Connection,
    card: &Card,
    step: Option<&Step>,
) -> Read<Map<String, Value>> {
    let parent = match &card.parent_id {
        Some(parent) => get_card(connection, parent)?,
        None => None,
    };
    let repository_name = match &card.workspace_id {
        Some(id) => get_disk(connection, id)?.map(|disk| disk.label),
        None => None,
    };
    let step_name = step_label(connection, card)?;
    let progress = if card.step_id.is_none() {
        let (done, total) = feature_progress(
            connection,
            &card.id,
            &live_cards(connection)?,
            &live_steps(connection)?,
        )?;
        json!({ "done": done, "total": total })
    } else {
        Value::Null
    };
    let workspace = workspace_badge(connection, card, step, &|id| {
        Ok(get_disk(connection, id)?.and_then(|disk| disk.base_branch))
    })?;
    let jira_url = jira_url(connection, card)?;
    let entered = step_entered_at(connection, &card.id)?.unwrap_or_else(|| card.created_at.clone());
    let people = list_people(connection)?;
    let solo = people.len() <= 1;
    let people: HashMap<String, Person> = people
        .into_iter()
        .map(|person| (person.id.clone(), person))
        .collect();
    let (assignee_person, claimable) =
        person_assignment(card.assignee_id.as_ref(), step, &people, solo);
    let summary = json!({
        "id": card.id,
        "key": card.key,
        "type": card.kind,
        "typeLabel": card.type_label,
        "container": card.container,
        "parentId": card.parent_id,
        "parentKey": parent.as_ref().map(|parent| parent.key.clone()),
        "parentTitle": parent.as_ref().map(|parent| parent.title.clone()),
        "repositoryId": card.workspace_id,
        "repositoryName": repository_name,
        "projectId": card.project_id,
        "title": card.title,
        "pipelineId": card.pipeline_id,
        "stepId": card.step_id,
        "pipelineVersion": null,
        "stepName": step_name,
        "progress": progress,
        "priority": card.priority,
        "git": git_state(card.extensions.get("git")),
        "workspace": workspace,
        "jiraKey": jira_key(card.extensions.get("jira")),
        "jiraUrl": jira_url,
        "updatedAt": card.updated_at,
        "stepEnteredAt": entered,
        "heldAt": card.held_at,
        "origin": null,
        "needsAttention": false,
        "atTerminalStep": step.is_some_and(|step| step.is_terminal),
        "openDependencyCount": 0,
        "openDependencyGates": [],
        "dispatchHold": null,
        "latestRunStatus": null,
        "assigneeName": null,
        "preview": card.preview,
        "assigneePerson": assignee_person,
        "claimable": claimable,
    });
    match summary {
        Value::Object(fields) => Ok(fields),
        _ => Err("a summary is an object".into()),
    }
}

/// `readJiraState(data).sync`: whether the item talks to Jira, `true` unless a well-formed state
/// says otherwise.
fn jira_sync(data: Option<&Value>) -> bool {
    let Some(Value::Object(fields)) = data else {
        return true;
    };
    let nullable =
        |key: &str| matches!(fields.get(key), None | Some(Value::Null | Value::String(_)));
    let flag = |key: &str| matches!(fields.get(key), None | Some(Value::Bool(_)));
    if !(nullable("key") && nullable("id") && flag("sync") && flag("pullPending")) {
        return true;
    }
    fields.get("sync") != Some(&Value::Bool(false))
}

/// `isJiraConnected(getJiraBinding(db, projectId))`: a binding naming a site and a project.
pub(crate) fn jira_connected(connection: &Connection, project: Option<&str>) -> Read<bool> {
    let Some(project) = project else {
        return Ok(false);
    };
    let Some(config) = jira_binding(connection, project)? else {
        return Ok(false);
    };
    let named = |key: &str| {
        config
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty())
    };
    Ok(named("connectionId") && named("projectKey"))
}

/// The size of a file, held to `z.number().int().nonnegative()`.
fn file_size(value: &Sql) -> Read<Value> {
    match stored_number(value) {
        Some(size) if size.fract() == 0.0 && (0.0..=MAX_SAFE).contains(&size) => {
            Ok(js_number(size))
        }
        _ => Err("attachments.size is not a size".into()),
    }
}

/// One attachment row as `toRecord` reads it, joined to its Jira link.
struct FileRecord {
    id: String,
    item_id: String,
    comment_id: Option<String>,
    name: String,
    mime_type: String,
    size: Value,
    jira_sync_error: Option<String>,
    jira_attachment_id: Option<String>,
}

const FILE_COLUMNS: &str = "attachments.id, attachments.item_id, attachments.comment_id, attachments.name, attachments.mime_type, attachments.size, attachments.jira_sync_error, jira_attachment_links.jira_attachment_id";
const FILE_FROM: &str = "attachments LEFT JOIN jira_attachment_links ON jira_attachment_links.attachment_id = attachments.id";

fn files(connection: &Connection, terms: &str, parameters: &[Sql]) -> Read<Vec<FileRecord>> {
    all(
        connection,
        &format!(
            "SELECT {FILE_COLUMNS} FROM {FILE_FROM} WHERE {terms} ORDER BY attachments.created_at, attachments.id"
        ),
        parameters,
    )?
    .into_iter()
    .map(|mut row| {
        Ok(FileRecord {
            id: text(take(&mut row, 0), "attachments.id")?,
            item_id: text(take(&mut row, 1), "attachments.item_id")?,
            comment_id: optional_text(take(&mut row, 2), "attachments.comment_id")?,
            name: text(take(&mut row, 3), "attachments.name")?,
            mime_type: text(take(&mut row, 4), "attachments.mime_type")?,
            size: file_size(&row[5])?,
            jira_sync_error: optional_text(take(&mut row, 6), "attachments.jira_sync_error")?,
            jira_attachment_id: optional_text(
                take(&mut row, 7),
                "jira_attachment_links.jira_attachment_id",
            )?,
        })
    })
    .collect()
}

/// `kind` off the file's type, as `toRecord` derives it.
fn file_kind(mime_type: &str) -> &'static str {
    if mime_type.starts_with("image/") {
        "image"
    } else {
        "file"
    }
}

/// A non-empty string, as `if (text)` reads one.
fn present(text: Option<&String>) -> bool {
    text.is_some_and(|text| !text.is_empty())
}

/// `itemWatchView(db, item, stepOf(item))`, read as the core's own supervisor reads it.
fn item_watch(writer: &Arc<Writer>, item_id: &str) -> Read<Value> {
    use crate::core::supervisor::watches;
    let store = core_store(writer);
    let unported = crate::core::repo::StoreUnported::new(&store, &Unanswered);
    let deps = crate::core::unported::Deps::new(&store, &unported);
    let thrown = |crate::core::store::Thrown(said)| said;
    let found = store
        .read(|connection| {
            let Some(item) = crate::core::store::items::get_item(connection, item_id)? else {
                return Ok(None);
            };
            let step = crate::core::repo::versions::step_for_item(connection, &item)?;
            Ok(Some((item, step)))
        })
        .map_err(thrown)?;
    let Some((item, step)) = found else {
        return Ok(Value::Null);
    };
    watches::item_watch_view(
        deps,
        &watches::ChecksInFlight::running(),
        &item,
        step.as_ref(),
    )
    .map_err(thrown)
}

/// `ownFieldsSection`.
fn own_fields(connection: &Connection, context: &DetailContext) -> Read<OwnFields> {
    let card = &context.card;
    let step = context.step.as_ref();
    // `originOfItem` and `itemWatchView`: the core's own reads where no backend is spawned
    // (rust/W8.md LF-1), else the backend's.
    let core = CoreReads::current();
    if core.is_none()
        && (filed_by_a_job(connection, &card.id)? || may_be_watching(connection, &card.id, step)?)
    {
        return Err(HAND_BACK.into());
    }
    let (origin, watch) = match &core {
        None => (Value::Null, Value::Null),
        Some(writer) => (
            super::jobs::origin_of_item(connection, &card.id)?,
            item_watch(writer, &card.id)?,
        ),
    };
    let summary = summary_of(connection, card)?;

    // The type the row points at: its pack and word, and the field holding its criteria.
    let kind = all(
        connection,
        "SELECT pack_slug, slug, spec_shape, action_overrides FROM item_types WHERE id = ?1",
        &[Sql::Text(card.type_id.clone())],
    )?
    .into_iter()
    .next()
    .map(|mut row| -> Read<(String, Value)> {
        let shape = json_column(&row[2], "item_types.spec_shape")?;
        json_column(&row[3], "item_types.action_overrides")?;
        let pack = text(take(&mut row, 0), "item_types.pack_slug")?;
        let slug = text(take(&mut row, 1), "item_types.slug")?;
        Ok((format!("{pack}:{slug}"), spec_shape_of(&shape)))
    })
    .transpose()?;
    let spec = (!card.spec.is_null()).then_some(&card.spec);
    let criteria =
        super::registry::acceptance_criteria(spec, kind.as_ref().map(|(_, shape)| shape));

    let mut pushed = 0;
    let mut push_error = Value::Null;
    for mut row in all(
        connection,
        "SELECT kind, payload, last_error FROM outbox WHERE (item_id = ?1 AND channel = 'jira') ORDER BY id ASC",
        &[Sql::Text(card.id.clone())],
    )? {
        json_column(&row[1], "outbox.payload")?;
        let kind = text(take(&mut row, 0), "outbox.kind")?;
        if kind != "attachment_upload" && kind != "attachment_delete" {
            continue;
        }
        pushed += 1;
        if push_error.is_null()
            && let Some(error) = optional_text(take(&mut row, 2), "outbox.last_error")?
        {
            push_error = json!(error);
        }
    }

    let mut item = match summary {
        Some(summary) => summary,
        None => fallback_summary(connection, card, step)?,
    };
    if !(card.spec.is_null() || card.spec.is_object()) {
        return Err("items.spec is not a record".into());
    }
    let attachments: Vec<Value> = files(
        connection,
        "(attachments.item_id = ?1 and attachments.comment_id is null)",
        &[Sql::Text(card.id.clone())],
    )?
    .into_iter()
    .map(|file| {
        let status = if present(file.jira_sync_error.as_ref()) {
            "error"
        } else if present(file.jira_attachment_id.as_ref()) {
            "synchronized"
        } else {
            "local"
        };
        json!({
            "id": file.id,
            "itemId": file.item_id,
            "commentId": null,
            "kind": file_kind(&file.mime_type),
            "name": file.name,
            "mimeType": file.mime_type,
            "size": file.size,
            "syncStatus": status,
            "syncError": file.jira_sync_error,
        })
    })
    .collect();

    // Its own Reference and reviewers, else its feature's, else (reviewers) its repository's.
    let parent = match &card.parent_id {
        Some(parent) => get_card(connection, parent)?,
        None => None,
    };
    let own_git = git_state(card.extensions.get("git"));
    let parent_git = parent
        .as_ref()
        .map(|parent| git_state(parent.extensions.get("git")));
    let reference = match (&own_git["reference"], &parent, &parent_git) {
        (Value::String(reference), _, _) => json!({ "value": reference, "inheritedFrom": null }),
        (_, Some(parent), Some(git)) => match &git["reference"] {
            Value::String(reference) => {
                json!({ "value": reference, "inheritedFrom": parent.key })
            }
            _ => Value::Null,
        },
        _ => Value::Null,
    };
    let repository_reviewers = match &card.workspace_id {
        Some(id) => get_disk(connection, id)?.and_then(|disk| disk.forge_reviewers),
        None => None,
    }
    .unwrap_or_default();
    let reviewers = match (&own_git["reviewers"], &parent, &parent_git) {
        (Value::Array(own), _, _) => json!({ "value": own, "inheritedFrom": null }),
        (_, Some(parent), Some(git)) if git["reviewers"].is_array() => {
            json!({ "value": git["reviewers"], "inheritedFrom": parent.key })
        }
        _ => json!({ "value": repository_reviewers, "inheritedFrom": "repository" }),
    };

    item.insert("body".into(), json!(card.body));
    item.insert("acceptanceCriteria".into(), json!(criteria));
    item.insert(
        "typeKey".into(),
        json!(kind.map_or_else(|| card.kind.clone(), |(key, _)| key)),
    );
    item.insert("spec".into(), card.spec.clone());
    item.insert("createdAt".into(), card.created_at.clone());
    item.insert("attachments".into(), Value::Array(attachments));
    item.insert(
        "jiraSync".into(),
        json!(jira_sync(card.extensions.get("jira"))),
    );
    item.insert(
        "jiraConnected".into(),
        json!(jira_connected(connection, card.project_id.as_deref())?),
    );
    item.insert("reference".into(), reference);
    item.insert("reviewers".into(), reviewers);
    item.insert(
        "contentRefusal".into(),
        content_refusal(connection, card, step)?,
    );
    item.insert("origin".into(), origin);
    Ok(OwnFields {
        item: Value::Object(item),
        watch,
        attachment_sync: json!({ "pending": pushed, "error": push_error }),
    })
}

/// `refuseIfUntouchable(db, item, "content")`.
fn content_refusal(connection: &Connection, card: &Card, step: Option<&Step>) -> Read<Value> {
    let key = &card.key;
    if !card.archived_at.is_null() {
        return Ok(json!(format!(
            "{key} has been archived. Restore it first, or propose new work instead."
        )));
    }
    if step.is_some_and(|step| step.is_terminal) {
        return Ok(json!(format!(
            "{key} is finished. Propose a follow-up ticket rather than changing what shipped."
        )));
    }
    // `activeRunForItem`: a queued or running run, its row read whole.
    let active = all(
        connection,
        "SELECT result, verification, checks, dispatched_in FROM runs WHERE (item_id = ?1 AND status in ('queued', 'running')) LIMIT 1",
        &[Sql::Text(card.id.clone())],
    )?;
    if let Some(row) = active.first() {
        for (index, what) in [
            (0, "runs.result"),
            (1, "runs.verification"),
            (2, "runs.checks"),
            (3, "runs.dispatched_in"),
        ] {
            json_column(&row[index], what)?;
        }
        return Ok(json!(format!(
            "{key} is being worked on right now, so its content cannot change under the agent holding it. Propose a follow-up, or try again once the run has finished."
        )));
    }
    if step.is_some_and(|step| step.entry_action.as_deref() == Some(REVIEW_ACTION)) {
        return Ok(json!(format!(
            "{key} is in review. Changing what it asks for now would invalidate the review — propose a follow-up ticket instead."
        )));
    }
    Ok(Value::Null)
}

/// One comment as `commentToDomain` reads it, with its files.
struct ThreadComment {
    id: String,
    author_type: String,
    author_id: Option<String>,
    run_id: Option<String>,
    parent_id: Option<String>,
    body: String,
    kind: String,
    options: Value,
    pinned: bool,
    created_at: Value,
    jira_comment_id: Option<String>,
    files: Vec<FileRecord>,
}

const THREAD_COLUMNS: &str = "comments.id, comments.author_type, comments.author_id, comments.run_id, comments.parent_id, comments.body, comments.kind, comments.options, comments.attachments, comments.pinned, comments.created_at, jira_comment_links.jira_comment_id";
const THREAD_FROM: &str =
    "comments LEFT JOIN jira_comment_links ON jira_comment_links.comment_id = comments.id";

fn thread_comment(mut row: Vec<Sql>) -> Read<ThreadComment> {
    let options = stored_options(&json_column(&row[7], "comments.options")?);
    json_column(&row[8], "comments.attachments")?;
    Ok(ThreadComment {
        id: text(take(&mut row, 0), "comments.id")?,
        author_type: text(take(&mut row, 1), "comments.author_type")?,
        author_id: optional_text(take(&mut row, 2), "comments.author_id")?,
        run_id: optional_text(take(&mut row, 3), "comments.run_id")?,
        parent_id: optional_text(take(&mut row, 4), "comments.parent_id")?,
        body: text(take(&mut row, 5), "comments.body")?,
        kind: text(take(&mut row, 6), "comments.kind")?,
        options,
        pinned: js_bool(&row[9]),
        created_at: number(&row[10], "comments.created_at")?,
        jira_comment_id: optional_text(take(&mut row, 11), "jira_comment_links.jira_comment_id")?,
        files: Vec::new(),
    })
}

/// `anchorIn`: where a comment of this item's thread stands, `(id, created_at)`.
fn comment_anchor(
    connection: &Connection,
    item_id: &str,
    comment_id: &str,
) -> Read<Option<(Sql, Sql)>> {
    Ok(all(
        connection,
        "SELECT id, created_at FROM comments WHERE (id = ?1 AND item_id = ?2)",
        &[Sql::Text(comment_id.into()), Sql::Text(item_id.into())],
    )?
    .into_iter()
    .next()
    .map(|mut row| (take(&mut row, 0), take(&mut row, 1))))
}

/// `countCommentsForItem(db, itemId, before)`: how many of the thread are older than `before`.
fn count_older(connection: &Connection, item_id: &str, before: &str) -> Read<i64> {
    let Some((id, created_at)) = comment_anchor(connection, item_id, before)? else {
        return Ok(0);
    };
    let rows = all(
        connection,
        "SELECT count(*) FROM comments WHERE (item_id = ?1 AND (created_at < ?2 OR (created_at = ?3 AND id < ?4)))",
        &[
            Sql::Text(item_id.into()),
            created_at.clone(),
            created_at,
            id,
        ],
    )?;
    match rows.first().and_then(|row| row.first()) {
        Some(Sql::Integer(count)) => Ok(*count),
        _ => Ok(0),
    }
}

/// `listCommentsForItem(db, itemId, window)`, oldest first, each with its files.
fn list_comments(
    connection: &Connection,
    item_id: &str,
    window: &Window,
) -> Read<Vec<ThreadComment>> {
    let narrowed = window.since.is_some()
        || window.pinned_only
        || window.newest.is_some()
        || window.before.is_some()
        || window.from.is_some();
    let mut terms = vec!["comments.item_id = ?".to_owned()];
    let mut parameters = vec![Sql::Text(item_id.into())];
    if narrowed {
        // `olderThan`: nothing is older than a comment that is not in this thread.
        if let Some(before) = &window.before {
            let Some((id, created_at)) = comment_anchor(connection, item_id, before)? else {
                return Ok(Vec::new());
            };
            terms.push(
                "(comments.created_at < ? or (comments.created_at = ? and comments.id < ?))".into(),
            );
            parameters.extend([created_at.clone(), created_at, id]);
        }
        if let Some(from) = &window.from {
            let Some((id, created_at)) = comment_anchor(connection, item_id, from)? else {
                return Ok(Vec::new());
            };
            terms.push(
                "(comments.created_at > ? or (comments.created_at = ? and comments.id >= ?))"
                    .into(),
            );
            parameters.extend([created_at.clone(), created_at, id]);
        }
        if let Some(since) = window.since {
            terms.push("comments.created_at >= ?".into());
            parameters.push(Sql::Integer(since));
        }
        if window.pinned_only {
            terms.push("comments.pinned = 1".into());
        }
    }
    let mut numbered = String::new();
    let mut next = 0;
    for character in terms.join(" and ").chars() {
        if character == '?' {
            next += 1;
            numbered.push_str(&format!("?{next}"));
        } else {
            numbered.push(character);
        }
    }
    let (order, limit) = match window.newest {
        Some(newest) if narrowed => {
            parameters.push(Sql::Integer(newest));
            (
                "comments.created_at DESC, comments.id DESC",
                format!(" LIMIT ?{}", next + 1),
            )
        }
        _ => ("comments.created_at, comments.id", String::new()),
    };
    let mut comments = all(
        connection,
        &format!(
            "SELECT {THREAD_COLUMNS} FROM {THREAD_FROM} WHERE ({numbered}) ORDER BY {order}{limit}"
        ),
        &parameters,
    )?
    .into_iter()
    .map(thread_comment)
    .collect::<Read<Vec<_>>>()?;
    if window.newest.is_some() {
        comments.reverse();
    }
    // `listAttachmentsForComments`: every file of these comments, in one read.
    if !comments.is_empty() {
        let ids: Vec<Sql> = comments
            .iter()
            .map(|comment| Sql::Text(comment.id.clone()))
            .collect();
        let mut by_comment: HashMap<String, Vec<FileRecord>> = HashMap::new();
        for file in files(
            connection,
            &format!("attachments.comment_id in {}", marks(1, ids.len())),
            &ids,
        )? {
            if let Some(comment) = file.comment_id.clone() {
                by_comment.entry(comment).or_default().push(file);
            }
        }
        for comment in &mut comments {
            comment.files = by_comment.remove(&comment.id).unwrap_or_default();
        }
    }
    Ok(comments)
}

/// `currentOutputOf`: the newest output comment, with its files.
fn current_output_of(connection: &Connection, item_id: &str) -> Read<Option<ThreadComment>> {
    let Some(row) = all(
        connection,
        &format!(
            "SELECT {THREAD_COLUMNS} FROM {THREAD_FROM} WHERE (comments.item_id = ?1 and comments.kind = 'output') ORDER BY comments.created_at desc, comments.id desc LIMIT ?2"
        ),
        &[Sql::Text(item_id.into()), Sql::Integer(1)],
    )?
    .into_iter()
    .next() else {
        return Ok(None);
    };
    let mut comment = thread_comment(row)?;
    comment.files = files(
        connection,
        "attachments.comment_id = ?1",
        &[Sql::Text(comment.id.clone())],
    )?;
    Ok(Some(comment))
}

/// `authorName(comment, agentsById)`, read as this machine's person.
fn thread_author_name(comment: &ThreadComment, agents: &HashMap<String, Agent>) -> String {
    match comment.author_type.as_str() {
        "human" => match &comment.author_id {
            None => "you".into(),
            Some(author) if author == LOCAL_PERSON_ID => "you".into(),
            Some(_) => "somebody else".into(),
        },
        "engine" => "EO".into(),
        "module" => "a module".into(),
        _ => match &comment.author_id {
            // `(authorId && …) ?? "unknown agent"`: an empty id is falsy, and not nullish.
            Some(author) if author.is_empty() => String::new(),
            Some(author) => agents
                .get(author)
                .map_or_else(|| "unknown agent".into(), |agent| agent.name.clone()),
            None => "unknown agent".into(),
        },
    }
}

/// `CommentViewSchema`'s author types: any other fails the answer.
fn author_type(kind: &str) -> Read<Value> {
    if ["human", "agent", "engine", "module"].contains(&kind) {
        Ok(json!(kind))
    } else {
        Err(format!("comment author type {kind:?}"))
    }
}

/// `commentViewer`: how one comment of this item is drawn.
struct CommentViewer<'a> {
    agents: &'a HashMap<String, Agent>,
    awaiting: HashSet<String>,
    /// `listAttachmentsForItem`: every file on the item, by id — `(sync error, Jira id)`.
    stored: HashMap<String, (Option<String>, Option<String>)>,
    /// `jiraStateOf(item).key`, truthy.
    keyed: bool,
}

impl CommentViewer<'_> {
    fn new<'a>(connection: &Connection, context: &'a DetailContext) -> Read<CommentViewer<'a>> {
        let item_id = &context.card.id;
        let awaiting = all(
            connection,
            "SELECT comment_mentions.comment_id FROM comment_mentions INNER JOIN comments ON comments.id = comment_mentions.comment_id WHERE (comments.item_id = ?1 AND comment_mentions.target_type = 'human' AND comment_mentions.target_id = ?2 AND comment_mentions.status = 'open')",
            &[Sql::Text(item_id.clone()), Sql::Text(LOCAL_PERSON_ID.into())],
        )?
        .into_iter()
        .map(|mut row| text(take(&mut row, 0), "comment_mentions.comment_id"))
        .collect::<Read<HashSet<_>>>()?;
        let stored = files(
            connection,
            "attachments.item_id = ?1",
            &[Sql::Text(item_id.clone())],
        )?
        .into_iter()
        .map(|file| (file.id, (file.jira_sync_error, file.jira_attachment_id)))
        .collect();
        Ok(CommentViewer {
            agents: &context.agents,
            awaiting,
            stored,
            keyed: jira_key(context.card.extensions.get("jira")).is_some_and(|key| !key.is_empty()),
        })
    }

    fn files(&self, comment: &ThreadComment) -> Vec<Value> {
        comment
            .files
            .iter()
            .filter_map(|file| {
                let comment_id = file.comment_id.as_ref().filter(|id| !id.is_empty())?;
                if file.id.is_empty() || file.item_id.is_empty() {
                    return None;
                }
                let stored = self.stored.get(&file.id);
                let error = stored.and_then(|(error, _)| error.as_ref());
                let linked = stored.and_then(|(_, linked)| linked.as_ref());
                let status = if present(error) {
                    "error"
                } else if present(linked) {
                    "synchronized"
                } else if self.keyed {
                    "pending"
                } else {
                    "local"
                };
                Some(json!({
                    "id": file.id,
                    "itemId": file.item_id,
                    "commentId": comment_id,
                    "kind": file_kind(&file.mime_type),
                    "name": file.name,
                    "mimeType": file.mime_type,
                    "size": file.size,
                    "syncStatus": status,
                    "syncError": error,
                }))
            })
            .collect()
    }

    fn view(&self, comment: &ThreadComment) -> Read<Value> {
        Ok(json!({
            "id": comment.id,
            "authorType": author_type(&comment.author_type)?,
            "authorName": thread_author_name(comment, self.agents),
            "authorRole": match &comment.author_id {
                Some(author) if !author.is_empty() => self.agents.get(author).map(|agent| agent.role.clone()),
                _ => None,
            },
            "runId": comment.run_id,
            "parentId": comment.parent_id,
            "body": comment.body,
            "kind": comment.kind,
            "options": comment.options,
            "attachments": self.files(comment),
            "pinned": comment.pinned,
            "createdAt": comment.created_at,
            "awaitingHuman": self.awaiting.contains(&comment.id),
            "mirroredInJira": comment.jira_comment_id.is_some(),
            "canApprove": false,
        }))
    }
}

/// JavaScript's `\s`.
fn regex_space(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `OPENS_WITH_A_DIFF`: `/^\s*(?:`{3,}|~{3,})diff\b/`.
fn opens_with_a_diff(body: &str) -> bool {
    let rest = body.trim_start_matches(regex_space);
    let fence = match rest.chars().next() {
        Some(fence @ ('`' | '~')) => fence,
        _ => return false,
    };
    let run = rest
        .chars()
        .take_while(|character| *character == fence)
        .count();
    if run < 3 {
        return false;
    }
    // A run of fence characters is taken whole, then given back one at a time; "diff" never
    // starts with one, so only the whole run can be followed by it.
    let Some(after) = rest[run..].strip_prefix("diff") else {
        return false;
    };
    !after
        .chars()
        .next()
        .is_some_and(|next| next.is_ascii_alphanumeric() || next == '_')
}

/// `threadSection`: the thread, or the window of it, and the output lifted above it.
fn thread_section(
    connection: &Connection,
    context: &DetailContext,
    window: Option<&Window>,
) -> Read<(Value, Value)> {
    let viewer = CommentViewer::new(connection, context)?;
    let whole = Window::default();
    let comments = list_comments(connection, &context.card.id, window.unwrap_or(&whole))?;
    let views = comments
        .iter()
        .map(|comment| viewer.view(comment))
        .collect::<Read<Vec<_>>>()?;
    let user = context.step.as_ref().is_some_and(Step::is_user);
    if !user {
        return Ok((Value::Array(views), Value::Null));
    }
    // `outputFor`: the newest output, drawn as the thread draws it.
    let Some(current) = current_output_of(connection, &context.card.id)? else {
        return Ok((Value::Array(views), Value::Null));
    };
    let view = match views.iter().find(|view| view["id"] == json!(current.id)) {
        Some(view) => Some(view.clone()),
        None if window.is_some() => Some(viewer.view(&current)?),
        None => None,
    };
    let format = if !current.files.is_empty() {
        "file"
    } else if opens_with_a_diff(&current.body) {
        "diff"
    } else {
        "text"
    };
    let output = json!({
        "commentId": current.id,
        "body": current.body,
        "format": format,
        "authorName": view.as_ref().map_or_else(|| json!("EO"), |view| view["authorName"].clone()),
        "authorType": author_type(&current.author_type)?,
        "createdAt": current.created_at,
        "attachments": view.as_ref().map_or_else(|| json!([]), |view| view["attachments"].clone()),
        "supersedesCommentId": current.parent_id,
    });
    Ok((Value::Array(views), output))
}

/// `transitionsSection`: every move, oldest first.
fn transitions_section(connection: &Connection, item_id: &str) -> Read<Value> {
    all(
        connection,
        "SELECT id, from_step_id, to_step_id, actor, reason, ts FROM transitions WHERE item_id = ?1 ORDER BY ts ASC, id ASC",
        &[Sql::Text(item_id.into())],
    )?
    .into_iter()
    .map(|mut row| {
        Ok(json!({
            "id": text(take(&mut row, 0), "transitions.id")?,
            "fromStepId": optional_text(take(&mut row, 1), "transitions.from_step_id")?,
            "toStepId": text(take(&mut row, 2), "transitions.to_step_id")?,
            "actor": text(take(&mut row, 3), "transitions.actor")?,
            "reason": optional_text(take(&mut row, 4), "transitions.reason")?,
            "ts": number(&row[5], "transitions.ts")?,
        }))
    })
    .collect::<Read<Vec<_>>>()
    .map(Value::Array)
}

/// `notCheckedOf`: the steps verification skipped for want of a command, by name.
fn not_checked_of(verification: &Value) -> Vec<String> {
    let Some(Value::Array(steps)) = verification.get("steps") else {
        return Vec::new();
    };
    if !verification.is_object() {
        return Vec::new();
    }
    steps
        .iter()
        .filter_map(|step| {
            let Value::Object(step) = step else {
                return None;
            };
            let Some(Value::String(name)) = step.get("name") else {
                return None;
            };
            let legacy = step.get("ok") == Some(&Value::Bool(true))
                && ["test", "lint", "build"].contains(&name.as_str())
                && step.get("detail")
                    == Some(&Value::String(format!(
                        "No {name} command configured — skipped."
                    )));
            (step.get("skipped") == Some(&Value::Bool(true)) || legacy).then(|| name.clone())
        })
        .collect()
}

/// `run.checks ?? []` through `z.array(RunCheckSchema)`, which keeps three keys of each.
fn run_checks(checks: &Value) -> Read<Value> {
    let checks = match checks {
        Value::Null => return Ok(json!([])),
        Value::Array(checks) => checks,
        other => return Err(format!("checks {other}")),
    };
    checks
        .iter()
        .map(|check| match check {
            Value::Object(check) => match (
                check.get("key"),
                check.get("passed"),
                check.get("describes"),
            ) {
                (
                    Some(Value::String(key)),
                    Some(Value::Bool(passed)),
                    Some(Value::String(describes)),
                ) => Ok(json!({ "key": key, "passed": passed, "describes": describes })),
                _ => Err(format!("a check {check:?}")),
            },
            other => Err(format!("a check {other}")),
        })
        .collect::<Read<Vec<_>>>()
        .map(Value::Array)
}

/// A UUID's shape (`UUID` in `modules/runName.ts`), letters of either case.
fn uuid_shaped(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == 5
        && groups.iter().zip([8, 4, 4, 4, 12]).all(|(group, length)| {
            group.len() == length && group.chars().all(|c| c.is_ascii_hexdigit())
        })
}

/// `runActionName(db, run)`: a module's name where `run.action` is its id.
fn run_action_name(
    connection: &Connection,
    agent_id: Option<&String>,
    provider: Option<&String>,
    action: &str,
    step_id: Option<&String>,
) -> Read<String> {
    let module_run = agent_id.is_none()
        && match provider {
            Some(provider) => provider == "module",
            None => uuid_shaped(action),
        };
    if !module_run {
        return Ok(action.to_owned());
    }
    if let Some(mut row) = all(
        connection,
        "SELECT name, manifest FROM modules WHERE id = ?1",
        &[Sql::Text(action.into())],
    )?
    .into_iter()
    .next()
    {
        json_column(&row[1], "modules.manifest")?;
        return text(take(&mut row, 0), "modules.name");
    }
    let step = match step_id {
        Some(step_id) => get_step(connection, step_id)?,
        None => None,
    };
    let step = match step {
        Some(step) => Some(step),
        None => {
            let mut found = None;
            for row in all(
                connection,
                &format!(
                    "SELECT {STEP_COLUMNS} FROM pipeline_steps ORDER BY pipeline_id ASC, position ASC"
                ),
                &[],
            )? {
                let step = live_step(row)?;
                if found.is_none() && step.entry_action.as_deref() == Some(action) {
                    found = Some(step);
                }
            }
            found
        }
    };
    Ok(step.map_or_else(|| "a module".to_owned(), |step| step.name))
}

/// `runsSection`: every run, or the newest few, oldest first, each through `runView`.
fn runs_section(
    connection: &Connection,
    context: &DetailContext,
    newest: Option<i64>,
) -> Read<Value> {
    const COLUMNS: &str = "id, agent_id, action, status, attempt, thread_id, error, tokens_in, tokens_out, cache_read_tokens, cache_write_tokens, turns, turns_scope, cost_cents, started_at, ended_at, verification, checks, result, dispatched_in, provider, step_id";
    let item = Sql::Text(context.card.id.clone());
    let mut rows = match newest {
        None => all(
            connection,
            &format!("SELECT {COLUMNS} FROM runs WHERE item_id = ?1 ORDER BY id ASC"),
            &[item],
        )?,
        Some(newest) => all(
            connection,
            &format!("SELECT {COLUMNS} FROM runs WHERE item_id = ?1 ORDER BY id DESC LIMIT ?2"),
            &[item, Sql::Integer(newest)],
        )?,
    };
    if newest.is_some() {
        rows.reverse();
    }
    let mut views = Vec::with_capacity(rows.len());
    for mut row in rows {
        let verification = json_column(&row[16], "runs.verification")?;
        let checks = json_column(&row[17], "runs.checks")?;
        json_column(&row[18], "runs.result")?;
        json_column(&row[19], "runs.dispatched_in")?;
        let agent_id = optional_text(take(&mut row, 1), "runs.agent_id")?;
        let action = text(take(&mut row, 2), "runs.action")?;
        let provider = optional_text(take(&mut row, 20), "runs.provider")?;
        let step_id = optional_text(take(&mut row, 21), "runs.step_id")?;
        let agent_name = match &agent_id {
            None => "EO".to_owned(),
            Some(agent) => context
                .agents
                .get(agent)
                .map_or_else(|| "unknown agent".to_owned(), |agent| agent.name.clone()),
        };
        let turns_scope = match optional_text(take(&mut row, 12), "runs.turns_scope")? {
            None => Value::Null,
            Some(scope) if scope == "turn" || scope == "session" => json!(scope),
            Some(scope) => return Err(format!("turns scope {scope:?}")),
        };
        let verification_ok = if super::js::truthy(&verification) {
            json!(verification.get("ok").is_some_and(super::js::truthy) && verification.is_object())
        } else {
            Value::Null
        };
        views.push(json!({
            "id": text(take(&mut row, 0), "runs.id")?,
            "agentId": agent_id,
            "agentName": agent_name,
            "action": action,
            "actionName": run_action_name(connection, agent_id.as_ref(), provider.as_ref(), &action, step_id.as_ref())?,
            "status": text(take(&mut row, 3), "runs.status")?,
            "attempt": number(&row[4], "runs.attempt")?,
            "threadId": optional_text(take(&mut row, 5), "runs.thread_id")?,
            "error": optional_text(take(&mut row, 6), "runs.error")?,
            "tokensIn": nullable_number(&row[7], "runs.tokens_in")?,
            "tokensOut": nullable_number(&row[8], "runs.tokens_out")?,
            "cacheReadTokens": nullable_number(&row[9], "runs.cache_read_tokens")?,
            "cacheWriteTokens": nullable_number(&row[10], "runs.cache_write_tokens")?,
            "turns": nullable_number(&row[11], "runs.turns")?,
            "turnsScope": turns_scope,
            "costCents": nullable_number(&row[13], "runs.cost_cents")?,
            "startedAt": nullable_number(&row[14], "runs.started_at")?,
            "endedAt": nullable_number(&row[15], "runs.ended_at")?,
            "verificationOk": verification_ok,
            "verificationNotChecked": not_checked_of(&verification),
            "checks": run_checks(&checks)?,
            "steerable": provider.as_deref().is_some_and(|provider| provider == "claude" || provider == "codex"),
        }));
    }
    Ok(Value::Array(views))
}

/// `listStepsForPipeline`: the current version's steps, in position order.
fn steps_for_pipeline(connection: &Connection, pipeline_id: &str) -> Read<Vec<Step>> {
    all(
        connection,
        &format!(
            "SELECT {STEP_COLUMNS} FROM pipeline_steps WHERE (pipeline_id = ?1 AND retired_version IS NULL) ORDER BY position ASC"
        ),
        &[Sql::Text(pipeline_id.into())],
    )?
    .into_iter()
    .map(live_step)
    .collect()
}

/// `listRoutesForPipeline`, in position order.
fn routes_for_pipeline(connection: &Connection, pipeline_id: &str) -> Read<Vec<Route>> {
    all(
        connection,
        "SELECT id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit FROM step_routes WHERE pipeline_id = ?1 ORDER BY position ASC",
        &[Sql::Text(pipeline_id.into())],
    )?
    .into_iter()
    .map(|mut row| {
        Ok(Route {
            from_step_id: text(take(&mut row, 2), "step_routes.from_step_id")?,
            result_key: text(take(&mut row, 3), "step_routes.result_key")?,
            target: text(take(&mut row, 6), "step_routes.target")?,
            position: stored_number(&row[7]).unwrap_or_default(),
        })
    })
    .collect()
}

/// `graphForItem`: the item's own version's graph, or the live one.
fn graph_for_item(connection: &Connection, card: &Card) -> Read<(Vec<Step>, Vec<Route>)> {
    let Some(pipeline) = &card.pipeline_id else {
        return Ok((Vec::new(), Vec::new()));
    };
    if let Some(graph) = bound_graph(connection, &card.as_item())? {
        return Ok(graph);
    }
    Ok((
        steps_for_pipeline(connection, pipeline)?,
        routes_for_pipeline(connection, pipeline)?,
    ))
}

/// `listStepsElsewhere(db, pipelineId, editingProjectId)`: every step of the other pipelines of
/// the project this one names, or else of the one it is edited in.
fn steps_elsewhere(
    connection: &Connection,
    pipeline_id: &str,
    editing: Option<&str>,
) -> Read<Vec<Step>> {
    let pipeline = all(
        connection,
        &format!(
            "SELECT project_id, {} FROM pipelines WHERE id = ?1",
            super::pipelines::PIPELINE_JSON.join(", ")
        ),
        &[Sql::Text(pipeline_id.into())],
    )?
    .into_iter()
    .next();
    let Some(mut pipeline) = pipeline else {
        return Ok(Vec::new());
    };
    for (index, what) in super::pipelines::PIPELINE_JSON.iter().enumerate() {
        json_column(&pipeline[1 + index], what)?;
    }
    let own = optional_text(take(&mut pipeline, 0), "pipelines.project_id")?;
    let project = own.as_deref().or(editing);
    let mut steps = Vec::new();
    for other in super::pipelines::listed_pipeline_ids(
        connection,
        super::pipelines::PipelineScope::Project(project),
    )? {
        if other != pipeline_id {
            steps.extend(steps_for_pipeline(connection, &other)?);
        }
    }
    Ok(steps)
}

/// `handOffTargets` (`ipc/decisions.ts`): the other pipelines' steps, and on an older version
/// the retired steps of other pipelines its own routes name.
fn hand_off_targets(
    connection: &Connection,
    card: &Card,
    step: &Step,
    routes: &[Route],
) -> Read<Vec<Step>> {
    let mut current = steps_elsewhere(connection, &step.pipeline_id, card.project_id.as_deref())?;
    let Some((bound, _)) = bound_graph(connection, &card.as_item())? else {
        return Ok(current);
    };
    let mut known: HashSet<String> = current
        .iter()
        .chain(bound.iter())
        .map(|candidate| candidate.id.clone())
        .collect();
    for route in routes {
        if known.contains(&route.target)
            || route.target == TERMINAL_TARGET
            || route.target == USER_ATTENTION_TARGET
        {
            continue;
        }
        known.insert(route.target.clone());
        if let Some(target) = get_step(connection, &route.target)?
            && target.pipeline_id != step.pipeline_id
        {
            current.push(target);
        }
    }
    Ok(current)
}

/// `resolveRoute` (`packages/engine/src/routing.ts`) for a result a person may press: the step
/// it lands on, or `None` for a stay or a person's attention.
fn resolve_route<'a>(
    step: &Step,
    steps: &'a [Step],
    routes: &[Route],
    result: &str,
    elsewhere: &'a [Step],
) -> Option<&'a str> {
    let by_position = |a: &f64, b: &f64| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
    let mut outgoing: Vec<&Route> = routes
        .iter()
        .filter(|route| route.from_step_id == step.id)
        .collect();
    outgoing.sort_by(|a, b| by_position(&a.position, &b.position));
    if outgoing.is_empty() {
        let mut later: Vec<&Step> = steps
            .iter()
            .filter(|candidate| candidate.position > step.position)
            .collect();
        later.sort_by(|a, b| by_position(&a.position, &b.position));
        return later.first().map(|next| next.id.as_str());
    }
    let matched = outgoing.iter().find(|route| route.result_key == result)?;
    if matched.target == USER_ATTENTION_TARGET {
        return None;
    }
    if matched.target == TERMINAL_TARGET {
        let mut terminal: Vec<&Step> = steps
            .iter()
            .filter(|candidate| candidate.is_terminal)
            .collect();
        terminal.sort_by(|a, b| by_position(&a.position, &b.position));
        return terminal.first().map(|terminal| terminal.id.as_str());
    }
    steps
        .iter()
        .chain(elsewhere.iter())
        .find(|candidate| candidate.id == matched.target)
        .map(|target| target.id.as_str())
}

/// `decisionsFor`: every result a person's step declares, with the name of where it goes.
fn decisions_for(connection: &Connection, card: &Card, step: Option<&Step>) -> Read<Value> {
    let Some(step) = step.filter(|step| step.is_user()) else {
        return Ok(json!([]));
    };
    let mut decisions = Vec::with_capacity(step.results.len());
    for result in &step.results {
        let key = result
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // `destinationName`, through `resolveDecisionRoute`.
        let (steps, routes) = graph_for_item(connection, card)?;
        let elsewhere = hand_off_targets(connection, card, step, &routes)?;
        let target = match resolve_route(step, &steps, &routes, key, &elsewhere) {
            None => Value::Null,
            Some(stop) => {
                let (steps, routes) = graph_for_item(connection, card)?;
                let elsewhere = hand_off_targets(connection, card, step, &routes)?;
                steps
                    .iter()
                    .chain(elsewhere.iter())
                    .find(|candidate| candidate.id == stop)
                    .map_or(Value::Null, |found| json!(found.name))
            }
        };
        let mut decision = result.clone();
        if let Value::Object(fields) = &mut decision {
            fields.insert("targetName".into(), target);
        }
        decisions.push(decision);
    }
    Ok(Value::Array(decisions))
}

/// `dependsOnSection`: what the item waits for, each with the step it is on.
fn depends_on_section(connection: &Connection, item_id: &str) -> Read<Value> {
    let mut waits = Vec::new();
    for edge in all_edges(connection)? {
        if edge.item_id != item_id {
            continue;
        }
        let Some(dependency) = get_card(connection, &edge.depends_on_id)? else {
            continue;
        };
        let wait_step_name = match (&edge.wait_step_id, edge.wait.as_str()) {
            (Some(stop), "reached") => get_step(connection, stop)?.map(|step| step.name),
            _ => None,
        };
        waits.push(json!({
            "id": dependency.id,
            "key": dependency.key,
            "title": dependency.title,
            "stepId": dependency.step_id,
            "stepName": step_label(connection, &dependency)?,
            "wait": edge.wait,
            "waitStepId": edge.wait_step_id,
            "waitStepName": wait_step_name,
        }));
    }
    Ok(Value::Array(waits))
}

/// `specShapeOf` (`db/repos/itemTypesRepo.ts`): `SpecShapeSchema.safeParse(value)`, its defaults
/// filled in and every key it does not read kept (`z.looseObject`), or `EMPTY_SPEC_SHAPE` where
/// it fails.
pub(crate) fn spec_shape_of(value: &Value) -> Value {
    parsed_spec_shape(value)
        .unwrap_or_else(|| json!({ "type": "object", "properties": {}, "required": [] }))
}

fn parsed_spec_shape(value: &Value) -> Option<Value> {
    let mut shape = value.as_object()?.clone();
    match shape.get("type") {
        None => {
            shape.insert("type".into(), json!("object"));
        }
        Some(Value::String(kind)) if kind == "object" => {}
        Some(_) => return None,
    }
    match shape.get("properties") {
        None => {
            shape.insert("properties".into(), json!({}));
        }
        Some(Value::Object(properties)) => {
            if !properties
                .iter()
                .all(|(name, property)| !name.is_empty() && spec_property(property))
            {
                return None;
            }
        }
        Some(_) => return None,
    }
    match shape.get("required") {
        None => {
            shape.insert("required".into(), json!([]));
        }
        Some(Value::Array(names)) => {
            if !names
                .iter()
                .all(|name| name.as_str().is_some_and(|name| !name.is_empty()))
            {
                return None;
            }
        }
        Some(_) => return None,
    }
    Some(Value::Object(shape))
}

/// `SpecPropertySchema`.
fn spec_property(value: &Value) -> bool {
    let Some(property) = value.as_object() else {
        return false;
    };
    let optional = |key: &str, check: &dyn Fn(&Value) -> bool| property.get(key).is_none_or(check);
    let non_empty = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    property
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|kind| ["string", "number", "boolean", "array"].contains(&kind))
        && optional("items", &|items| {
            items
                .as_object()
                .is_some_and(|items| items.get("type").is_some_and(Value::is_string))
        })
        && optional("enum", &|values| {
            values
                .as_array()
                .is_some_and(|values| !values.is_empty() && values.iter().all(Value::is_string))
        })
        && optional("title", &non_empty)
        && optional("description", &non_empty)
        && ["x-eo-criteria", "x-eo-criteria-offer", "x-eo-added"]
            .iter()
            .all(|key| optional(key, &Value::is_boolean))
}

/// `PipelineGraphSnapshotSchema`, checked as zod checks it: the document is trusted whole or not
/// at all, so one field out of shape anywhere in it sends the item back to the live rows.
pub(crate) mod snapshot {
    use rusqlite::types::Value as Sql;
    use serde_json::{Map, Value};

    use super::{Route, Step};

    /// The version's steps, where the whole document parses.
    pub fn steps(
        steps: &Value,
        routes: &Value,
        entry_step_id: &Sql,
        entry_rules: &Value,
    ) -> Option<Vec<Step>> {
        graph(steps, routes, entry_step_id, entry_rules).map(|(steps, _)| steps)
    }

    /// The version's steps and routes (`graphOf`), where the whole document parses.
    pub fn graph(
        steps: &Value,
        routes: &Value,
        entry_step_id: &Sql,
        entry_rules: &Value,
    ) -> Option<(Vec<Step>, Vec<Route>)> {
        let parsed: Vec<Step> = steps.as_array()?.iter().map(step).collect::<Option<_>>()?;
        let routes = routes.as_array()?;
        let routes_ok = routes.iter().all(route);
        let entry_ok = matches!(entry_step_id, Sql::Null | Sql::Text(_));
        let rules_ok = entry_rules.as_array()?.iter().all(entry_rule);
        if !(routes_ok && entry_ok && rules_ok) {
            return None;
        }
        let routes = routes
            .iter()
            .map(|route| Route {
                from_step_id: string(route.get("fromStepId"))
                    .unwrap_or_default()
                    .to_owned(),
                result_key: string(route.get("resultKey"))
                    .unwrap_or_default()
                    .to_owned(),
                target: string(route.get("target")).unwrap_or_default().to_owned(),
                position: number(route.get("position")).unwrap_or_default(),
            })
            .collect();
        Some((parsed, routes))
    }

    fn number(value: Option<&Value>) -> Option<f64> {
        value?.as_f64()
    }

    /// `.int()`: a safe integer.
    fn int(value: Option<&Value>) -> Option<f64> {
        number(value)
            .filter(|number| number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_991.0)
    }

    fn string(value: Option<&Value>) -> Option<&str> {
        value?.as_str()
    }

    fn non_empty(value: Option<&Value>) -> Option<&str> {
        string(value).filter(|text| !text.is_empty())
    }

    /// `.optional()` of a check: absent passes, anything present must pass it.
    fn optional(value: Option<&Value>, check: impl FnOnce(Option<&Value>) -> bool) -> bool {
        value.is_none() || check(value)
    }

    /// `.nullable().default(…)`: absent and `null` pass.
    fn nullable(value: Option<&Value>, check: impl FnOnce(Option<&Value>) -> bool) -> bool {
        matches!(value, None | Some(Value::Null)) || check(value)
    }

    fn one_of(value: Option<&Value>, words: &[&str]) -> bool {
        string(value).is_some_and(|word| words.contains(&word))
    }

    fn boolean(value: Option<&Value>) -> bool {
        matches!(value, Some(Value::Bool(_)))
    }

    /// `PipelineStepViewSchema.extend({ offBoard, ownerPersonId, ownerGroupId })`.
    fn step(value: &Value) -> Option<Step> {
        let fields = value.as_object()?;
        let get = |key: &str| fields.get(key);
        let id = string(get("id"))?;
        string(get("pipelineId"))?;
        number(get("position"))?;
        string(get("name"))?;
        let kind = string(get("type"))
            .filter(|kind| ["agent", "user", "builtin", "module"].contains(kind))?;
        let checks = nullable(get("agentId"), |value| string(value).is_some())
            && matches!(get("entryAction"), Some(Value::Null | Value::String(_)))
            && matches!(
                get("instructionsSummary"),
                Some(Value::Null | Value::String(_))
            )
            && boolean(get("planMode"))
            && optional(get("workspaceMode"), |value| {
                one_of(value, &["isolated", "read"])
            })
            && nullable(get("workspaceId"), |value| string(value).is_some())
            && optional(get("inputs"), inputs)
            && nullable(get("timeoutMs"), |value| {
                int(value).is_some_and(|number| number > 0.0)
            })
            && nullable(get("watch"), watch)
            && optional(get("results"), results)
            && nullable(get("moduleVersion"), |value| {
                int(value).is_some_and(|number| number > 0.0)
            })
            && nullable(get("brief"), brief)
            && optional(get("offBoard"), boolean)
            && nullable(get("ownerPersonId"), |value| string(value).is_some())
            && nullable(get("ownerGroupId"), |value| string(value).is_some());
        let Some(Value::Bool(is_terminal)) = get("isTerminal") else {
            return None;
        };
        checks.then(|| Step {
            id: id.to_owned(),
            pipeline_id: string(get("pipelineId")).unwrap_or_default().to_owned(),
            name: string(get("name")).unwrap_or_default().to_owned(),
            kind: kind.to_owned(),
            agent_id: string(get("agentId")).map(str::to_owned),
            entry_action: string(get("entryAction")).map(str::to_owned),
            workspace_id: string(get("workspaceId")).map(str::to_owned),
            workspace_mode: string(get("workspaceMode"))
                .unwrap_or("isolated")
                .to_owned(),
            owner_group_id: string(get("ownerGroupId")).map(str::to_owned),
            is_terminal: *is_terminal,
            off_board: get("offBoard") == Some(&Value::Bool(true)),
            watch: get("watch").filter(|watch| !watch.is_null()).cloned(),
            position: number(get("position")).unwrap_or_default(),
            results: get("results")
                .and_then(super::step_results)
                .unwrap_or_default(),
        })
    }

    /// `StepInputsSchema`: names to strings, numbers or booleans.
    fn inputs(value: Option<&Value>) -> bool {
        value.and_then(Value::as_object).is_some_and(|inputs| {
            inputs
                .values()
                .all(|input| matches!(input, Value::String(_) | Value::Number(_) | Value::Bool(_)))
        })
    }

    /// `StepWatchSchema`.
    fn watch(value: Option<&Value>) -> bool {
        value.and_then(Value::as_object).is_some_and(|watch| {
            number(watch.get("everyMinutes")).is_some()
                && optional(watch.get("giveUpAfterHours"), |value| {
                    number(value).is_some()
                })
                && optional(watch.get("neverGivesUp"), boolean)
        })
    }

    /// `z.array(StepResultSchema)`.
    fn results(value: Option<&Value>) -> bool {
        value.and_then(Value::as_array).is_some_and(|results| {
            results.iter().all(|result| {
                result
                    .as_object()
                    .is_some_and(|result: &Map<String, Value>| {
                        non_empty(result.get("key")).is_some()
                            && non_empty(result.get("label")).is_some()
                            && optional(result.get("tone"), |value| {
                                one_of(value, &["success", "warning", "info", "danger"])
                            })
                            && optional(result.get("requiresComment"), boolean)
                    })
            })
        })
    }

    /// `StepBriefSchema`: a list of parts, each told apart by `show`.
    fn brief(value: Option<&Value>) -> bool {
        value.and_then(Value::as_array).is_some_and(|parts| {
            parts.iter().all(|part| {
                part.as_object()
                    .is_some_and(|part| match string(part.get("show")) {
                        Some("output") => non_empty(part.get("step")).is_some(),
                        Some("comment") => {
                            optional(part.get("kind"), |value| non_empty(value).is_some())
                                && optional(part.get("role"), |value| non_empty(value).is_some())
                        }
                        Some("field") => non_empty(part.get("field")).is_some(),
                        _ => false,
                    })
            })
        })
    }

    /// `StepRouteViewSchema`.
    fn route(value: &Value) -> bool {
        value.as_object().is_some_and(|route| {
            [
                "id",
                "pipelineId",
                "fromStepId",
                "resultKey",
                "label",
                "target",
            ]
            .iter()
            .all(|key| string(route.get(*key)).is_some())
                && one_of(route.get("tone"), &["success", "warning", "info", "danger"])
                && number(route.get("position")).is_some()
                && nullable(route.get("traversalLimit"), |value| {
                    int(value).is_some_and(|number| number >= 1.0)
                })
        })
    }

    /// `EntryRuleSchema`.
    fn entry_rule(value: &Value) -> bool {
        value.as_object().is_some_and(|rule| {
            non_empty(rule.get("kind")).is_some()
                && optional(rule.get("field"), |value| non_empty(value).is_some())
                && optional(rule.get("module"), |value| non_empty(value).is_some())
                && optional(rule.get("moduleVersion"), |value| {
                    int(value).is_some_and(|number| number > 0.0)
                })
                && optional(rule.get("timeoutMs"), |value| {
                    int(value).is_some_and(|number| number > 0.0)
                })
                && optional(rule.get("types"), |value| {
                    value.and_then(Value::as_array).is_some_and(|types| {
                        !types.is_empty()
                            && types.iter().all(|kind| non_empty(Some(kind)).is_some())
                    })
                })
                && optional(rule.get("message"), |value| non_empty(value).is_some())
        })
    }
}

// ── What a module reads (`ctx.items()`, `ctx.itemByKey()`) ─────────

/// `MODULE_ITEMS_PAGE_MAX`, `MODULE_ITEMS_PAGE_DEFAULT` (`modules/moduleItemRead.ts`).
const MODULE_ITEMS_PAGE_MAX: f64 = 500.0;
const MODULE_ITEMS_PAGE_DEFAULT: f64 = 100.0;

/// zod's name for what it was given, as its `received …` says it.
fn zod_received(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// `z.number().int()` with a floor and an optional ceiling: the first issue, as zod 4 words it.
fn int_issue(value: &Value, min: f64, max: Option<f64>) -> Option<String> {
    let Value::Number(number) = value else {
        return Some(format!(
            "Invalid input: expected number, received {}",
            zod_received(value)
        ));
    };
    let x = number.as_f64().unwrap_or(f64::NAN);
    if !x.is_finite() || x.fract() != 0.0 {
        return Some("Invalid input: expected int, received number".into());
    }
    if x > 9_007_199_254_740_991.0 {
        return Some("Too big: expected int to be <=9007199254740991".into());
    }
    if x < -9_007_199_254_740_991.0 {
        return Some("Too small: expected int to be >=-9007199254740991".into());
    }
    if x < min {
        return Some(format!(
            "Too small: expected number to be >={}",
            super::js::number(min)
        ));
    }
    match max {
        Some(max) if x > max => Some(format!(
            "Too big: expected number to be <={}",
            super::js::number(max)
        )),
        _ => None,
    }
}

/// `ModuleItemsFilterSchema.safeParse(filter ?? {})`: `items_list`'s filters, strict, and the
/// page; the filters and the page, or the first issue as `path: message`.
fn module_items_filter(filter: &Value) -> Result<(Filters, f64, f64), String> {
    let empty = Map::new();
    let fields = match filter {
        Value::Null => &empty,
        Value::Object(fields) => fields,
        other => {
            return Err(format!(
                "Invalid input: expected object, received {}",
                zod_received(other)
            ));
        }
    };
    let mut filters = Filters::default();
    let text = |key: &str| -> Result<Option<String>, String> {
        match fields.get(key) {
            None => Ok(None),
            Some(Value::String(text)) if text.is_empty() => Err(format!(
                "{key}: Too small: expected string to have >=1 characters"
            )),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(other) => Err(format!(
                "{key}: Invalid input: expected string, received {}",
                zod_received(other)
            )),
        }
    };
    filters.step_id = text("stepId")?;
    filters.step_name = text("stepName")?;
    filters.pipeline_id = text("pipelineId")?;
    filters.kind = text("type")?;
    filters.parent_key = text("parentKey")?;
    filters.keys = match fields.get("keys") {
        None => None,
        Some(Value::Array(entries)) => {
            let mut keys = Vec::with_capacity(entries.len());
            for (index, entry) in entries.iter().enumerate() {
                match entry {
                    Value::String(key) if key.is_empty() => {
                        return Err(format!(
                            "keys.{index}: Too small: expected string to have >=1 characters"
                        ));
                    }
                    Value::String(key) => keys.push(key.clone()),
                    other => {
                        return Err(format!(
                            "keys.{index}: Invalid input: expected string, received {}",
                            zod_received(other)
                        ));
                    }
                }
            }
            if entries.is_empty() {
                return Err("keys: Too small: expected array to have >=1 items".into());
            }
            if entries.len() > 1000 {
                return Err("keys: Too big: expected array to have <=1000 items".into());
            }
            Some(keys)
        }
        Some(other) => {
            return Err(format!(
                "keys: Invalid input: expected array, received {}",
                zod_received(other)
            ));
        }
    };
    filters.text = text("text")?;
    let int = |key: &str, min: f64, max: Option<f64>| -> Result<Option<f64>, String> {
        match fields.get(key) {
            None => Ok(None),
            Some(value) => match int_issue(value, min, max) {
                Some(issue) => Err(format!("{key}: {issue}")),
                None => Ok(value.as_f64()),
            },
        }
    };
    filters.created_since = int("createdSince", 0.0, None)?;
    filters.updated_since = int("updatedSince", 0.0, None)?;
    filters.at_terminal_step = match fields.get("atTerminalStep") {
        None => None,
        Some(Value::Bool(flag)) => Some(*flag),
        Some(other) => {
            return Err(format!(
                "atTerminalStep: Invalid input: expected boolean, received {}",
                zod_received(other)
            ));
        }
    };
    let offset = int("offset", 0.0, None)?.unwrap_or(0.0);
    let limit =
        int("limit", 1.0, Some(MODULE_ITEMS_PAGE_MAX))?.unwrap_or(MODULE_ITEMS_PAGE_DEFAULT);
    const KNOWN: [&str; 12] = [
        "stepId",
        "stepName",
        "pipelineId",
        "type",
        "parentKey",
        "keys",
        "text",
        "createdSince",
        "updatedSince",
        "atTerminalStep",
        "offset",
        "limit",
    ];
    let unknown: Vec<String> = fields
        .keys()
        .filter(|key| !KNOWN.contains(&key.as_str()))
        .map(|key| Value::String(key.clone()).to_string())
        .collect();
    match unknown.len() {
        0 => Ok((filters, offset, limit)),
        1 => Err(format!("Unrecognized key: {}", unknown[0])),
        _ => Err(format!("Unrecognized keys: {}", unknown.join(", "))),
    }
}

/// The step name and parent key `summarise` gives each listed row, of the rows a board read
/// keeps (none on an off-board step), in the order it read them.
fn summary_names(
    connection: &Connection,
    rows: &[Card],
) -> Read<Vec<(Card, String, Option<String>)>> {
    let live = live_steps(connection)?;
    let off_board: HashSet<&String> = live
        .values()
        .filter(|step| step.off_board)
        .map(|step| &step.id)
        .collect();
    let cards: Vec<&Card> = rows
        .iter()
        .filter(|card| {
            card.step_id
                .as_ref()
                .is_none_or(|step| !off_board.contains(step))
        })
        .collect();
    let items: Vec<Item> = cards.iter().map(|card| card.as_item()).collect();
    let bound = steps_by_item_version(connection, &items)?;
    let mut live_stories: Option<HashMap<String, Vec<Card>>> = None;
    let mut named = Vec::with_capacity(cards.len());
    for card in cards {
        let step_name = match &card.step_id {
            Some(step_id) => {
                let step = bound.get(&card.id).or_else(|| live.get(step_id)).cloned();
                let named = match step {
                    Some(step) => Some(step.name),
                    None => step_for_item(connection, &card.as_item())?.map(|step| step.name),
                };
                named.unwrap_or_else(|| step_id.clone())
            }
            None => {
                if live_stories.is_none() {
                    let mut by_parent: HashMap<String, Vec<Card>> = HashMap::new();
                    for story in live_cards(connection)? {
                        if let Some(parent) = &story.parent_id {
                            by_parent.entry(parent.clone()).or_default().push(story);
                        }
                    }
                    live_stories = Some(by_parent);
                }
                let stories = live_stories
                    .as_ref()
                    .and_then(|by_parent| by_parent.get(&card.id).cloned())
                    .unwrap_or_default();
                let progress = feature_progress(connection, &card.id, &stories, &live)?;
                if progress.1 == 0 {
                    "No stories yet".to_owned()
                } else if feature_done(progress) {
                    "Done".to_owned()
                } else {
                    format!("{} of {} done", progress.0, progress.1)
                }
            }
        };
        let parent = match &card.parent_id {
            None => None,
            Some(parent) => get_card(connection, parent)?.map(|parent| parent.key),
        };
        named.push((card.clone(), step_name, parent));
    }
    Ok(named)
}

/// `moduleItemReader(db).items(projectId, filter)`: `{ items: page }` of one project's items as
/// `items_list` narrows them (`moduleItemSummaries`), oldest first, or `{ refused }` saying why
/// the filter could not be read.
pub(crate) fn module_item_page(
    connection: &Connection,
    project: Option<&str>,
    filter: &Value,
) -> Read<Value> {
    let (filters, offset, limit) = match module_items_filter(filter) {
        Ok(read) => read,
        Err(issue) => {
            return Ok(json!({
                "refused": format!("ctx.items() could not read that filter — {issue}.")
            }));
        }
    };
    let names: HashMap<String, String> = all(
        connection,
        "SELECT id, name FROM pipelines WHERE trial_at IS NULL",
        &[],
    )?
    .into_iter()
    .map(|mut row| {
        Ok((
            text(take(&mut row, 0), "pipelines.id")?,
            text(take(&mut row, 1), "pipelines.name")?,
        ))
    })
    .collect::<Read<_>>()?;
    let rows = shown(
        connection,
        items_for_project(connection, project, &filters)?,
        true,
    )?;
    let mut listed = summary_names(connection, &rows)?;
    listed.sort_by(|(a, ..), (b, ..)| super::js::utf16_cmp(&a.id, &b.id));
    let total = listed.len();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (start, end) = (
        offset.min(1e15) as usize,
        (offset + limit).min(1e15) as usize,
    );
    let items: Vec<Value> = listed
        .iter()
        .skip(start)
        .take(end.saturating_sub(start))
        .map(|(card, step_name, parent_key)| {
            json!({
                "key": card.key,
                "title": card.title,
                "type": card.kind,
                "pipelineName": card.pipeline_id.as_ref().and_then(|id| names.get(id)),
                "stepName": step_name,
                "parentKey": parent_key,
            })
        })
        .collect();
    Ok(json!({
        "items": {
            "items": items,
            "total": total,
            "nextOffset": if end < total { Some(end) } else { None },
        }
    }))
}

/// `specFields(type.specShape)` as a module is told them: `{ name, kind, required }`.
fn module_fields(spec_shape: &Value) -> Vec<Value> {
    let shape = spec_shape_of(spec_shape);
    let required: Vec<&str> = shape["required"]
        .as_array()
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    shape["properties"]
        .as_object()
        .map(|properties| {
            properties
                .iter()
                .map(|(name, property)| {
                    let kind = match property["type"].as_str() {
                        Some("array") => json!("string list"),
                        _ => property["type"].clone(),
                    };
                    json!({ "name": name, "kind": kind, "required": required.contains(&name.as_str()) })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `relation(related)` as `moduleItemView` shows one related item — its key, title, type, the
/// step it stands on and whether it is finished — for the item with this id, or `None` where it is
/// not here (W8 LA-1: the container an item is filed under, as the creation door's checks see it).
pub(crate) fn module_relation(connection: &Connection, id: &str) -> Read<Option<Value>> {
    let Some(related) = get_card(connection, id)? else {
        return Ok(None);
    };
    let live = live_steps(connection)?;
    let done = if related.step_id.is_some() {
        finished_ids(connection, &[&related], &live)?.contains(&related.id)
    } else {
        let stories = live_cards(connection)?;
        feature_done(feature_progress(connection, &related.id, &stories, &live)?)
    };
    Ok(Some(json!({
        "key": related.key,
        "title": related.title,
        "type": related.kind,
        "stepName": step_label(connection, &related)?,
        "finished": done,
    })))
}

/// What `moduleItemView` is given by the caller rather than reading: the branch the item's pull
/// request targets (the developer pack's `pullRequestTargetBranch`) and who it asks to review.
pub(crate) struct ModuleItemExtras {
    pub(crate) target_branch: Value,
    pub(crate) pull_request_reviewers: Value,
}

/// `moduleItemView(db, getItemByKey(db, key), targetBranch)`: everything EO holds about the item
/// a key names, as `ctx.itemByKey()` reads it, or `None` where no item has the key.
pub(crate) fn module_item_view(
    connection: &Connection,
    key: &str,
    extras: impl FnOnce(&Connection, &str) -> Read<ModuleItemExtras>,
) -> Read<Option<Value>> {
    let Some(card) = cards_where(
        connection,
        " WHERE items.key = ?1",
        &[Sql::Text(key.into())],
    )?
    .into_iter()
    .next() else {
        return Ok(None);
    };
    let extras = extras(connection, &card.id)?;
    let agents = agent_index(connection)?;
    let live = live_steps(connection)?;
    let item = card.as_item();
    let step = step_for_item(connection, &item)?;
    let fields = match all(
        connection,
        "SELECT spec_shape FROM item_types WHERE id = ?1",
        &[Sql::Text(card.type_id.clone())],
    )?
    .into_iter()
    .next()
    {
        None => Vec::new(),
        Some(row) => module_fields(&json_column(&row[0], "item_types.spec_shape")?),
    };
    let mut extensions = Map::new();
    for mut row in all(
        connection,
        "SELECT extension, data FROM item_extensions WHERE item_id = ?1",
        &[Sql::Text(card.id.clone())],
    )? {
        let data = json_column(&row[1], "item_extensions.data")?;
        extensions.insert(text(take(&mut row, 0), "item_extensions.extension")?, data);
    }
    let git = git_state(extensions.get("git"));

    let edges = all_edges(connection)?;
    let parent = match &card.parent_id {
        None => None,
        Some(parent) => get_card(connection, parent)?,
    };
    let children = cards_where(
        connection,
        " WHERE items.parent_id = ?1",
        &[Sql::Text(card.id.clone())],
    )?;
    let mut outgoing: Vec<(&Edge, Card)> = Vec::new();
    for edge in edges.iter().filter(|edge| edge.item_id == card.id) {
        if let Some(other) = get_card(connection, &edge.depends_on_id)? {
            outgoing.push((edge, other));
        }
    }
    let mut depended_on_by = Vec::new();
    for edge in edges.iter().filter(|edge| edge.depends_on_id == card.id) {
        if let Some(other) = get_card(connection, &edge.item_id)? {
            depended_on_by.push(other);
        }
    }
    let mut judged: Vec<&Card> = parent.iter().collect();
    judged.extend(children.iter());
    judged.extend(outgoing.iter().map(|(_, other)| other));
    judged.extend(depended_on_by.iter());
    let finished = finished_ids(connection, &judged, &live)?;
    let mut stories: Option<Vec<Card>> = None;
    let mut relation = |related: &Card| -> Read<Value> {
        let done = if related.step_id.is_some() {
            finished.contains(&related.id)
        } else {
            if stories.is_none() {
                stories = Some(live_cards(connection)?);
            }
            feature_done(feature_progress(
                connection,
                &related.id,
                stories.as_deref().unwrap_or_default(),
                &live,
            )?)
        };
        Ok(json!({
            "key": related.key,
            "title": related.title,
            "type": related.kind,
            "stepName": step_label(connection, related)?,
            "finished": done,
        }))
    };

    let mut comments = Vec::new();
    for mut row in all(
        connection,
        "SELECT comments.id, comments.parent_id, comments.author_type, comments.author_id, comments.kind, comments.body, comments.pinned, comments.created_at \
         FROM comments WHERE comments.item_id = ?1 ORDER BY comments.created_at, comments.id",
        &[Sql::Text(card.id.clone())],
    )? {
        let author_id = optional_text(take(&mut row, 3), "comments.author_id")?;
        let name = author_id
            .and_then(|id| agents.get(&id))
            .map(|agent| agent.name.clone())
            .filter(|name| !name.is_empty());
        comments.push(json!({
            "id": text(take(&mut row, 0), "comments.id")?,
            "parentId": optional_text(take(&mut row, 1), "comments.parent_id")?,
            "author": { "type": text(take(&mut row, 2), "comments.author_type")?, "name": name },
            "kind": text(take(&mut row, 4), "comments.kind")?,
            "body": text(take(&mut row, 5), "comments.body")?,
            "pinned": js_bool(&row[6]),
            "createdAt": stored_js(&row[7]),
        }));
    }
    let created_by = match all(
        connection,
        "SELECT created_by FROM items WHERE id = ?1",
        &[Sql::Text(card.id.clone())],
    )?
    .into_iter()
    .next()
    .and_then(|mut row| {
        optional_text(take(&mut row, 0), "items.created_by")
            .ok()
            .flatten()
    }) {
        None => Value::Null,
        Some(id) => get_person(connection, &id)?.map_or(Value::Null, |person| json!(person.name)),
    };
    let pipeline = match &card.pipeline_id {
        None => Value::Null,
        Some(id) => all(
            connection,
            "SELECT id, name FROM pipelines WHERE id = ?1",
            &[Sql::Text(id.clone())],
        )?
        .into_iter()
        .next()
        .map_or(
            Value::Null,
            |row| json!({ "id": stored_js(&row[0]), "name": stored_js(&row[1]) }),
        ),
    };
    let step_view = step.as_ref().map_or(Value::Null, |step| {
        let agent = step.agent_id.as_ref().filter(|_| step.kind == "agent");
        json!({
            "id": step.id,
            "name": step.name,
            "kind": step.kind,
            "ownerRole": agent.and_then(|id| agents.get(id)).map(|agent| agent.role.clone()),
            "agentId": agent,
        })
    });
    let version = match &card.version_id {
        None => Value::Null,
        Some(id) => all(
            connection,
            "SELECT id, number FROM pipeline_versions WHERE id = ?1",
            &[Sql::Text(id.clone())],
        )?
        .into_iter()
        .next()
        .map_or(
            Value::Null,
            |row| json!({ "id": stored_js(&row[0]), "number": stored_js(&row[1]) }),
        ),
    };
    let attachments: Vec<Value> = all(
        connection,
        "SELECT id, name, mime_type, size, comment_id, created_at FROM attachments WHERE item_id = ?1 ORDER BY created_at, id",
        &[Sql::Text(card.id.clone())],
    )?
    .into_iter()
    .map(|row| {
        json!({
            "id": stored_js(&row[0]),
            "name": stored_js(&row[1]),
            "mimeType": stored_js(&row[2]),
            "size": stored_js(&row[3]),
            "commentId": stored_js(&row[4]),
            "createdAt": stored_js(&row[5]),
        })
    })
    .collect();

    let parent_view = match &parent {
        None => Value::Null,
        Some(parent) => relation(parent)?,
    };
    let children_view = children
        .iter()
        .map(&mut relation)
        .collect::<Read<Vec<_>>>()?;
    let mut depends_on = Vec::with_capacity(outgoing.len());
    for (edge, other) in &outgoing {
        let mut entry = relation(other)?;
        let wait_step = match (&edge.wait_step_id, edge.wait.as_str()) {
            (Some(stop), "reached") => {
                get_step(connection, stop)?.map_or(Value::Null, |step| json!(step.name))
            }
            _ => Value::Null,
        };
        if let Some(fields) = entry.as_object_mut() {
            fields.insert("wait".into(), json!(edge.wait));
            fields.insert("waitStep".into(), wait_step);
        }
        depends_on.push(entry);
    }
    let depended_view = depended_on_by
        .iter()
        .map(&mut relation)
        .collect::<Read<Vec<_>>>()?;

    Ok(Some(json!({
        "id": card.id,
        "key": card.key,
        "type": card.kind,
        "title": card.title,
        "body": card.body,
        "parentKey": parent.as_ref().map(|parent| parent.key.clone()),
        "branch": git["branch"],
        "prUrl": git["pullRequest"],
        "jiraKey": jira_key(extensions.get("jira")),
        "createdAt": card.created_at,
        "updatedAt": card.updated_at,
        "comments": comments,
        "spec": if card.spec.is_null() { json!({}) } else { card.spec.clone() },
        "fields": fields,
        "priority": card.priority,
        "heldAt": card.held_at,
        "archivedAt": card.archived_at,
        "trial": card.trial,
        "createdBy": created_by,
        "pipeline": pipeline,
        "step": step_view,
        "pipelineVersion": version,
        "git": {
            "branch": git["branch"],
            "baseBranch": git["baseBranch"],
            "namedBranch": git["namedBranch"],
            "attachedAt": git["attachedAt"],
            "pullRequest": git["pullRequest"],
            "reference": git["reference"],
            "targetBranch": extras.target_branch,
            "reviewers": git["reviewers"],
            "pullRequestReviewers": extras.pull_request_reviewers,
        },
        "extensions": Value::Object(extensions),
        "parent": parent_view,
        "children": children_view,
        "dependsOn": depends_on,
        "dependedOnBy": depended_view,
        "attachments": attachments,
    })))
}

// ── W8 C2: the reads of `domainQueries.ts` the core answers ─────────

/// `items:earlierComments`'s payload: `{ itemId, before, limit }`, `limit` defaulted.
pub(crate) struct EarlierComments {
    item_id: String,
    before: String,
    limit: i64,
}

/// `z.object({ itemId: z.string(), before: z.string(), limit:
/// z.number().int().positive().max(500).default(ITEM_COMMENTS_PAGE) })`.
pub(crate) fn earlier_comments_payload(
    payload: Option<&Value>,
) -> Result<EarlierComments, Vec<String>> {
    let Some(Value::Object(fields)) = payload else {
        return Err(expected_object(payload));
    };
    let mut issues = Vec::new();
    let item_id = required_string(fields, "itemId", &mut issues);
    let before = required_string(fields, "before", &mut issues);
    let limit = optional_int(
        fields.get("limit"),
        &[Bound::Positive, Bound::AtMost(500)],
        &mut issues,
    );
    if issues.is_empty() {
        Ok(EarlierComments {
            item_id,
            before,
            limit: limit.unwrap_or(ITEM_COMMENTS_PAGE),
        })
    } else {
        Err(issues)
    }
}

/// `getEarlierItemComments`: the newest `limit` before `before`, drawn as the thread is, and how
/// many are older still. A deleted item, or a `before` not in its thread, is an empty page.
pub(crate) fn earlier_comments(connection: &Connection, asked: &EarlierComments) -> Read<Value> {
    let Some(context) = detail_context(connection, &asked.item_id)? else {
        return Ok(json!({ "comments": [], "earlier": 0 }));
    };
    let viewer = CommentViewer::new(connection, &context)?;
    let window = Window {
        before: Some(asked.before.clone()),
        newest: Some(asked.limit),
        ..Window::default()
    };
    let page = list_comments(connection, &context.card.id, &window)?
        .iter()
        .map(|comment| viewer.view(comment))
        .collect::<Read<Vec<_>>>()?;
    let earlier = match page.first().and_then(|first| first["id"].as_str()) {
        None => 0,
        Some(oldest) => count_older(connection, &context.card.id, oldest)?,
    };
    Ok(json!({ "comments": page, "earlier": earlier }))
}

/// `z.object({ itemId: z.string() })`, for `items:waitSteps`.
pub(crate) fn wait_steps_payload(payload: Option<&Value>) -> Result<String, Vec<String>> {
    item_id_payload(payload)
}

/// `listWaitSteps`: every step of the item's current pipeline but the terminal ones, in
/// pipeline order; none for an item on no pipeline, or one that is gone.
pub(crate) fn wait_steps(connection: &Connection, item_id: &str) -> Read<Value> {
    let pipeline = get_item(connection, item_id)?.and_then(|item| item.pipeline_id);
    let steps = match pipeline {
        None => Vec::new(),
        Some(pipeline) => steps_for_pipeline(connection, &pipeline)?
            .into_iter()
            .filter(|step| !step.is_terminal)
            .map(|step| json!({ "id": step.id, "name": step.name }))
            .collect(),
    };
    Ok(json!({ "steps": steps }))
}

/// Who `mentions:open` was asked by.
pub(crate) struct ActingOnly(Acting);

/// `z.object({ ...ACTING_DEVICE }).default({})`.
pub(crate) fn acting_payload(payload: Option<&Value>) -> Result<ActingOnly, Vec<String>> {
    match payload {
        None => Ok(ActingOnly(Acting::Absent)),
        Some(Value::Object(fields)) => {
            // The same field `inbox:list` reads, and nothing else.
            let mut only = Map::new();
            if let Some(acting) = fields.get("actingDeviceId") {
                only.insert("actingDeviceId".into(), acting.clone());
            }
            inbox_payload(Some(&Value::Object(only))).map(|inbox| ActingOnly(inbox.acting))
        }
        other => Err(expected_object(other)),
    }
}

/// `openMentionsCommand` (`listOpenMentions`): every open mention of a human on a project the
/// caller may see, newest first, each with its project, and none on an archived project.
pub(crate) fn open_mentions_list(connection: &Connection, acting: &ActingOnly) -> Read<Value> {
    let caller = acting_caller(connection, &acting.0)?;
    let reader = if caller.served {
        caller.person.as_ref().map(|person| person.id.clone())
    } else {
        None
    };
    let allowed = visible_project_ids(connection, &caller)?;
    let mut project_names = HashMap::new();
    for mut row in all(
        connection,
        "SELECT id, name FROM projects ORDER BY created_at ASC",
        &[],
    )? {
        project_names.insert(
            text(take(&mut row, 0), "projects.id")?,
            text(take(&mut row, 1), "projects.name")?,
        );
    }
    let archived = on_archived_projects(connection)?;
    let agents = agent_names(connection)?;
    let people_list = list_people(connection)?;
    let solo = people_list.len() <= 1;
    let people: HashMap<String, Person> = people_list
        .into_iter()
        .map(|person| (person.id.clone(), person))
        .collect();
    let mut mentions = Vec::new();
    for comment in open_mentions_whose(connection, Whose::Anybody)? {
        let Some(item) = get_item(connection, &comment.item_id)? else {
            continue;
        };
        let project_id = all(
            connection,
            "SELECT project_id FROM items WHERE id = ?1",
            &[Sql::Text(item.id.clone())],
        )?
        .into_iter()
        .next()
        .map(|mut row| optional_text(take(&mut row, 0), "items.project_id"))
        .transpose()?
        .flatten();
        let in_scope = !archived.contains(&item.id)
            && match &allowed {
                None => true,
                Some(allowed) => project_id
                    .as_ref()
                    .is_some_and(|project| allowed.contains(project)),
            };
        if item.held || item.trial || !in_scope {
            continue;
        }
        let blocking = blocking(connection, &item.id)?;
        let reader = match &reader {
            Some(reader) => Who::Id(reader.clone()),
            None => viewer_for(connection, &item.id)?,
        };
        let step = step_for_item(connection, &item)?;
        mentions.push(json!({
            "commentId": comment.id,
            "itemId": item.id,
            "itemKey": item.key,
            "itemTitle": item.title,
            "itemTypeLabel": item.type_label,
            "itemState": item.step_id,
            "authorName": author_name(&comment, &agents, &people, &reader),
            "body": comment.body,
            "kind": comment.kind,
            "options": comment.options,
            "createdAt": number(&comment.created_at, "comments.created_at")?,
            "blocking": blocking,
            "waitingOn": waiting_on(&item, step.as_ref(), &people, solo, &reader),
            "preview": item.preview,
            "projectId": project_id,
            "projectName": project_id.as_ref().and_then(|project| project_names.get(project)),
        }));
    }
    Ok(json!({ "mentions": mentions }))
}

#[cfg(test)]
mod module_reads_tests {
    use super::*;

    /// `ModuleItemsFilterSchema.safeParse(filter ?? {})`'s first issue, as zod 4.6 gave it for
    /// each of these (run against the schema in `modules/moduleItemRead.ts`).
    #[test]
    fn a_filter_is_refused_for_the_issue_zod_finds_first() {
        let cases: [(&str, Option<&str>); 29] = [
            (
                r#"{"stepId":""}"#,
                Some(r#"stepId: Too small: expected string to have >=1 characters"#),
            ),
            (
                r#"{"stepId":3}"#,
                Some(r#"stepId: Invalid input: expected string, received number"#),
            ),
            (
                r#"{"keys":[]}"#,
                Some(r#"keys: Too small: expected array to have >=1 items"#),
            ),
            (
                r#"{"keys":["a",""]}"#,
                Some(r#"keys.1: Too small: expected string to have >=1 characters"#),
            ),
            (
                r#"{"keys":"x"}"#,
                Some(r#"keys: Invalid input: expected array, received string"#),
            ),
            (
                r#"{"keys":[1]}"#,
                Some(r#"keys.0: Invalid input: expected string, received number"#),
            ),
            (
                r#"{"createdSince":-1}"#,
                Some(r#"createdSince: Too small: expected number to be >=0"#),
            ),
            (
                r#"{"createdSince":1.5}"#,
                Some(r#"createdSince: Invalid input: expected int, received number"#),
            ),
            (
                r#"{"createdSince":"x"}"#,
                Some(r#"createdSince: Invalid input: expected number, received string"#),
            ),
            (
                r#"{"createdSince":-1.5}"#,
                Some(r#"createdSince: Invalid input: expected int, received number"#),
            ),
            (
                r#"{"atTerminalStep":"yes"}"#,
                Some(r#"atTerminalStep: Invalid input: expected boolean, received string"#),
            ),
            (
                r#"{"offset":-1}"#,
                Some(r#"offset: Too small: expected number to be >=0"#),
            ),
            (
                r#"{"limit":0}"#,
                Some(r#"limit: Too small: expected number to be >=1"#),
            ),
            (
                r#"{"limit":501}"#,
                Some(r#"limit: Too big: expected number to be <=500"#),
            ),
            (
                r#"{"limit":2.5}"#,
                Some(r#"limit: Invalid input: expected int, received number"#),
            ),
            (r#"{"foo":1}"#, Some(r#"Unrecognized key: "foo""#)),
            (
                r#"{"foo":1,"bar":2}"#,
                Some(r#"Unrecognized keys: "foo", "bar""#),
            ),
            (
                r#"{"foo":1,"stepId":""}"#,
                Some(r#"stepId: Too small: expected string to have >=1 characters"#),
            ),
            (
                r#""x""#,
                Some(r#"Invalid input: expected object, received string"#),
            ),
            (
                r#"[1]"#,
                Some(r#"Invalid input: expected object, received array"#),
            ),
            (
                r#"5"#,
                Some(r#"Invalid input: expected object, received number"#),
            ),
            (
                r#"true"#,
                Some(r#"Invalid input: expected object, received boolean"#),
            ),
            (
                r#"{"keys":[""]}"#,
                Some(r#"keys.0: Too small: expected string to have >=1 characters"#),
            ),
            (
                r#"{"stepName":null}"#,
                Some(r#"stepName: Invalid input: expected string, received null"#),
            ),
            (
                r#"{"text":""}"#,
                Some(r#"text: Too small: expected string to have >=1 characters"#),
            ),
            (
                r#"{"limit":null}"#,
                Some(r#"limit: Invalid input: expected number, received null"#),
            ),
            (
                r#"{"offset":1e+300}"#,
                Some(r#"offset: Too big: expected int to be <=9007199254740991"#),
            ),
            (
                r#"{"limit":500,"offset":0,"atTerminalStep":false,"keys":["A"]}"#,
                None,
            ),
            (r#"null"#, None),
        ];
        for (filter, expected) in cases {
            let filter: Value = serde_json::from_str(filter).unwrap_or(Value::Null);
            assert_eq!(
                module_items_filter(&filter).err().as_deref(),
                expected,
                "{filter}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_javascript_reads_them() {
        assert_eq!(js_text_number(" 1 "), 1.0);
        assert_eq!(js_text_number("0x1"), 1.0);
        assert_eq!(js_text_number("1e0"), 1.0);
        assert_eq!(js_text_number(""), 0.0);
        assert!(js_text_number("inf").is_nan());
        assert!(js_text_number("x").is_nan());
        assert_eq!(js_text_number("-Infinity"), f64::NEG_INFINITY);
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(0.499_999_999_999_999_94), 0.0);
        assert_eq!(js_number(-0.0), json!(0));
        assert_eq!(js_number(1.5), json!(1.5));
    }
}
