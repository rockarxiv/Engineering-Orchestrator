//! Items and what hangs off them: the two reads of this group that are only the database.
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
//! Left with the backend:
//!
//! - `items:list` and `items:listArchived` — both answer through `summarise`, which asks every
//!   card's step of the dispatch gate the installed packs supplied (`installedGateRefusal`) and
//!   the scheduler's bucket function (`installedCapacityKeyOf`, for the overlap hold):
//!   closures `createEngine` and the run supervisor install in the backend's memory at start
//!   (`installedGate.ts`). Nothing in the database says what a pack's gate refuses.
//! - `items:get` and `items:getSections` — the item's own section is that same summary
//!   (`ownFieldsSection` reads `summaryOf`, which is `summarise`), and `getItemSections` answers
//!   the whole detail whenever nothing narrower is asked. A channel is ported whole or not at
//!   all, so neither is.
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
use serde_json::{Value, json};

use super::received;
use super::store::Store;
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 2] = ["inbox:list", "costs:getForItem"];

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
    router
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

type Read<T> = Result<T, String>;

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
fn js_number(value: f64) -> Value {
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
fn js_text_number(text: &str) -> f64 {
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
fn js_bool(value: &Sql) -> bool {
    match value {
        Sql::Integer(integer) => *integer == 1,
        Sql::Real(real) => *real == 1.0,
        Sql::Text(text) => js_text_number(text) == 1.0,
        Sql::Null | Sql::Blob(_) => false,
    }
}

/// A json column as drizzle reads it: `JSON.parse` of the text, which throws on anything else.
fn json_column(value: &Sql, what: &str) -> Read<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        Sql::Text(text) => {
            serde_json::from_str(text).map_err(|error| format!("{what} is not JSON: {error}"))
        }
        _ => Err(format!("{what} is not JSON text")),
    }
}

/// A text column that may be null.
fn optional_text(value: Sql, what: &str) -> Read<Option<String>> {
    match value {
        Sql::Null => Ok(None),
        Sql::Text(text) => Ok(Some(text)),
        _ => Err(format!("{what} is not text")),
    }
}

/// A text column that may not.
fn text(value: Sql, what: &str) -> Read<String> {
    optional_text(value, what)?.ok_or_else(|| format!("{what} is null"))
}

/// Every column of one row, as SQLite holds them.
fn values(row: &rusqlite::Row<'_>, count: usize) -> rusqlite::Result<Vec<Sql>> {
    (0..count).map(|index| row.get::<_, Sql>(index)).collect()
}

/// Every row a statement answers, raw.
fn all(connection: &Connection, statement: &str, parameters: &[Sql]) -> Read<Vec<Vec<Sql>>> {
    let mut prepared = sql(connection.prepare_cached(statement))?;
    let count = prepared.column_count();
    let rows = sql(prepared.query_map(params_from_iter(parameters), |row| values(row, count)))?;
    sql(rows.collect())
}

/// Takes column `index` out of a raw row.
fn take(row: &mut [Sql], index: usize) -> Sql {
    std::mem::replace(&mut row[index], Sql::Null)
}

/// `(?1, ?2, …)` for `count` parameters starting at `from`.
fn marks(from: usize, count: usize) -> String {
    let marks: Vec<String> = (from..from + count)
        .map(|index| format!("?{index}"))
        .collect();
    format!("({})", marks.join(", "))
}

/// `getSetting` before its fallback: the stored JSON, or `None` with no row. Read on the
/// connection already held, so as not to take the store's lock a second time.
fn setting(connection: &Connection, key: &str) -> Read<Option<Value>> {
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
fn active_project_id(connection: &Connection) -> Read<Option<String>> {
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
struct Step {
    id: String,
    kind: String,
    owner_group_id: Option<String>,
    is_terminal: bool,
    off_board: bool,
}

impl Step {
    fn is_user(&self) -> bool {
        self.kind == "user"
    }
}

const STEP_COLUMNS: &str =
    "id, type, owner_group_id, is_terminal, off_board, inputs, results, brief";

/// A live row, as `toStep` reads it.
fn live_step(mut row: Vec<Sql>) -> Read<Step> {
    for (index, what) in [
        (5, "pipeline_steps.inputs"),
        (6, "pipeline_steps.results"),
        (7, "pipeline_steps.brief"),
    ] {
        json_column(&row[index], what)?;
    }
    Ok(Step {
        id: text(take(&mut row, 0), "pipeline_steps.id")?,
        kind: text(take(&mut row, 1), "pipeline_steps.type")?,
        owner_group_id: optional_text(take(&mut row, 2), "pipeline_steps.owner_group_id")?,
        is_terminal: js_bool(&row[3]),
        off_board: js_bool(&row[4]),
    })
}

/// `listPipelineSteps`, by id.
fn live_steps(connection: &Connection) -> Read<HashMap<String, Step>> {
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
fn get_step(connection: &Connection, id: &str) -> Read<Option<Step>> {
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

/// `PipelineGraphSnapshotSchema`, checked as zod checks it: the document is trusted whole or not
/// at all, so one field out of shape anywhere in it sends the item back to the live rows.
mod snapshot {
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
            kind: kind.to_owned(),
            owner_group_id: string(get("ownerGroupId")).map(str::to_owned),
            is_terminal: *is_terminal,
            off_board: get("offBoard") == Some(&Value::Bool(true)),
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
