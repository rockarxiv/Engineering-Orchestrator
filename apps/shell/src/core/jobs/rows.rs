//! The rows the job loops read and write, as the TypeScript's repos read and write them:
//! `jobsRepo.ts` (jobs, occurrences), `jobEventsRepo.ts`, `jobWatchStatesRepo.ts`,
//! `jobWatchChecksRepo.ts`, `messagesRepo.ts`, and the few item, project and step reads the
//! decisions need. Every function here runs on a connection inside the caller's `BEGIN
//! IMMEDIATE` transaction ([`crate::ported::write::Writer::write`]), so a read and the write that
//! depends on it are one unit against the backend writing the same file (rust/CORE.md §2,
//! "A rule for every mixed step").

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde_json::{Value, json};

use crate::ported::jobs::{parse_template, parse_trigger};
use crate::ported::js;

use super::versions::{json_column, raw};

/// What a write here fails with: SQLite's errors, and the TypeScript's own throws.
pub type Fallible<T> = rusqlite::Result<T>;

/// A throw in the TypeScript: whatever was being written in the transaction is rolled back.
pub fn broken(message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(message.into().into())
}

/// `LOCAL_PERSON_ID` (`packages/core/src/people.ts`).
pub const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// `MANAGED_PERSON_ID_KEY` (`identity/viewer.ts`).
const MANAGED_PERSON_ID_KEY: &str = "managed.personId";

pub fn all(connection: &Connection, query: &str, parameters: &[Sql]) -> Fallible<Vec<Vec<Sql>>> {
    let mut statement = connection.prepare_cached(query)?;
    let width = statement.column_count();
    let rows = statement.query_map(params_from_iter(parameters), |row| {
        (0..width).map(|index| row.get::<_, Sql>(index)).collect()
    })?;
    rows.collect()
}

pub fn one(connection: &Connection, query: &str, parameters: &[Sql]) -> Fallible<Option<Vec<Sql>>> {
    Ok(all(connection, query, parameters)?.into_iter().next())
}

pub fn text(value: &str) -> Sql {
    Sql::Text(value.to_owned())
}

pub fn opt_text(value: Option<&str>) -> Sql {
    value.map_or(Sql::Null, text)
}

/// A column as text, or `None` for NULL; anything else as JavaScript would write it.
pub fn as_text(value: &Sql) -> Option<String> {
    match value {
        Sql::Null => None,
        Sql::Text(text) => Some(text.clone()),
        other => Some(match raw(other) {
            Value::String(text) => text,
            value => value.to_string(),
        }),
    }
}

/// A column as a JavaScript number, or `None` for NULL.
pub fn as_number(value: &Sql) -> Option<f64> {
    match value {
        Sql::Null => None,
        other => Some(js::sql_to_number(other.into())),
    }
}

/// A number as SQLite stores what JavaScript binds: an integer where it is one.
pub fn bind_number(value: f64) -> Sql {
    #[allow(clippy::cast_possible_truncation)]
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        Sql::Integer(value as i64)
    } else {
        Sql::Real(value)
    }
}

/// `getSetting(db, key, fallback)`: the stored JSON, or `None`.
pub fn setting(connection: &Connection, key: &str) -> Fallible<Option<Value>> {
    match one(
        connection,
        "SELECT value FROM app_settings WHERE key = ?1",
        &[text(key)],
    )? {
        None => Ok(None),
        Some(row) => match row.first() {
            Some(Sql::Text(value)) => serde_json::from_str(value)
                .map(Some)
                .map_err(|error| broken(format!("{key}: {error}"))),
            _ => Ok(None),
        },
    }
}

/// `signedInPersonId(db)`: the organisation's person this machine is signed in as, or the local
/// person.
pub fn signed_in_person_id(connection: &Connection) -> Fallible<String> {
    Ok(match setting(connection, MANAGED_PERSON_ID_KEY)? {
        Some(Value::String(id)) if !id.is_empty() => id,
        _ => LOCAL_PERSON_ID.to_owned(),
    })
}

// ── Jobs (`toJob`) ──────────────────────────────────────────────────

const JOB_COLUMNS: &str = "id, project_id, name, trigger, pipeline_id, template, owner_id, paused_at, \
     budget_per_occurrence_cents, max_items_per_hour, workspace_id, deleted_at, created_at";

/// A job, as `toJob` reads it, with what the loops ask of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub id: String,
    pub project_id: Option<String>,
    pub name: String,
    /// `JobTriggerSchema.parse(row.trigger)`, defaults filled.
    pub trigger: Value,
    pub pipeline_id: Option<String>,
    /// `JobTemplateSchema.parse(row.template)`, or `None`.
    pub template: Option<Value>,
    pub owner_id: String,
    pub paused_at: Option<f64>,
    pub max_items_per_hour: Option<f64>,
    pub workspace_id: Option<String>,
    pub deleted_at: Option<f64>,
    pub created_at: f64,
}

impl Job {
    pub fn kind(&self) -> &str {
        self.trigger["kind"].as_str().unwrap_or_default()
    }

    pub fn paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn deleted(&self) -> bool {
        self.deleted_at.is_some()
    }
}

fn to_job(row: &[Sql]) -> Fallible<Job> {
    let column = |index: usize| row.get(index).cloned().unwrap_or(Sql::Null);
    let trigger = parse_trigger(&json_column(&column(3))?)
        .ok_or_else(|| broken("ZodError: a job's trigger is not one EO reads"))?;
    let template = match json_column(&column(5))? {
        Value::Null => None,
        template => Some(
            parse_template(&template)
                .ok_or_else(|| broken("ZodError: a job's template is not one EO reads"))?,
        ),
    };
    Ok(Job {
        id: as_text(&column(0)).unwrap_or_default(),
        project_id: as_text(&column(1)),
        name: as_text(&column(2)).unwrap_or_default(),
        trigger,
        pipeline_id: as_text(&column(4)),
        template,
        owner_id: as_text(&column(6)).unwrap_or_default(),
        paused_at: as_number(&column(7)),
        max_items_per_hour: as_number(&column(9)),
        workspace_id: as_text(&column(10)),
        deleted_at: as_number(&column(11)),
        created_at: as_number(&column(12)).unwrap_or_default(),
    })
}

/// `listAllJobs`: every job not deleted, oldest first. A row whose trigger or template does not
/// parse throws, there and here.
pub fn list_all_jobs(connection: &Connection) -> Fallible<Vec<Job>> {
    all(
        connection,
        &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE deleted_at IS NULL ORDER BY created_at ASC, id ASC"),
        &[],
    )?
    .iter()
    .map(|row| to_job(row))
    .collect()
}

/// `getJob`.
pub fn get_job(connection: &Connection, id: &str) -> Fallible<Option<Job>> {
    one(
        connection,
        &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1"),
        &[text(id)],
    )?
    .map(|row| to_job(&row))
    .transpose()
}

/// `setJobPaused(db, id, at, reason)`: the moment, the reason, and `updated_at` now.
pub fn set_job_paused(
    connection: &Connection,
    id: &str,
    at: i64,
    reason: &str,
    now: i64,
) -> Fallible<()> {
    connection.execute(
        "UPDATE jobs SET paused_at = ?2, paused_reason = ?3, updated_at = ?4 WHERE id = ?1",
        (id, at, reason, now),
    )?;
    Ok(())
}

// ── Occurrences ─────────────────────────────────────────────────────

/// One `job_occurrences` row.
#[derive(Debug, Clone, PartialEq)]
pub struct Occurrence {
    pub id: String,
    pub due_at: f64,
    pub status: String,
    pub reason: Option<String>,
    pub item_id: Option<String>,
}

fn to_occurrence(row: &[Sql]) -> Occurrence {
    let column = |index: usize| row.get(index).cloned().unwrap_or(Sql::Null);
    Occurrence {
        id: as_text(&column(0)).unwrap_or_default(),
        due_at: as_number(&column(1)).unwrap_or_default(),
        status: as_text(&column(2)).unwrap_or_default(),
        reason: as_text(&column(3)),
        item_id: as_text(&column(4)),
    }
}

/// `latestOccurrence`: the newest of any status.
pub fn latest_occurrence(connection: &Connection, job_id: &str) -> Fallible<Option<Occurrence>> {
    Ok(one(
        connection,
        "SELECT id, due_at, status, reason, item_id FROM job_occurrences WHERE job_id = ?1 \
         ORDER BY due_at DESC, id DESC LIMIT 1",
        &[text(job_id)],
    )?
    .map(|row| to_occurrence(&row)))
}

/// `latestOccurrenceWithStatus`.
pub fn latest_occurrence_with_status(
    connection: &Connection,
    job_id: &str,
    status: &str,
) -> Fallible<Option<Occurrence>> {
    Ok(one(
        connection,
        "SELECT id, due_at, status, reason, item_id FROM job_occurrences WHERE job_id = ?1 AND status = ?2 \
         ORDER BY due_at DESC, id DESC LIMIT 1",
        &[text(job_id), text(status)],
    )?
    .map(|row| to_occurrence(&row)))
}

/// `firedSince`: how many items this job has fired since a moment.
pub fn fired_since(connection: &Connection, job_id: &str, since: f64) -> Fallible<i64> {
    connection.query_row(
        "SELECT count(*) FROM job_occurrences WHERE job_id = ?1 AND status = 'fired' AND fired_at >= ?2",
        rusqlite::params![job_id, bind_number(since)],
        |row| row.get(0),
    )
}

/// What `recordOccurrence` is handed.
pub struct NewOccurrence<'a> {
    pub job_id: &'a str,
    pub due_at: f64,
    pub status: &'a str,
    pub fired_at: Option<f64>,
    pub reason: Option<&'a str>,
    pub item_id: Option<&'a str>,
    pub offer_comment_id: Option<&'a str>,
}

/// `recordOccurrence`: appends one. The only write the table has.
pub fn record_occurrence(
    connection: &Connection,
    id: &str,
    input: &NewOccurrence<'_>,
) -> Fallible<()> {
    connection.execute(
        "INSERT INTO job_occurrences (id, job_id, due_at, fired_at, status, reason, item_id, offer_comment_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params_from_iter([
            text(id),
            text(input.job_id),
            bind_number(input.due_at),
            input.fired_at.map_or(Sql::Null, bind_number),
            text(input.status),
            opt_text(input.reason),
            opt_text(input.item_id),
            opt_text(input.offer_comment_id),
        ]),
    )?;
    Ok(())
}

// ── Messages (`sendMessage`, EO-729) ────────────────────────────────

/// `JOB_MESSAGE_SOURCE` (`jobs/ownerMessage.ts`).
pub mod source {
    pub const SKIPPED: &str = "job_skipped";
    pub const FAILED: &str = "job_failed";
    pub const WEBHOOK: &str = "job_webhook";
    pub const DECLINED: &str = "job_declined";
    pub const WATCH: &str = "job_watch";
}

/// `RUN_NOW_OPTION`, `LEAVE_IT_OPTION` (`jobs/answer.ts`).
pub const SKIP_OFFER_OPTIONS: [&str; 2] = ["Run it now", "Leave it"];

/// A job's message: what it says, where from, what it offers, and whether it is this machine's
/// own account (`staysHere`).
pub struct OwnerMessage<'a> {
    pub body: &'a str,
    pub source: &'a str,
    pub options: Option<&'a [&'a str]>,
    pub stays_here: bool,
}

/// `insertMessage(db, jobOwnerMessage(job, body, message), now)`, with `staysHere`'s recipient
/// (`messageJobOwner`). Answers the message's id. The push (`messages:changed`) is the caller's,
/// after the transaction commits.
pub fn message_job_owner(
    connection: &Connection,
    id: &str,
    now: i64,
    job: &Job,
    message: &OwnerMessage<'_>,
) -> Fallible<()> {
    let OwnerMessage {
        body,
        source: message_source,
        options,
        stays_here,
    } = *message;
    let (recipient, project) = if stays_here {
        (signed_in_person_id(connection)?, None)
    } else {
        (job.owner_id.clone(), job.project_id.clone())
    };
    // `MessageSendSchema.parse`: a recipient and a body of at least one character.
    if recipient.is_empty() || body.is_empty() {
        return Err(broken("ZodError: a message with no recipient or no body"));
    }
    let options = options.map_or(Sql::Null, |options| Sql::Text(json!(options).to_string()));
    connection.execute(
        "INSERT INTO messages (id, recipient_id, project_id, job_id, source, body, options, created_at, \
         handled_at, handled_how, answer, handled_by, subject, from_record) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, NULL, NULL, NULL, 0)",
        params_from_iter([
            text(id),
            Sql::Text(recipient),
            opt_text(project.as_deref()),
            text(&job.id),
            text(message_source),
            text(body),
            options,
            Sql::Integer(now),
        ]),
    )?;
    Ok(())
}

// ── Projects, items, steps ──────────────────────────────────────────

/// `getProject(db, id)`, as much as the loops read: its name, and whether it is being adopted.
pub struct Project {
    pub name: String,
    pub adopting: bool,
    pub key_prefix: String,
}

pub fn project(connection: &Connection, id: &str) -> Fallible<Option<Project>> {
    Ok(one(
        connection,
        "SELECT name, adopting_at, key_prefix FROM projects WHERE id = ?1",
        &[text(id)],
    )?
    .map(|row| Project {
        name: as_text(&row[0]).unwrap_or_default(),
        adopting: !matches!(row[1], Sql::Null),
        key_prefix: as_text(&row[2]).unwrap_or_default(),
    }))
}

/// Whether the job's project is half way through a move (`getProject(…)?.adoptingAt != null`).
pub fn adopting(connection: &Connection, job: &Job) -> Fallible<bool> {
    Ok(match &job.project_id {
        None => false,
        Some(id) => project(connection, id)?.is_some_and(|project| project.adopting),
    })
}

/// An item, as much as "is it finished" asks of it.
pub struct ItemState {
    pub key: String,
    pub archived: bool,
    pub pipeline_id: Option<String>,
    pub step_id: Option<String>,
    pub version_id: Option<String>,
}

/// `getItem(db, id)`: `None` for an id naming no row (or no type).
pub fn item_state(connection: &Connection, id: &str) -> Fallible<Option<ItemState>> {
    Ok(one(
        connection,
        "SELECT items.key, items.archived_at, items.pipeline_id, items.step_id, items.pipeline_version_id \
         FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE items.id = ?1",
        &[text(id)],
    )?
    .map(|row| ItemState {
        key: as_text(&row[0]).unwrap_or_default(),
        archived: !matches!(row[1], Sql::Null),
        pipeline_id: as_text(&row[2]),
        step_id: as_text(&row[3]),
        version_id: as_text(&row[4]),
    }))
}

/// `stepForItem(db, item)?.isTerminal === true`: the step as the item's own version has it,
/// else the live row.
pub fn on_terminal_step(connection: &Connection, item: &ItemState) -> Fallible<bool> {
    let Some(step_id) = &item.step_id else {
        return Ok(false);
    };
    if let (Some(pipeline_id), Some(version_id)) = (&item.pipeline_id, &item.version_id) {
        let current = one(
            connection,
            "SELECT current_version_id FROM pipelines WHERE id = ?1",
            &[text(pipeline_id)],
        )?;
        let is_current = current
            .as_ref()
            .and_then(|row| as_text(&row[0]))
            .is_some_and(|current| &current == version_id);
        if current.is_some()
            && !is_current
            && let Some(version) = one(
                connection,
                "SELECT steps, routes, entry_step_id, entry_rules FROM pipeline_versions WHERE id = ?1",
                &[text(version_id)],
            )?
        {
            let steps = json_column(&version[0])?;
            let routes = json_column(&version[1])?;
            let rules = json_column(&version[3])?;
            if let Some(steps) =
                crate::ported::items::snapshot::steps(&steps, &routes, &version[2], &rules)
                && let Some(step) = steps.into_iter().find(|step| &step.id == step_id)
            {
                return Ok(step.is_terminal);
            }
        }
    }
    Ok(one(
        connection,
        "SELECT is_terminal FROM pipeline_steps WHERE id = ?1",
        &[text(step_id)],
    )?
    .is_some_and(|row| js::drizzle_bool((&row[0]).into())))
}

/// The pipeline as `getPipeline` reads what a firing asks of it.
pub struct Pipeline {
    pub id: String,
    pub name: String,
    pub archived: bool,
    pub entry_step_id: Option<String>,
}

pub fn pipeline(connection: &Connection, id: &str) -> Fallible<Option<Pipeline>> {
    Ok(one(
        connection,
        "SELECT id, name, archived_at, entry_step_id FROM pipelines WHERE id = ?1",
        &[text(id)],
    )?
    .map(|row| Pipeline {
        id: as_text(&row[0]).unwrap_or_default(),
        name: as_text(&row[1]).unwrap_or_default(),
        archived: !matches!(row[2], Sql::Null),
        entry_step_id: as_text(&row[3]),
    }))
}

// ── Webhook events (`jobEventsRepo.ts`) ─────────────────────────────

/// `NOT_RELEASED`: a held event whose key has not since been created or refused.
const NOT_RELEASED: &str = "NOT EXISTS (SELECT 1 FROM job_events AS released WHERE released.job_id = job_events.job_id \
     AND released.event_key = job_events.event_key AND released.outcome IN ('created', 'refused'))";

/// `jobsHoldingEvents`.
pub fn jobs_holding_events(connection: &Connection) -> Fallible<Vec<String>> {
    Ok(all(
        connection,
        &format!(
            "SELECT DISTINCT job_id FROM job_events WHERE outcome = 'held' AND {NOT_RELEASED}"
        ),
        &[],
    )?
    .into_iter()
    .filter_map(|row| as_text(&row[0]))
    .collect())
}

/// One held event.
pub struct HeldEvent {
    pub received_at: f64,
    pub event_key: String,
    pub payload: String,
}

/// `heldEvents(db, jobId)`: oldest first.
pub fn held_events(connection: &Connection, job_id: &str) -> Fallible<Vec<HeldEvent>> {
    Ok(all(
        connection,
        &format!(
            "SELECT received_at, event_key, payload FROM job_events WHERE job_id = ?1 AND outcome = 'held' \
             AND {NOT_RELEASED} ORDER BY received_at ASC, id ASC"
        ),
        &[text(job_id)],
    )?
    .into_iter()
    .map(|row| HeldEvent {
        received_at: as_number(&row[0]).unwrap_or_default(),
        event_key: as_text(&row[1]).unwrap_or_default(),
        payload: as_text(&row[2]).unwrap_or_default(),
    })
    .collect())
}

/// What `recordJobEvent` is handed.
pub struct NewJobEvent<'a> {
    pub job_id: &'a str,
    pub received_at: f64,
    pub event_key: &'a str,
    pub payload: &'a str,
    pub outcome: &'a str,
    pub reason: Option<&'a str>,
    pub item_id: Option<&'a str>,
}

/// `recordJobEvent`.
pub fn record_job_event(
    connection: &Connection,
    id: &str,
    input: &NewJobEvent<'_>,
) -> Fallible<()> {
    connection.execute(
        "INSERT INTO job_events (id, job_id, received_at, event_key, payload, outcome, reason, item_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params_from_iter([
            text(id),
            text(input.job_id),
            bind_number(input.received_at),
            text(input.event_key),
            text(input.payload),
            text(input.outcome),
            opt_text(input.reason),
            opt_text(input.item_id),
        ]),
    )?;
    Ok(())
}

/// `createdEventFor(db, jobId, key) !== undefined`.
pub fn has_created_event(connection: &Connection, job_id: &str, key: &str) -> Fallible<bool> {
    Ok(one(
        connection,
        "SELECT id FROM job_events WHERE job_id = ?1 AND event_key = ?2 AND outcome = 'created' LIMIT 1",
        &[text(job_id), text(key)],
    )?
    .is_some())
}

/// `latestRefusalFor(db, jobId, key)?.reason`.
pub fn latest_refusal_reason(
    connection: &Connection,
    job_id: &str,
    key: &str,
) -> Fallible<Option<Option<String>>> {
    Ok(one(
        connection,
        "SELECT reason FROM job_events WHERE job_id = ?1 AND event_key = ?2 AND outcome = 'refused' \
         ORDER BY received_at DESC, id DESC LIMIT 1",
        &[text(job_id), text(key)],
    )?
    .map(|row| as_text(&row[0])))
}

/// `itemIdsCreatedByEvents`: oldest first.
pub fn item_ids_created_by_events(connection: &Connection, job_id: &str) -> Fallible<Vec<String>> {
    Ok(all(
        connection,
        "SELECT item_id FROM job_events WHERE job_id = ?1 AND outcome = 'created' ORDER BY received_at ASC, id ASC",
        &[text(job_id)],
    )?
    .into_iter()
    .filter_map(|row| as_text(&row[0]))
    .collect())
}

// ── Watch states and checks ─────────────────────────────────────────

/// `JobWatchStateRow`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WatchState {
    pub last_checked_at: Option<f64>,
    pub last_answer: Option<String>,
    pub next_check_at: Option<f64>,
    pub consecutive_failures: f64,
    pub last_error: Option<String>,
    pub waiting_for_item_id: Option<String>,
}

/// `getJobWatchState`.
pub fn watch_state(connection: &Connection, job_id: &str) -> Fallible<Option<WatchState>> {
    Ok(one(
        connection,
        "SELECT last_checked_at, last_answer, next_check_at, consecutive_failures, last_error, waiting_for_item_id \
         FROM job_watch_states WHERE job_id = ?1",
        &[text(job_id)],
    )?
    .map(|row| WatchState {
        last_checked_at: as_number(&row[0]),
        last_answer: as_text(&row[1]),
        next_check_at: as_number(&row[2]),
        consecutive_failures: as_number(&row[3]).unwrap_or_default(),
        last_error: as_text(&row[4]),
        waiting_for_item_id: as_text(&row[5]),
    }))
}

/// A partial `saveJobWatchState` patch: each `Some` replaces that column.
#[derive(Debug, Default)]
pub struct WatchPatch {
    pub last_checked_at: Option<Option<f64>>,
    pub last_answer: Option<Option<String>>,
    pub next_check_at: Option<Option<f64>>,
    pub consecutive_failures: Option<f64>,
    pub last_error: Option<Option<String>>,
    pub waiting_for_item_id: Option<Option<String>>,
}

/// `saveJobWatchState(db, jobId, patch)`: the row as it was (or the defaults), the patch over it,
/// inserted or replaced.
pub fn save_watch_state(connection: &Connection, job_id: &str, patch: WatchPatch) -> Fallible<()> {
    let mut next = watch_state(connection, job_id)?.unwrap_or_default();
    if let Some(value) = patch.last_checked_at {
        next.last_checked_at = value;
    }
    if let Some(value) = patch.last_answer {
        next.last_answer = value;
    }
    if let Some(value) = patch.next_check_at {
        next.next_check_at = value;
    }
    if let Some(value) = patch.consecutive_failures {
        next.consecutive_failures = value;
    }
    if let Some(value) = patch.last_error {
        next.last_error = value;
    }
    if let Some(value) = patch.waiting_for_item_id {
        next.waiting_for_item_id = value;
    }
    connection.execute(
        "INSERT INTO job_watch_states (job_id, last_checked_at, last_answer, next_check_at, consecutive_failures, \
         last_error, waiting_for_item_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT (job_id) DO UPDATE SET last_checked_at = excluded.last_checked_at, last_answer = excluded.last_answer, \
         next_check_at = excluded.next_check_at, consecutive_failures = excluded.consecutive_failures, \
         last_error = excluded.last_error, waiting_for_item_id = excluded.waiting_for_item_id",
        params_from_iter([
            text(job_id),
            next.last_checked_at.map_or(Sql::Null, bind_number),
            opt_text(next.last_answer.as_deref()),
            next.next_check_at.map_or(Sql::Null, bind_number),
            bind_number(next.consecutive_failures),
            opt_text(next.last_error.as_deref()),
            opt_text(next.waiting_for_item_id.as_deref()),
        ]),
    )?;
    Ok(())
}

/// What `recordWatchCheck` is handed.
pub struct WatchCheckRow<'a> {
    pub job_id: &'a str,
    pub started_at: f64,
    pub ended_at: f64,
    pub answer: &'a str,
    pub detail: &'a str,
    pub finding_count: usize,
    pub filed_item_ids: &'a [String],
    pub output: &'a str,
}

/// `recordWatchCheck`.
pub fn record_watch_check(
    connection: &Connection,
    id: &str,
    input: &WatchCheckRow<'_>,
) -> Fallible<()> {
    connection.execute(
        "INSERT INTO job_watch_checks (id, job_id, started_at, ended_at, answer, detail, finding_count, filed_item_ids, output) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params_from_iter([
            text(id),
            text(input.job_id),
            bind_number(input.started_at),
            bind_number(input.ended_at),
            text(input.answer),
            text(input.detail),
            Sql::Integer(i64::try_from(input.finding_count).unwrap_or(i64::MAX)),
            Sql::Text(json!(input.filed_item_ids).to_string()),
            text(input.output),
        ]),
    )?;
    Ok(())
}

// ── Modules ─────────────────────────────────────────────────────────

/// `getModule(db, id)`, as much as a watch check asks of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub id: String,
    pub name: String,
    pub archived: bool,
    pub approved: bool,
    pub manifest: Value,
    pub code: String,
}

impl Module {
    /// `module.manifest.results.includes(result)`.
    pub fn declares(&self, result: &str) -> bool {
        self.manifest["results"]
            .as_array()
            .is_some_and(|results| results.iter().any(|declared| declared == result))
    }
}

pub fn module(connection: &Connection, id: &str) -> Fallible<Option<Module>> {
    one(
        connection,
        "SELECT id, name, archived_at, approved_at, manifest, code FROM modules WHERE id = ?1",
        &[text(id)],
    )?
    .map(|row| {
        Ok(Module {
            id: as_text(&row[0]).unwrap_or_default(),
            name: as_text(&row[1]).unwrap_or_default(),
            archived: !matches!(row[2], Sql::Null),
            approved: !matches!(row[3], Sql::Null),
            manifest: json_column(&row[4])?,
            code: as_text(&row[5]).unwrap_or_default(),
        })
    })
    .transpose()
}

// ── Engine comments and attachments (`postComment`, `insertAttachments`) ─

/// `postComment(db, { itemId, author: { type: "engine" }, kind: "note", body, parseBodyMentions:
/// false })`: an engine note mentions nobody and settles nothing. The `commentPosted`
/// announcement is the caller's, after the transaction commits.
pub fn post_engine_note(
    connection: &Connection,
    id: &str,
    item_id: &str,
    body: &str,
    now: i64,
) -> Fallible<()> {
    connection.execute(
        "INSERT INTO comments (id, item_id, author_type, author_id, run_id, parent_id, body, kind, options, attachments, pinned, created_at) \
         VALUES (?1, ?2, 'engine', NULL, NULL, NULL, ?3, 'note', NULL, '[]', 0, ?4)",
        (id, item_id, body, now),
    )?;
    Ok(())
}

/// One attachment row, as `insertAttachments` writes a stored file.
pub struct AttachmentRow<'a> {
    pub id: &'a str,
    pub item_id: &'a str,
    pub comment_id: &'a str,
    pub storage_path: &'a str,
    pub name: &'a str,
    pub mime_type: &'a str,
    pub size: u64,
    pub created_at: i64,
}

pub fn insert_attachment(connection: &Connection, row: &AttachmentRow<'_>) -> Fallible<()> {
    connection.execute(
        "INSERT INTO attachments (id, item_id, comment_id, storage_path, name, mime_type, size, managed, jira_sync_error, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, NULL, ?8)",
        params_from_iter([
            text(row.id),
            text(row.item_id),
            text(row.comment_id),
            text(row.storage_path),
            text(row.name),
            text(row.mime_type),
            Sql::Integer(i64::try_from(row.size).unwrap_or(i64::MAX)),
            Sql::Integer(row.created_at),
        ]),
    )?;
    Ok(())
}

/// Whether `table` exists, for a read a test database may not have migrated.
pub fn has_table(connection: &Connection, table: &str) -> Fallible<bool> {
    Ok(connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}
