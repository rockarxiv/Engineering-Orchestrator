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
//!   Three boards are handed back to the backend unchanged (`Router::with_partial`), decided from
//!   the rows before anything is answered: one with a card on a step that keeps checking and a
//!   watch row for its stay (`currentWatchViews`: the view's `checking` is the supervisor's
//!   `checksInFlight`, held in the backend's memory); one with a card a job filed (`originIndex`
//!   reads the job through `JobTriggerSchema`, which `jobs.rs` holds and this group does not);
//!   and one where a listed item declares `touches` (the overlap hold, `touchesHoldsOf`, the
//!   engine's ring-breaking over every item in flight, whose bucket is the installed
//!   `capacityKeyOf` — ported in `super::registry`, but the hold around it is not). A Jira binding
//!   with transition fields is handed back too, since its schema is not reproduced here.
//!
//! Left with the backend:
//!
//! - `items:get` and `items:getSections` — the item's own section is the board's summary, now
//!   answered here, but the rest of the detail is not ported: the thread a page at a time with
//!   each comment's attachments and sync state, the runs as `runView` draws them, the moves, the
//!   decision a person may take (`decisionsFor`, resolving routes through the engine), the output
//!   lifted above the thread (`outputFor`), `contentRefusal` (`refuseIfUntouchable`), the
//!   attachments' Jira sync, `reference` and `reviewers` (`effectiveReviewers`), and `origin`.
//!   And one part of it is in the backend's memory: a watching item's `watch.checking`
//!   (`checksInFlight`). A channel is ported whole or not at all.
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
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 2] = ["inbox:list", "costs:getForItem"];

/// The board's two lists, which the registry unblocked (the dispatch gate the developer pack
/// installs), recorded on their own (`ported-items-board.json`).
pub const BOARD_CHANNELS: [&str; 2] = ["items:list", "items:listArchived"];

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
    router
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
}

impl Step {
    fn is_user(&self) -> bool {
        self.kind == "user"
    }
}

pub(crate) const STEP_COLUMNS: &str = "id, type, owner_group_id, is_terminal, off_board, inputs, results, brief, pipeline_id, name, agent_id, entry_action, workspace_id, watch_every_minutes, watch_give_up_hours, watch_never_gives_up, workspace_mode";

/// A live row, as `toStep` reads it.
pub(crate) fn live_step(mut row: Vec<Sql>) -> Read<Step> {
    for (index, what) in [
        (5, "pipeline_steps.inputs"),
        (6, "pipeline_steps.results"),
        (7, "pipeline_steps.brief"),
    ] {
        json_column(&row[index], what)?;
    }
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
    })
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
    Ok(snapshot::steps(&steps, &routes, &version[2], &entry_rules))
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
        project_id.as_deref(),
        reader.as_deref(),
        &recipients,
    )
}

/// `listInbox`, for a project or for the items on none.
fn list_inbox(
    connection: &Connection,
    project_id: Option<&str>,
    viewer: Option<&str>,
    recipients: &[Who],
) -> Read<Value> {
    let states = live_steps(connection)?;
    let in_scope: HashSet<String> = live_items(connection, Owner::Project(project_id))?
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
        .filter(|(project, _)| project.is_none() || project.as_deref() == project_id)
        .map(|(_, message)| message)
        .collect();
    let handled = handled_messages(connection, recipients, project_id)?;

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

    let mut by_group: HashMap<&str, f64> = HashMap::new();
    for mut row in all(
        connection,
        "SELECT side_calls.purpose, sum(side_calls.cost_microcents) FROM side_calls INNER JOIN items ON items.id = side_calls.item_id WHERE (side_calls.item_id = ?1 AND items.preview_at IS NULL) GROUP BY side_calls.purpose",
        &[Sql::Text(item_id.into())],
    )? {
        let group = spend_group_of(&text(take(&mut row, 0), "side_calls.purpose")?);
        let total = match &row[1] {
            Sql::Null => 0.0,
            other => stored_number(other).ok_or_else(|| "a sum is not a number".to_owned())?,
        };
        *by_group.entry(group).or_insert(0.0) += total;
    }
    let lines: Vec<Value> = SPEND_GROUPS
        .iter()
        .filter_map(|(group, label, _)| {
            let cents = cents_of_microcents(by_group.get(group).copied().unwrap_or(0.0));
            (cents > 0.0)
                .then(|| json!({ "group": group, "label": label, "costCents": js_number(cents) }))
        })
        .collect();
    Ok(json!({ "itemId": item_id, "costCents": js_number(cost), "sideCalls": lines }))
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

const CARD_COLUMNS: &str = "items.id, items.key, items.type_id, item_types.slug, item_types.label, item_types.container, items.parent_id, items.workspace_id, items.project_id, items.title, items.spec, items.pipeline_id, items.step_id, items.pipeline_version_id, items.priority, items.held_at, items.preview_at, items.trial_at, items.assignee_id, items.created_at, items.updated_at, items.body";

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
fn git_state(data: Option<&Value>) -> Value {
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
    let Some(mut binding) = all(
        connection,
        "SELECT config FROM connector_bindings WHERE (project_id = ?1 AND connector = 'jira')",
        &[Sql::Text(project.clone())],
    )?
    .into_iter()
    .next() else {
        return Ok(Value::Null);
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
        && empty_or_null("transitionFields")
        && matches!(config.get("createByDefault"), None | Some(Value::Bool(_)));
    if !plain {
        return Err(HAND_BACK.into());
    }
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
        let refused = || format!("workspace {id}'s config does not parse");
        let (label, base_branch) = match kind.as_str() {
            "git-worktree" => {
                let name = git_config(&config).ok_or_else(refused)?;
                let base = config
                    .get("baseBranch")
                    .and_then(Value::as_str)
                    .unwrap_or("main")
                    .to_owned();
                (name, Some(base))
            }
            "folder" => {
                let path = config
                    .as_object()
                    .filter(|config| config.get("perItemSubfolder").is_none_or(Value::is_boolean))
                    .and_then(|config| config.get("path"))
                    .and_then(Value::as_str)
                    .ok_or_else(refused)?;
                (path.to_owned(), None)
            }
            _ => (kind.clone(), None),
        };
        disks.insert(id, Disk { label, base_branch });
    }
    Ok(disks)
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
    disks: &HashMap<String, Disk>,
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
        disks
            .get(&id)
            .and_then(|disk| disk.base_branch.clone())
            .map_or(Value::Null, Value::String)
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

    // What only the backend can answer is handed back to it: a card filed by a job (`origin`,
    // whose trigger is read through `JobTriggerSchema`), a card on a step that keeps checking
    // (`watch.checking` is the supervisor's `checksInFlight`, held in memory), and a board with
    // an item that declares `touches` (the overlap hold, `touchesHoldsOf`).
    if cards.iter().any(|card| declares_touches(card)) {
        return Err(HAND_BACK.into());
    }
    if !ids.is_empty() {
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
    if !ids.is_empty() {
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
                    None => Value::Null,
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
            "workspace": workspace_badge(connection, card, step.as_ref(), &disks)?,
            "jiraKey": jira_key(card.extensions.get("jira")),
            "jiraUrl": jira_url(connection, card)?,
            "updatedAt": card.updated_at,
            "stepEnteredAt": entered.get(&card.id).cloned().unwrap_or_else(|| card.created_at.clone()),
            "heldAt": card.held_at,
            "origin": null,
            "needsAttention": needs_attention(connection, &card.id)?,
            "atTerminalStep": finished.contains(&card.id),
            "openDependencyCount": open.len(),
            "openDependencyGates": gates,
            "dispatchHold": dispatch_hold,
            "latestRunStatus": latest.as_ref().map(|(status, _)| status.clone()),
            "watch": null,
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

    use super::Step;

    /// The version's steps, where the whole document parses.
    pub fn steps(
        steps: &Value,
        routes: &Value,
        entry_step_id: &Sql,
        entry_rules: &Value,
    ) -> Option<Vec<Step>> {
        let parsed: Vec<Step> = steps.as_array()?.iter().map(step).collect::<Option<_>>()?;
        let routes_ok = routes.as_array()?.iter().all(route);
        let entry_ok = matches!(entry_step_id, Sql::Null | Sql::Text(_));
        let rules_ok = entry_rules.as_array()?.iter().all(entry_rule);
        (routes_ok && entry_ok && rules_ok).then_some(parsed)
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
