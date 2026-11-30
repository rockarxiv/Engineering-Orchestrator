//! Jobs and the schedule, answered in Rust (`src/ported/PORTING.md`): the candidates are
//! `jobs:list`, `jobs:get`, `jobs:pause`, `jobs:regenerateSecret`, and the time-zone and
//! collation reads the first wave left (`runs:summary`, `costs:getDaily`), on the phase-1 ports
//! `desktop-schedule-rs` (cron, IANA zones at Electron's tzdata) and `core-schemas-jobs-rs`.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]; the reasons for
//! any left with the backend are recorded here.
//!
//! Ported:
//!
//! - `jobs:list` — `listJobsCommand` (`ipc/jobCommands.ts`): the jobs on the project asked about
//!   (the active one when none is: `activeProjectId`, over `projects` and the
//!   `ui.activeProjectId` setting) newest first, or every live job filing onto the pipeline asked
//!   about, oldest first; a conversation's job left out (`keptByAPerson`); each a `jobSummary`.
//! - `jobs:get` — `getJobCommand`: the summary, the history (`occurrenceRows`: each occurrence
//!   with its item's key and title, what its runs and side calls cost, `sumCostCentsForItem`,
//!   and how long its runs took, `runDurationMs`) and a watch job's newest twenty checks
//!   (`recentWatchChecks`); none for a job deleted, a conversation's, or one never made.
//! - `jobs:pause` — `pauseJobCommand`: `setJobPaused` stamps `paused_at` and `updated_at` with
//!   `Date.now()` and the reason `by hand`, and answers the summary. Nothing in the backend's
//!   memory hears of it, as nothing does when the TypeScript pauses: the scheduler reads the
//!   row at its next tick. No push.
//!
//! A `jobSummary` (`jobs/summary.ts`) is the row as `toJob` reads it (`db/repos/jobsRepo.ts`:
//! the trigger and template parsed by their schemas, `JobTriggerSchema` and
//! `JobTemplateSchema`, defaults filled; an unknown pause reason null, an unknown placement
//! `device`), with `nextRunAt` (`nextRunAt`: a schedule trigger's next occurrence after
//! `Date.now()` in its own IANA zone, through `desktop-schedule-rs`'s ports of `compileSchedule`
//! and `nextOccurrenceAfter`, with ICU's zone names and tzdata), the last run and status
//! (`job_occurrences`), a watch job's state (`job_watch_states`, and the key of the item it
//! waits for: `getItem`) and the repository's name (`workspaceLabel` of `workspaces`). The
//! clock is the writer's (`Writer::now`), which a recording freezes.
//!
//! A time zone ICU refuses makes the TypeScript throw `RangeError: Invalid time zone specified:
//! …`, and a row outside the response schema makes it throw `Error: Handler for "<channel>"
//! returned a response that fails its own schema`; both are answered as the backend the
//! recordings come from answers them (`String(error)`, `knowledge.rs` says why). A JSON column
//! that does not parse, a trigger or template its schema refuses, and a watch check
//! `JobWatchCheckBriefSchema` refuses are thrown there with V8's or zod's own message, which
//! this does not reproduce: it answers `Internal error`, as a packaged backend does. A pause
//! whose row then fails to read has written it, there and here.
//!
//! Left with the backend:
//!
//! - `jobs:regenerateSecret` — mints the secret (`randomBytes(32)`), then saves it through
//!   `updateJob` (`jobs/jobs.ts`), the whole of a job's save: `checkFireable` resolves the
//!   template's item type against the project's and its packs' types (`resolveItemType`),
//!   asks the repository rules (`jobRepositoryProblem`) and the pipeline, and `templateRefusal`
//!   runs the pipeline's entry rules on what the job would file (`arrivalRefusal`). Needs: the
//!   job save (`jobs:create`, `jobs:update`, which `operations_writes.rs` leaves for the module
//!   host and the sign-in probes) ported first, with the item-type registry and the entry rules.
//! - `runs:summary` — its groups are ordered by `localeCompare(…, "en", { numeric: true })`,
//!   ICU's collation with numeric ordering, which no crate the shell has reproduces; and its
//!   `day` grouping is the machine's local calendar day (below).
//! - `costs:getDaily` — the day is the machine's local day (`formatDateKey`,
//!   `startOfDayForKey`, `endOfLocalDay`: `new Date(…)` in the process's time zone). V8 takes
//!   that zone from ICU's host detection (`TZ`, else `/etc/localtime`'s link or contents, else
//!   the platform's own setting; a POSIX rule string in `TZ` is a zone of its own), which the
//!   shell cannot be shown to read the same way on every machine: the recorder can pin
//!   `process.env.TZ` to a name, but the replay cannot set the shell's environment, and an
//!   unpinned machine is exactly the case that would differ.

use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, params_from_iter};
use serde_json::{Map, Value, json};

use super::js;
use super::store::{Store, setting_in};
use super::write::Writer;
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 3] = ["jobs:list", "jobs:get", "jobs:pause"];

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let (list_store, list_writer) = (Arc::clone(&store), Arc::clone(&writer));
    let (get_store, get_writer) = (Arc::clone(&store), Arc::clone(&writer));
    router
        .with("jobs:list", move |request: Request| -> Answer {
            respond(&request, check_list, |scope| {
                list_jobs(&list_store, list_writer.now(), &scope)
            })
        })
        .with("jobs:get", move |request: Request| -> Answer {
            respond(&request, check_job_id, |job_id| {
                get_job(&get_store, get_writer.now(), &job_id)
            })
        })
        .with("jobs:pause", move |request: Request| -> Answer {
            respond(&request, check_job_id, |job_id| {
                pause_job(&store, &writer, &job_id)
            })
        })
}

/// Why a handler did not answer.
enum Fault {
    /// What the TypeScript throws, as `String(error)` says it.
    Thrown(String),
    /// What it throws with a message this does not reproduce.
    Internal(String),
}

impl From<String> for Fault {
    fn from(error: String) -> Self {
        Fault::Internal(error)
    }
}

/// A response, or `None` when it fails the channel's response schema.
type Handled = Result<Option<Value>, Fault>;

/// `handleIpcRequest`: the payload checked, the handler run, the answer held to its schema.
fn respond<P>(
    request: &Request,
    check: impl FnOnce(Option<&Value>) -> Result<P, Vec<String>>,
    handle: impl FnOnce(P) -> Handled,
) -> Answer {
    let channel = &request.channel;
    super::ready(match check(request.payload.as_ref()) {
        Err(issues) => super::refused(channel, issues),
        Ok(payload) => match handle(payload) {
            Ok(Some(data)) => super::ok(data),
            Ok(None) => json!({
                "ok": false,
                "error": {
                    "message": format!(
                        "Error: Handler for \"{channel}\" returned a response that fails its own schema"
                    ),
                },
            }),
            Err(Fault::Thrown(message)) => json!({ "ok": false, "error": { "message": message } }),
            Err(Fault::Internal(detail)) => {
                eprintln!("[eo-shell] {channel} could not be answered: {detail}");
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        },
    })
}

// ── The payloads ────────────────────────────────────────────────────

/// Which jobs `jobs:list` asks for.
enum Scope {
    /// `pipelineId`: every live job filing onto it.
    Pipeline(String),
    /// `projectId` absent: the active project's.
    Active,
    /// `projectId`: one project's, or with `None` the jobs on none.
    Project(Option<String>),
}

fn check_list(payload: Option<&Value>) -> Result<Scope, Vec<String>> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let project = match fields.get("projectId") {
        None => Some(Scope::Active),
        Some(Value::Null) => Some(Scope::Project(None)),
        Some(Value::String(id)) => Some(Scope::Project(Some(id.clone()))),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    };
    let pipeline = match fields.get("pipelineId") {
        None => Some(None),
        Some(Value::String(id)) => Some(Some(id.clone())),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    };
    match (project, pipeline) {
        (Some(_), Some(Some(pipeline))) if issues.is_empty() => Ok(Scope::Pipeline(pipeline)),
        (Some(project), Some(None)) if issues.is_empty() => Ok(project),
        _ => Err(issues),
    }
}

fn check_job_id(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let fields = super::object(payload)?;
    match fields.get("jobId") {
        Some(Value::String(id)) => Ok(id.clone()),
        other => Err(vec![super::expected("string", other)]),
    }
}

// ── Reading rows ────────────────────────────────────────────────────

/// A column as better-sqlite3 hands it to JavaScript: a blob is a `Buffer`, which no schema
/// here accepts.
fn js_value(value: Sql) -> Value {
    match value {
        Sql::Null => Value::Null,
        Sql::Integer(integer) => Value::from(integer),
        Sql::Real(real) => js::number(real),
        Sql::Text(text) => Value::String(text),
        Sql::Blob(bytes) => json!({ "type": "Buffer", "data": bytes }),
    }
}

fn rows(
    connection: &Connection,
    query: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Vec<Vec<Sql>>> {
    let mut statement = connection.prepare_cached(query)?;
    let width = statement.column_count();
    let rows = statement.query_map(params_from_iter(parameters), |row| {
        (0..width).map(|index| row.get::<_, Sql>(index)).collect()
    })?;
    rows.collect()
}

fn read<T>(store: &Store, read: impl FnOnce(&Connection) -> Result<T, Fault>) -> Result<T, Fault> {
    let mut result = None;
    store.read(|connection| {
        result = Some(read(connection));
        Ok(())
    })?;
    result.unwrap_or_else(|| Err(Fault::Internal("the read did not run".into())))
}

fn sql(error: rusqlite::Error) -> Fault {
    Fault::Internal(error.to_string())
}

/// A JSON column as drizzle reads it: `JSON.parse` of the text, or the throw.
fn json_column(value: &Sql) -> Result<Value, Fault> {
    let text = match value {
        Sql::Null => return Ok(Value::Null),
        Sql::Text(text) => text.clone(),
        Sql::Integer(number) => number.to_string(),
        Sql::Real(number) => js::number(*number).to_string(),
        Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    };
    serde_json::from_str(&text).map_err(|error| Fault::Internal(format!("JSON.parse: {error}")))
}

/// A JSON value as JavaScript writes it back: every number as `JSON.stringify` writes it.
fn normalized(value: &Value) -> Value {
    match value {
        Value::Number(number) => number.as_f64().map_or(Value::Null, js::number),
        Value::Array(items) => Value::Array(items.iter().map(normalized).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), normalized(item)))
                .collect(),
        ),
        other => other.clone(),
    }
}

// ── The job's schemas (`packages/core/src/schemas/jobs.ts`, `webhook.ts`) ─

const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// `z.number().int().min(min).max(max)`.
fn int_between(value: Option<&Value>, min: f64, max: f64) -> Option<Value> {
    let x = value?.as_f64()?;
    (x.fract() == 0.0 && x.abs() <= MAX_SAFE && x >= min && x <= max).then(|| js::number(x))
}

/// `z.string().min(1)`.
fn filled(value: Option<&Value>) -> Option<Value> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(|text| Value::String(text.to_owned()))
}

/// `z.string().nullable().default(null)`.
fn text_or_null(value: Option<&Value>) -> Option<Value> {
    match value {
        None | Some(Value::Null) => Some(Value::Null),
        Some(Value::String(text)) => Some(Value::String(text.clone())),
        Some(_) => None,
    }
}

/// `JobScheduleSchema`.
fn parse_schedule(value: Option<&Value>) -> Option<Value> {
    let fields = value?.as_object()?;
    let hour = || int_between(fields.get("hour"), 0.0, 23.0);
    let minute = || int_between(fields.get("minute"), 0.0, 59.0);
    match fields.get("kind")?.as_str()? {
        "daily" => Some(json!({ "kind": "daily", "hour": hour()?, "minute": minute()? })),
        "weekly" => Some(json!({
            "kind": "weekly",
            "weekday": int_between(fields.get("weekday"), 0.0, 6.0)?,
            "hour": hour()?,
            "minute": minute()?,
        })),
        "cron" => Some(json!({ "kind": "cron", "expression": filled(fields.get("expression"))? })),
        _ => None,
    }
}

/// `WEBHOOK_PATH_PATTERN`: `/^[a-z0-9][a-z0-9-]{2,63}$/`.
fn is_webhook_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    (3..=64).contains(&bytes.len())
        && bytes
            .first()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// `WebhookMappingSchema.default(EMPTY_WEBHOOK_MAPPING)`.
fn parse_mapping(value: Option<&Value>) -> Option<Value> {
    let Some(value) = value else {
        return Some(json!({ "title": null, "body": null, "eventKey": null, "spec": {} }));
    };
    let fields = value.as_object()?;
    let spec = match fields.get("spec") {
        None => Map::new(),
        Some(Value::Object(spec)) if spec.values().all(Value::is_string) => spec.clone(),
        Some(_) => return None,
    };
    Some(json!({
        "title": text_or_null(fields.get("title"))?,
        "body": text_or_null(fields.get("body"))?,
        "eventKey": text_or_null(fields.get("eventKey"))?,
        "spec": spec,
    }))
}

/// `JobTriggerSchema.parse`: the trigger with its defaults, or `None` where zod throws.
fn parse_trigger(value: &Value) -> Option<Value> {
    let fields = value.as_object()?;
    match fields.get("kind")?.as_str()? {
        "manual" => Some(json!({ "kind": "manual" })),
        "schedule" => {
            let catch_up = match fields.get("catchUpWithinMinutes") {
                None => json!(180),
                some => int_between(some, 0.0, MAX_SAFE)?,
            };
            Some(json!({
                "kind": "schedule",
                "schedule": parse_schedule(fields.get("schedule"))?,
                "timeZone": filled(fields.get("timeZone"))?,
                "catchUpWithinMinutes": catch_up,
            }))
        }
        "from-discussion" => Some(json!({
            "kind": "from-discussion",
            "conversationId": filled(fields.get("conversationId"))?,
        })),
        "webhook" => {
            let path = fields
                .get("path")?
                .as_str()
                .filter(|path| is_webhook_path(path))?;
            let secret = fields
                .get("secret")?
                .as_str()
                .filter(|secret| js::length(secret) >= 32)?;
            Some(json!({
                "kind": "webhook",
                "path": path,
                "secret": secret,
                "mapping": parse_mapping(fields.get("mapping"))?,
            }))
        }
        "watch" => {
            let inputs = match fields.get("inputs") {
                None => json!({}),
                Some(Value::Object(inputs)) => normalized(&Value::Object(inputs.clone())),
                Some(_) => return None,
            };
            let wait = match fields.get("waitWhileOpen") {
                None => false,
                Some(Value::Bool(flag)) => *flag,
                Some(_) => return None,
            };
            Some(json!({
                "kind": "watch",
                "moduleId": filled(fields.get("moduleId"))?,
                "inputs": inputs,
                "everyMinutes": int_between(fields.get("everyMinutes"), 1.0, MAX_SAFE)?,
                "waitWhileOpen": wait,
            }))
        }
        _ => None,
    }
}

/// `JobTemplateSchema.parse`.
fn parse_template(value: &Value) -> Option<Value> {
    let fields = value.as_object()?;
    Some(json!({
        "type": filled(fields.get("type"))?,
        "title": filled(fields.get("title"))?,
        "body": text_or_null(fields.get("body"))?,
    }))
}

// ── A job (`toJob`) ─────────────────────────────────────────────────

const JOB_COLUMNS: &str = "id, project_id, name, trigger, pipeline_id, template, owner_id, paused_at, paused_reason, \
     budget_per_occurrence_cents, max_items_per_hour, runs_on, workspace_id, deleted_at, created_at, updated_at";

struct Job {
    /// The id as stored, for the reads keyed on it.
    key: Sql,
    workspace: Sql,
    /// `JobViewSchema`'s fields, as `toJob` makes them.
    view: Map<String, Value>,
}

impl Job {
    fn kind(&self) -> &str {
        self.view["trigger"]["kind"].as_str().unwrap_or_default()
    }

    fn deleted(&self) -> bool {
        !self.view["deletedAt"].is_null()
    }
}

fn to_job(row: Vec<Sql>) -> Result<Job, Fault> {
    let mut columns = row.into_iter();
    let mut next = || columns.next().unwrap_or(Sql::Null);
    let id = next();
    let project_id = next();
    let name = next();
    let trigger = json_column(&next())?;
    let trigger =
        parse_trigger(&trigger).ok_or_else(|| Fault::Internal("ZodError: the trigger".into()))?;
    let pipeline_id = next();
    let template = match json_column(&next())? {
        Value::Null => Value::Null,
        template => parse_template(&template)
            .ok_or_else(|| Fault::Internal("ZodError: the template".into()))?,
    };
    let owner_id = next();
    let paused_at = next();
    let paused_reason = match next() {
        Sql::Text(reason) if ["budget", "by hand", "watch"].contains(&reason.as_str()) => {
            Value::String(reason)
        }
        _ => Value::Null,
    };
    let budget = next();
    let max_items = next();
    let runs_on = match next() {
        Sql::Text(place) if place == "device" || place == "server" => Value::String(place),
        _ => Value::String("device".into()),
    };
    let workspace = next();
    let mut view = Map::new();
    view.insert("id".into(), js_value(id.clone()));
    view.insert("projectId".into(), js_value(project_id));
    view.insert("name".into(), js_value(name));
    view.insert("trigger".into(), trigger);
    view.insert("pipelineId".into(), js_value(pipeline_id));
    view.insert("template".into(), template);
    view.insert("ownerId".into(), js_value(owner_id));
    view.insert("pausedAt".into(), js_value(paused_at));
    view.insert("pausedReason".into(), paused_reason);
    view.insert("budgetPerOccurrenceCents".into(), js_value(budget));
    view.insert("maxItemsPerHour".into(), js_value(max_items));
    view.insert("runsOn".into(), runs_on);
    view.insert("workspaceId".into(), js_value(workspace.clone()));
    view.insert("deletedAt".into(), js_value(next()));
    view.insert("createdAt".into(), js_value(next()));
    view.insert("updatedAt".into(), js_value(next()));
    Ok(Job {
        key: id,
        workspace,
        view,
    })
}

/// `getJob`.
fn job_by_id(connection: &Connection, id: &str) -> Result<Option<Job>, Fault> {
    let found = rows(
        connection,
        &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1"),
        &[Sql::Text(id.to_owned())],
    )
    .map_err(sql)?;
    found.into_iter().next().map(to_job).transpose()
}

/// `activeProjectId`: the stored project when it is open, else the oldest open one.
fn active_project_id(connection: &Connection) -> Result<Option<String>, Fault> {
    let open: Vec<Sql> = rows(
        connection,
        "SELECT id, archived_at FROM projects ORDER BY created_at ASC",
        &[],
    )
    .map_err(sql)?
    .into_iter()
    .filter(|row| matches!(row.get(1), Some(Sql::Null)))
    .filter_map(|row| row.into_iter().next())
    .collect();
    let Some(first) = open.first() else {
        return Ok(None);
    };
    let stored = setting_in(connection, "ui.activeProjectId").map_err(sql)?;
    let chosen = match stored {
        Some(Value::String(stored)) => open
            .iter()
            .find(|id| matches!(id, Sql::Text(id) if *id == stored))
            .unwrap_or(first),
        _ => first,
    };
    match chosen {
        Sql::Text(id) => Ok(Some(id.clone())),
        other => Err(Fault::Internal(format!(
            "a project id that is not text: {other:?}"
        ))),
    }
}

// ── The summary (`jobs/summary.ts`) ─────────────────────────────────

/// `getItem(db, id)`: the item's key and title, joined to its type, its JSON parsed.
fn item_key_and_title(connection: &Connection, id: &Sql) -> Result<Option<(Value, Value)>, Fault> {
    let found = rows(
        connection,
        "SELECT items.id, items.key, items.title, items.spec FROM items \
         INNER JOIN item_types ON items.type_id = item_types.id WHERE items.id = ?1",
        std::slice::from_ref(id),
    )
    .map_err(sql)?;
    let Some(row) = found.into_iter().next() else {
        return Ok(None);
    };
    let mut columns = row.into_iter();
    let item_id = columns.next().unwrap_or(Sql::Null);
    let key = js_value(columns.next().unwrap_or(Sql::Null));
    let title = js_value(columns.next().unwrap_or(Sql::Null));
    json_column(&columns.next().unwrap_or(Sql::Null))?;
    for extension in rows(
        connection,
        "SELECT data FROM item_extensions WHERE item_id = ?1",
        &[item_id],
    )
    .map_err(sql)?
    {
        json_column(extension.first().unwrap_or(&Sql::Null))?;
    }
    Ok(Some((key, title)))
}

/// `nextRunAt`: a schedule's next occurrence after `now`, in its zone.
fn next_run_at(trigger: &Value, now: i64) -> Result<Value, Fault> {
    if trigger["kind"] != "schedule" {
        return Ok(Value::Null);
    }
    let compiled = desktop_schedule_rs::port::compile_schedule(trigger["schedule"].clone())
        .map_err(Fault::Internal)?
        .0;
    if compiled["ok"] != true {
        return Ok(Value::Null);
    }
    #[allow(clippy::cast_precision_loss)]
    let after = now as f64;
    let zone = trigger["timeZone"].as_str().unwrap_or_default().to_owned();
    desktop_schedule_rs::port::next_occurrence_after(compiled["fields"].clone(), after, zone)
        .map(|next| next.as_f64().map_or(Value::Null, js::number))
        .map_err(Fault::Thrown)
}

/// `watchStateOf`.
fn watch_state(connection: &Connection, job: &Job) -> Result<Value, Fault> {
    if job.kind() != "watch" {
        return Ok(Value::Null);
    }
    let found = rows(
        connection,
        "SELECT last_checked_at, last_answer, next_check_at, consecutive_failures, last_error, waiting_for_item_id \
         FROM job_watch_states WHERE job_id = ?1",
        std::slice::from_ref(&job.key),
    )
    .map_err(sql)?;
    let Some(row) = found.into_iter().next() else {
        return Ok(Value::Null);
    };
    let mut columns = row.into_iter().map(js_value);
    let mut next = || columns.next().unwrap_or(Value::Null);
    let mut state = Map::new();
    for key in [
        "lastCheckedAt",
        "lastAnswer",
        "nextCheckAt",
        "consecutiveFailures",
        "lastError",
        "waitingForItemId",
    ] {
        state.insert(key.into(), next());
    }
    let waiting = match &state["waitingForItemId"] {
        Value::Null => Value::Null,
        Value::String(id) => item_key_and_title(connection, &Sql::Text(id.clone()))?
            .map_or(Value::Null, |(key, _)| key),
        other => {
            item_key_and_title(connection, &json_to_sql(other))?.map_or(Value::Null, |(key, _)| key)
        }
    };
    state.insert("waitingForItemKey".into(), waiting);
    Ok(Value::Object(state))
}

/// A value read back from a row, bound again as SQLite stored it.
fn json_to_sql(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        Value::Bool(flag) => Sql::Integer(i64::from(*flag)),
        Value::Number(number) => number.as_i64().map_or_else(
            || Sql::Real(number.as_f64().unwrap_or(f64::NAN)),
            Sql::Integer,
        ),
        Value::String(text) => Sql::Text(text.clone()),
        other => Sql::Text(other.to_string()),
    }
}

/// `workspaceNameOf`: `workspaceLabel` of the job's repository, its config parsed by its kind's
/// schema.
fn workspace_name(connection: &Connection, job: &Job) -> Result<Value, Fault> {
    if matches!(job.workspace, Sql::Null) {
        return Ok(Value::Null);
    }
    let found = rows(
        connection,
        "SELECT kind, config FROM workspaces WHERE id = ?1",
        std::slice::from_ref(&job.workspace),
    )
    .map_err(sql)?;
    let Some(row) = found.into_iter().next() else {
        return Ok(Value::Null);
    };
    let mut columns = row.into_iter();
    let kind = columns.next().unwrap_or(Sql::Null);
    let config = json_column(&columns.next().unwrap_or(Sql::Null))?;
    let refused = || Fault::Internal("ZodError: the workspace's config".into());
    match &kind {
        Sql::Text(kind) if kind == "git-worktree" => {
            git_name(&config).map(Value::String).ok_or_else(refused)
        }
        Sql::Text(kind) if kind == "folder" => {
            folder_path(&config).map(Value::String).ok_or_else(refused)
        }
        _ => Ok(js_value(kind)),
    }
}

/// `GitWorkspaceConfigSchema.parse(config).name`.
fn git_name(config: &Value) -> Option<String> {
    let config = config.as_object()?;
    let absent_or = |key: &str, holds: &dyn Fn(&Value) -> bool| config.get(key).is_none_or(holds);
    let text_or_null = |value: &Value| value.is_null() || value.is_string();
    let minutes = |value: &Value| {
        value
            .as_f64()
            .is_some_and(|minutes| minutes.fract() == 0.0 && (1.0..=120.0).contains(&minutes))
    };
    let holds = config.get("repoPath").is_some_and(Value::is_string)
        && absent_or("description", &text_or_null)
        && absent_or("baseBranch", &Value::is_string)
        && absent_or("testCommand", &text_or_null)
        && absent_or("lintCommand", &text_or_null)
        && absent_or("buildCommand", &text_or_null)
        && absent_or("checkTimeoutMinutes", &minutes)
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
        });
    config
        .get("name")
        .and_then(Value::as_str)
        .filter(|_| holds)
        .map(str::to_owned)
}

/// `FolderWorkspaceConfigSchema.parse(config).path`.
fn folder_path(config: &Value) -> Option<String> {
    let config = config.as_object()?;
    if !config.get("perItemSubfolder").is_none_or(Value::is_boolean) {
        return None;
    }
    config
        .get("path")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// `jobSummary(db, job, now)`.
fn summary(connection: &Connection, job: &Job, now: i64) -> Result<Value, Fault> {
    let newest = |status: Option<&str>| -> Result<Option<Vec<Sql>>, Fault> {
        let mut parameters = vec![job.key.clone()];
        let filter = match status {
            Some(status) => {
                parameters.push(Sql::Text(status.into()));
                " AND status = ?2"
            }
            None => "",
        };
        let found = rows(
            connection,
            &format!(
                "SELECT status, fired_at FROM job_occurrences WHERE job_id = ?1{filter} \
                 ORDER BY due_at DESC, id DESC LIMIT 1"
            ),
            &parameters,
        )
        .map_err(sql)?;
        Ok(found.into_iter().next())
    };
    let latest = newest(None)?;
    let last_fired = newest(Some("fired"))?;
    let mut view = job.view.clone();
    view.insert("nextRunAt".into(), next_run_at(&job.view["trigger"], now)?);
    view.insert(
        "lastRunAt".into(),
        last_fired
            .and_then(|row| row.into_iter().nth(1))
            .map_or(Value::Null, js_value),
    );
    view.insert(
        "lastStatus".into(),
        latest
            .and_then(|row| row.into_iter().next())
            .map_or(Value::Null, js_value),
    );
    view.insert("watch".into(), watch_state(connection, job)?);
    view.insert("workspaceName".into(), workspace_name(connection, job)?);
    Ok(Value::Object(view))
}

// ── The response schema ─────────────────────────────────────────────

fn is_number(value: &Value) -> bool {
    value.is_number()
}

fn is_number_or_null(value: &Value) -> bool {
    value.is_null() || value.is_number()
}

fn is_string_or_null(value: &Value) -> bool {
    value.is_null() || value.is_string()
}

fn one_of(value: &Value, allowed: &[&str]) -> bool {
    value.as_str().is_some_and(|text| allowed.contains(&text))
}

const STATUSES: [&str; 3] = ["fired", "skipped", "failed"];

/// `JobSummarySchema`, of what `jobSummary` made. The trigger, template, pause reason and
/// placement were parsed on the way in.
fn summary_holds(summary: &Value) -> bool {
    let field = |key: &str| summary.get(key).unwrap_or(&Value::Null);
    let watch_holds = |watch: &Value| {
        watch.is_null()
            || (is_number_or_null(&watch["lastCheckedAt"])
                && is_string_or_null(&watch["lastAnswer"])
                && is_number_or_null(&watch["nextCheckAt"])
                && watch["consecutiveFailures"]
                    .as_f64()
                    .is_some_and(|count| count.fract() == 0.0 && count.abs() <= MAX_SAFE)
                && is_string_or_null(&watch["lastError"])
                && is_string_or_null(&watch["waitingForItemId"])
                && is_string_or_null(&watch["waitingForItemKey"]))
    };
    field("id").is_string()
        && is_string_or_null(field("projectId"))
        && field("name").is_string()
        && is_string_or_null(field("pipelineId"))
        && field("ownerId").is_string()
        && is_number_or_null(field("pausedAt"))
        && is_number_or_null(field("budgetPerOccurrenceCents"))
        && is_number_or_null(field("maxItemsPerHour"))
        && is_string_or_null(field("workspaceId"))
        && is_number_or_null(field("deletedAt"))
        && is_number(field("createdAt"))
        && is_number(field("updatedAt"))
        && is_number_or_null(field("nextRunAt"))
        && is_number_or_null(field("lastRunAt"))
        && (field("lastStatus").is_null() || one_of(field("lastStatus"), &STATUSES))
        && watch_holds(field("watch"))
        && is_string_or_null(field("workspaceName"))
}

// ── The channels ────────────────────────────────────────────────────

/// `listJobsCommand`.
fn list_jobs(store: &Store, now: i64, scope: &Scope) -> Handled {
    read(store, |connection| {
        let jobs: Vec<Job> = match scope {
            Scope::Pipeline(pipeline) => rows(
                connection,
                &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE deleted_at IS NULL ORDER BY created_at ASC, id ASC"),
                &[],
            )
            .map_err(sql)?
            .into_iter()
            .map(to_job)
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|job| job.view["pipelineId"].as_str() == Some(pipeline.as_str()))
            .collect(),
            Scope::Active | Scope::Project(_) => {
                let project = match scope {
                    Scope::Project(project) => project.clone(),
                    _ => active_project_id(connection)?,
                };
                let (filter, parameters) = match project {
                    None => ("project_id IS NULL", Vec::new()),
                    Some(project) => ("project_id = ?1", vec![Sql::Text(project)]),
                };
                rows(
                    connection,
                    &format!(
                        "SELECT {JOB_COLUMNS} FROM jobs WHERE ({filter} AND deleted_at IS NULL) \
                         ORDER BY created_at DESC, id DESC"
                    ),
                    &parameters,
                )
                .map_err(sql)?
                .into_iter()
                .map(to_job)
                .collect::<Result<Vec<_>, _>>()?
            }
        };
        let summaries = jobs
            .iter()
            .filter(|job| job.kind() != "from-discussion")
            .map(|job| summary(connection, job, now))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(summaries
            .iter()
            .all(summary_holds)
            .then(|| json!({ "jobs": summaries })))
    })
}

/// `getJobCommand`.
fn get_job(store: &Store, now: i64, job_id: &str) -> Handled {
    read(store, |connection| {
        let job = job_by_id(connection, job_id)?;
        let Some(job) = job.filter(|job| !job.deleted() && job.kind() != "from-discussion") else {
            return Ok(Some(
                json!({ "job": null, "occurrences": [], "checks": [] }),
            ));
        };
        let summary = summary(connection, &job, now)?;
        let (occurrences, occurrences_hold) = occurrence_rows(connection, &job)?;
        let checks = recent_checks(connection, &job)?;
        Ok((summary_holds(&summary) && occurrences_hold)
            .then(|| json!({ "job": summary, "occurrences": occurrences, "checks": checks })))
    })
}

/// `occurrenceRows`: the history newest first, and whether every row holds to
/// `JobOccurrenceRowSchema`.
fn occurrence_rows(connection: &Connection, job: &Job) -> Result<(Vec<Value>, bool), Fault> {
    let found = rows(
        connection,
        "SELECT id, job_id, due_at, fired_at, status, reason, item_id, offer_comment_id FROM job_occurrences \
         WHERE job_id = ?1 ORDER BY due_at DESC, id DESC",
        std::slice::from_ref(&job.key),
    )
    .map_err(sql)?;
    let mut holds = true;
    let mut out = Vec::with_capacity(found.len());
    for row in found {
        let item_id = row.get(6).cloned().unwrap_or(Sql::Null);
        let mut fields = Map::new();
        for (key, value) in [
            "id",
            "jobId",
            "dueAt",
            "firedAt",
            "status",
            "reason",
            "itemId",
            "offerCommentId",
        ]
        .into_iter()
        .zip(row)
        {
            fields.insert(key.into(), js_value(value));
        }
        let item = match &item_id {
            Sql::Null => None,
            id => item_key_and_title(connection, id)?.map(|found| (id.clone(), found)),
        };
        let (key, title, cost, duration) = match item {
            None => (Value::Null, Value::Null, 0.0, None),
            Some((id, (key, title))) => (
                key,
                title,
                cost_cents(connection, &id)?,
                run_duration(connection, &id)?,
            ),
        };
        holds &= cost.is_finite() && duration.is_none_or(f64::is_finite);
        fields.insert("itemKey".into(), key);
        fields.insert("itemTitle".into(), title);
        fields.insert("costCents".into(), js::number(cost));
        fields.insert(
            "durationMs".into(),
            duration.map_or(Value::Null, js::number),
        );
        let field = |key: &str| fields.get(key).unwrap_or(&Value::Null);
        holds &= field("id").is_string()
            && field("jobId").is_string()
            && is_number(field("dueAt"))
            && is_number_or_null(field("firedAt"))
            && one_of(field("status"), &STATUSES)
            && is_string_or_null(field("reason"))
            && is_string_or_null(field("itemId"))
            && is_string_or_null(field("offerCommentId"))
            && is_string_or_null(field("itemKey"))
            && is_string_or_null(field("itemTitle"));
        out.push(Value::Object(fields));
    }
    Ok((out, holds))
}

/// A sum as better-sqlite3 hands it over: `null` for no rows.
fn total(connection: &Connection, query: &str, item: &Sql) -> Result<f64, Fault> {
    let found = rows(connection, query, std::slice::from_ref(item)).map_err(sql)?;
    Ok(match found.first().and_then(|row| row.first()) {
        None | Some(Sql::Null) => 0.0,
        Some(value) => js::sql_to_number(value.into()),
    })
}

/// `sumCostCentsForItem`: its runs' cents and its side calls' microcents, rounded to cents, the
/// item's preview spend left out.
fn cost_cents(connection: &Connection, item: &Sql) -> Result<f64, Fault> {
    let runs = total(
        connection,
        "SELECT sum(runs.cost_cents) FROM runs JOIN items ON items.id = runs.item_id \
         WHERE runs.item_id = ?1 AND items.preview_at IS NULL",
        item,
    )?;
    let side_calls = total(
        connection,
        "SELECT sum(side_calls.cost_microcents) FROM side_calls INNER JOIN items ON items.id = side_calls.item_id \
         WHERE side_calls.item_id = ?1 AND items.preview_at IS NULL",
        item,
    )?;
    Ok(runs + js::math_round(side_calls / 1_000_000.0))
}

/// `runDurationMs`: what its finished runs took, or `None` when none has finished. Each run is
/// read whole (`listRunsForItem`), so its JSON is parsed.
fn run_duration(connection: &Connection, item: &Sql) -> Result<Option<f64>, Fault> {
    let found = rows(
        connection,
        "SELECT started_at, ended_at, dispatched_in, result, verification, checks FROM runs \
         WHERE item_id = ?1 ORDER BY id ASC",
        std::slice::from_ref(item),
    )
    .map_err(sql)?;
    let runs = found
        .into_iter()
        .map(|row| {
            for column in &row[2..] {
                json_column(column)?;
            }
            Ok((row[0].clone(), row[1].clone()))
        })
        .collect::<Result<Vec<_>, Fault>>()?;
    let mut total = 0.0;
    let mut any = false;
    for (started, ended) in runs {
        if matches!(started, Sql::Null) || matches!(ended, Sql::Null) {
            continue;
        }
        let took = js::sql_to_number((&ended).into()) - js::sql_to_number((&started).into());
        // `Math.max(0, x)`: NaN when either is.
        total += if took.is_nan() {
            f64::NAN
        } else {
            took.max(0.0)
        };
        any = true;
    }
    Ok(any.then_some(total))
}

/// `recentWatchChecks`: a watch job's twenty newest checks, each with the items it filed, held
/// to `JobWatchCheckBriefSchema` (which drops the output).
fn recent_checks(connection: &Connection, job: &Job) -> Result<Vec<Value>, Fault> {
    if job.kind() != "watch" {
        return Ok(Vec::new());
    }
    let found = rows(
        connection,
        "SELECT id, job_id, started_at, ended_at, answer, detail, finding_count, filed_item_ids FROM job_watch_checks \
         WHERE job_id = ?1 ORDER BY started_at DESC, id DESC LIMIT 20",
        std::slice::from_ref(&job.key),
    )
    .map_err(sql)?;
    let refused = || Fault::Internal("ZodError: a watch check".into());
    let mut checks = Vec::with_capacity(found.len());
    for row in found {
        let mut columns = row.into_iter();
        let mut check = Map::new();
        for key in [
            "id",
            "jobId",
            "startedAt",
            "endedAt",
            "answer",
            "detail",
            "findingCount",
        ] {
            check.insert(key.into(), js_value(columns.next().unwrap_or(Sql::Null)));
        }
        let filed = normalized(&json_column(&columns.next().unwrap_or(Sql::Null))?);
        let Value::Array(ids) = &filed else {
            return Err(Fault::Internal(
                "TypeError: check.filedItemIds.map is not a function".into(),
            ));
        };
        let mut items = Vec::with_capacity(ids.len());
        for id in ids {
            let found = item_key_and_title(connection, &json_to_sql(id))?;
            let (key, title) = found.unwrap_or((Value::Null, Value::Null));
            items.push(json!({ "id": id, "key": key, "title": title }));
        }
        let field = |key: &str| check.get(key).unwrap_or(&Value::Null);
        let holds = field("id").is_string()
            && field("jobId").is_string()
            && is_number(field("startedAt"))
            && is_number(field("endedAt"))
            && field("answer").is_string()
            && field("detail").is_string()
            && field("findingCount")
                .as_f64()
                .is_some_and(|count| count.fract() == 0.0 && count.abs() <= MAX_SAFE)
            && ids.iter().all(Value::is_string)
            && items
                .iter()
                .all(|item| is_string_or_null(&item["key"]) && is_string_or_null(&item["title"]));
        if !holds {
            return Err(refused());
        }
        check.insert("filedItemIds".into(), filed.clone());
        check.insert("filedItems".into(), Value::Array(items));
        checks.push(Value::Object(check));
    }
    Ok(checks)
}

/// `pauseJobCommand`: `setJobPaused(db, id, Date.now(), "by hand")`, then the summary.
fn pause_job(store: &Store, writer: &Writer, job_id: &str) -> Handled {
    let paused_at = writer.now();
    let updated_at = writer.now();
    let row = writer.write(|transaction| {
        let mut statement = transaction.prepare(&format!(
            "UPDATE jobs SET paused_at = ?1, paused_reason = 'by hand', updated_at = ?2 WHERE id = ?3 \
             RETURNING {JOB_COLUMNS}"
        ))?;
        let width = statement.column_count();
        let mut found = statement.query_map((paused_at, updated_at, job_id), |row| {
            (0..width).map(|index| row.get::<_, Sql>(index)).collect::<rusqlite::Result<Vec<Sql>>>()
        })?;
        found.next().transpose()
    })?;
    let Some(row) = row else {
        return Ok(Some(json!({ "job": null })));
    };
    let job = to_job(row)?;
    let now = writer.now();
    read(store, |connection| {
        let summary = summary(connection, &job, now)?;
        Ok(summary_holds(&summary).then(|| json!({ "job": summary })))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers_are_parsed_with_their_defaults() {
        assert_eq!(
            parse_trigger(
                &json!({ "kind": "schedule", "schedule": { "kind": "daily", "hour": 8.0, "minute": 0 }, "timeZone": "UTC", "x": 1 })
            ),
            Some(
                json!({ "kind": "schedule", "schedule": { "kind": "daily", "hour": 8, "minute": 0 }, "timeZone": "UTC", "catchUpWithinMinutes": 180 })
            )
        );
        assert_eq!(
            parse_trigger(
                &json!({ "kind": "schedule", "schedule": { "kind": "daily", "hour": 24, "minute": 0 }, "timeZone": "UTC" })
            ),
            None
        );
        assert_eq!(
            parse_trigger(&json!({ "kind": "webhook", "path": "ab", "secret": "s".repeat(32) })),
            None
        );
        assert_eq!(
            parse_trigger(&json!({ "kind": "webhook", "path": "abc", "secret": "s".repeat(31) })),
            None
        );
        assert_eq!(
            parse_trigger(
                &json!({ "kind": "webhook", "path": "a-c", "secret": "s".repeat(32), "mapping": { "spec": { "a": "b" } } })
            ),
            Some(
                json!({ "kind": "webhook", "path": "a-c", "secret": "s".repeat(32), "mapping": { "title": null, "body": null, "eventKey": null, "spec": { "a": "b" } } })
            )
        );
        assert_eq!(
            parse_trigger(&json!({ "kind": "watch", "moduleId": "m", "everyMinutes": 0 })),
            None
        );
        assert_eq!(
            parse_trigger(
                &json!({ "kind": "watch", "moduleId": "m", "everyMinutes": 2, "inputs": [] })
            ),
            None
        );
        assert_eq!(
            parse_trigger(&json!({ "kind": "from-discussion", "conversationId": "" })),
            None
        );
        assert_eq!(parse_trigger(&json!({ "kind": "other" })), None);
        assert_eq!(parse_trigger(&json!([])), None);
    }

    #[test]
    fn templates_are_parsed() {
        assert_eq!(
            parse_template(&json!({ "type": "bug", "title": "t", "extra": 1 })),
            Some(json!({ "type": "bug", "title": "t", "body": null }))
        );
        assert_eq!(parse_template(&json!({ "type": "", "title": "t" })), None);
        assert_eq!(
            parse_template(&json!({ "type": "bug", "title": "t", "body": 5 })),
            None
        );
    }
}
