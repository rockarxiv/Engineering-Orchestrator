//! Jobs and the schedule, answered in Rust (`src/ported/PORTING.md`): the candidates are
//! `jobs:list`, `jobs:get`, `jobs:pause`, the job writes `operations_writes.rs` left (`jobs:create`,
//! `jobs:update`, `jobs:regenerateSecret`, `jobs:resume`, `jobs:delete`, `jobs:runNow`,
//! `jobs:testEvent`), and the time-zone and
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
//! - `jobs:checks` — `jobChecksCommand` (W8 C3): a watch job's checks newest first, a page at a
//!   time (`listWatchChecks`: one more than the page, after the check `before` names, none when
//!   it names none of the job's), each with its output and the items it filed (`watchCheckRow`),
//!   and the next page's cursor; none for a job deleted, a conversation's, or not a watch job.
//! - `jobs:cost` — `jobCostCommand`: the runs and side calls of every item the job's occurrences
//!   filed (`jobCostCents`, `sumCostCentsForItems`), previews left out.
//! - `jobs:events` — `jobEventsCommand`: a job's deliveries newest first (`listJobEvents`, an
//!   outcome this version does not know read as `malformed`), each with its item's key and title,
//!   the events still held (`heldEventCount`: held, and no `created` or `refused` row for the same
//!   key), and the newest payload that is not empty; none for a job deleted or never made.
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
//! The writes (`WRITES`), each answered as its registration answers (`ipc/handlers.ts`): the
//! saves and the delete announce `config:changed` (`announcePipeline`) once the handler has
//! answered, whether or not it saved anything, and before the answer is held to its schema.
//!
//! - `jobs:create` — `createJobCommand` (`ipc/jobCommands.ts`) and `createJob`
//!   (`jobs/jobs.ts`): the project asked about or the active one (`scopeOf`), the name trimmed,
//!   the owner the local person (`localPerson`, which throws where its row is missing), a
//!   conversation's job found again or made (`jobForConversation`), and every other job checked
//!   before it is written (`checkFireable`, then `templateRefusal`), written (`insertJob`) and
//!   answered with its summary and `moduleRulesNotice`.
//! - `jobs:update` — `updateJobCommand` and `updateJob`: the patch merged over the stored job and
//!   the result checked as a new one is, then `updateJobRow`, which rewrites the merged name,
//!   trigger, pipeline, template and repository (and whatever else the patch names), and drops
//!   the webhook waivers no webhook job files onto any more (`dropWebhookWaiversWithoutEntry`:
//!   the trigger it writes is always defined, so always).
//! - `jobs:regenerateSecret` — `regenerateWebhookSecretCommand` (`ipc/jobWebhookCommands.ts`): a
//!   webhook job's trigger with a fresh secret (`mintWebhookSecret`: 32 random bytes, in hex)
//!   saved through `updateJob`, refused for the same reasons a save is. Answered with the
//!   summary and no notice, and no push.
//! - `jobs:resume` — `resumeJobCommand`: `setJobPaused(db, id, null)` (the moment and the reason
//!   cleared, `updated_at` now), then the summary, for a job that is not a watch job.
//! - `jobs:delete` — `deleteJobCommand` and `deleteJob`: a conversation's job archives its
//!   conversation, "archive its items" archives each live item its occurrences fired (once each,
//!   oldest first), and `markJobDeleted` stamps the tombstone and drops orphaned webhook waivers.
//!   `items:changed` is pushed when a job was deleted, then `config:changed`.
//!
//! What `checkFireable` and `templateRefusal` read is the database: the other live jobs (a webhook
//! address is one job's), the schedule's zone and calendar (`isKnownTimeZone`, `compileSchedule`,
//! through `desktop-schedule-rs`), the pipeline, the item type as `resolveItemType` resolves it
//! over `item_types` (the project's own or the installation's; a type a pack ships is a row there),
//! the repository rules (`jobRepositoryProblem`, with `stepPickedWorkspace` and `worksOnABranch`
//! for the entry step) and the pipeline's data entry rules (`arrivalRefusal`: `entryRefusal` with
//! the core kinds and the developer pack's `jira_key`, [`registry::entry_rule_kinds`]). A
//! `module` rule is not judged there, only named in the notice (`moduleRulesApply`).
//!
//! Answered here since rust/W8.md LE-1, with what the TypeScript reaches beyond the database
//! asked of whoever can answer it:
//!
//! - a watch job's save: `watchTriggerProblem` (`watch_trigger_problem`) checks the module's
//!   manifest and inputs against the module catalogue's rules (`moduleInputProblems`) and asks
//!   the backend whether the project is the record's (`isProjectReplica`).
//! - a save whose pipeline's entry step is retired: `entryRulesForArrival` judges the version an
//!   arrival is bound to (`versionForArrival`, which may file one, EO-327).
//! - a replica's saves, regenerates and deletes: `isReplica` is asked of the backend, and
//!   `dropWebhookWaiversWithoutEntry` leaves the waivers alone where the record publishes the
//!   pipelines section.
//!
//! Handed back to the backend unchanged (`Writer::forward`) where the core has not reached the
//! writer (`Writer::on_reach`, which the core does where it owns its job scheduler):
//!
//! - a save that asks where the job runs: `jobs:create` with a `runsOn`, and `jobs:update` whose
//!   `runsOn` differs from the stored job's. `refusePlacement` asks how each backend is signed in
//!   and lists the personal module secrets' names; the core's job scheduler answers it
//!   (`jobs.placementRefusal`, over `placement_for_job`) where it owns the runtimes too.
//! - resuming a watch job: `resumeWatch` resets its watch state here, and kicks the watch intake
//!   loop, which is the core's (`jobs.kickWatch`) or the backend's.
//! - `jobs:regenerateSecret` on a platform the shell has no random source for.
//!
//! Left with the backend:
//!
//! - `jobs:runNow` — fires the job: the pipeline's module entry rules run in the module host
//!   (`jobEntryVerdicts`), and a filed item wakes the engine (`notifyStateChange`). Answered by the
//!   core's job scheduler where the core owns both (`core/jobs/run_now.rs`, W8 C3).
//! - `jobs:testEvent` — signs a sample delivery and hands it to `receiveWebhook`, which stores its
//!   payload as an attachment on disk and wakes the engine. Answered by the core's job scheduler
//!   where the core owns both (`core/jobs/test_event.rs`, W8 LC-2).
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
use crate::core::ids::Ids;
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 6] = [
    "jobs:list",
    "jobs:get",
    "jobs:pause",
    "jobs:checks",
    "jobs:cost",
    "jobs:events",
];

/// The writes made here (the module's doc comment says which requests go back to the backend).
pub const WRITES: [&str; 5] = [
    "jobs:create",
    "jobs:update",
    "jobs:regenerateSecret",
    "jobs:resume",
    "jobs:delete",
];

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
        // W8 C3's three reads of the Job page.
        .with("jobs:checks", {
            let store = Arc::clone(&store);
            move |request: Request| -> Answer {
                respond(&request, check_checks, |input| job_checks(&store, &input))
            }
        })
        .with("jobs:cost", {
            let store = Arc::clone(&store);
            move |request: Request| -> Answer {
                respond(&request, check_job_id, |job_id| job_cost(&store, &job_id))
            }
        })
        .with("jobs:events", {
            let store = Arc::clone(&store);
            move |request: Request| -> Answer {
                respond(&request, check_events, |(job_id, limit)| {
                    job_events(&store, &job_id, limit)
                })
            }
        })
        .with("jobs:pause", {
            let (store, writer) = (Arc::clone(&store), Arc::clone(&writer));
            move |request: Request| -> Answer {
                respond(&request, check_job_id, |job_id| {
                    pause_job(&store, &writer, &job_id)
                })
            }
        })
        .with("jobs:create", {
            let writer = Arc::clone(&writer);
            move |request: Request| -> Answer { create_job(Arc::clone(&writer), request) }
        })
        .with("jobs:update", {
            let writer = Arc::clone(&writer);
            move |request: Request| -> Answer { update_job_channel(Arc::clone(&writer), request) }
        })
        .with("jobs:regenerateSecret", {
            let writer = Arc::clone(&writer);
            move |request: Request| -> Answer { regenerate_secret(Arc::clone(&writer), request) }
        })
        .with("jobs:resume", {
            let writer = Arc::clone(&writer);
            move |request: Request| -> Answer { resume_job(Arc::clone(&writer), request) }
        })
        .with("jobs:delete", move |request: Request| -> Answer {
            delete_job(Arc::clone(&writer), request)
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
pub(crate) fn parse_mapping(value: Option<&Value>) -> Option<Value> {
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
pub(crate) fn parse_trigger(value: &Value) -> Option<Value> {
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
            // zod counts a string's code points against its minimum.
            let secret = fields
                .get("secret")?
                .as_str()
                .filter(|secret| secret.chars().count() >= 32)?;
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
pub(crate) fn parse_template(value: &Value) -> Option<Value> {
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

/// `ItemOrigin`: which job filed an item, from the occurrence that fired it (`originOfItem`,
/// `originIndex` in `jobs/origin.ts`), for the board and the item page where the core answers
/// them whole (rust/W8.md LF-1). `None` where the job is gone.
fn origin_of(
    connection: &Connection,
    jobs: &mut std::collections::HashMap<String, Option<Job>>,
    occurrence: &[Sql],
    finding_keys: &std::collections::HashMap<String, Value>,
) -> Result<Option<Value>, Fault> {
    let (Sql::Text(occurrence_id), Sql::Text(job_id), Sql::Text(item_id)) =
        (&occurrence[0], &occurrence[1], &occurrence[2])
    else {
        return Ok(None);
    };
    if !jobs.contains_key(job_id) {
        let job = job_by_id(connection, job_id)?;
        jobs.insert(job_id.clone(), job);
    }
    let Some(Some(job)) = jobs.get(job_id) else {
        return Ok(None);
    };
    let kind = job.kind().to_owned();
    let finding_key = if kind == "watch" {
        finding_keys.get(item_id).cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    Ok(Some(json!({
        "jobId": job.view["id"],
        "jobName": job.view["name"],
        "trigger": kind,
        "occurrenceId": occurrence_id,
        "firedAt": js_value(occurrence[3].clone()),
        "costCents": js::number(cost_cents(connection, &Sql::Text(item_id.clone()))?),
        "findingKey": finding_key,
    })))
}

/// `eventKeysForItems(db, itemIds)`: the key of the finding each item was `created` for.
fn finding_keys(
    connection: &Connection,
    item_ids: &[String],
) -> Result<std::collections::HashMap<String, Value>, Fault> {
    let mut keys = std::collections::HashMap::new();
    if item_ids.is_empty() {
        return Ok(keys);
    }
    let marks = vec!["?"; item_ids.len()].join(", ");
    let parameters: Vec<Sql> = item_ids.iter().map(|id| Sql::Text(id.clone())).collect();
    for row in rows(
        connection,
        &format!(
            "SELECT item_id, event_key FROM job_events WHERE (outcome = 'created' AND item_id IN ({marks}))"
        ),
        &parameters,
    )
    .map_err(sql)?
    {
        if let Sql::Text(item_id) = &row[0] {
            keys.insert(item_id.clone(), js_value(row[1].clone()));
        }
    }
    Ok(keys)
}

/// `originIndex(db, itemIds)`: the origin of each item a job filed, by item id, the earliest fired
/// occurrence first.
pub(crate) fn origin_index(
    connection: &Connection,
    item_ids: &[String],
) -> Result<std::collections::HashMap<String, Value>, String> {
    let mut origins = std::collections::HashMap::new();
    if item_ids.is_empty() {
        return Ok(origins);
    }
    let found = (|| -> Result<(), Fault> {
        let keys = finding_keys(connection, item_ids)?;
        let marks = vec!["?"; item_ids.len()].join(", ");
        let parameters: Vec<Sql> = item_ids.iter().map(|id| Sql::Text(id.clone())).collect();
        let mut jobs = std::collections::HashMap::new();
        for occurrence in rows(
            connection,
            &format!(
                "SELECT id, job_id, item_id, fired_at FROM job_occurrences \
                 WHERE (item_id IN ({marks}) AND status = 'fired') ORDER BY due_at, id"
            ),
            &parameters,
        )
        .map_err(sql)?
        {
            let Sql::Text(item_id) = &occurrence[2] else {
                continue;
            };
            if origins.contains_key(item_id) {
                continue;
            }
            if let Some(origin) = origin_of(connection, &mut jobs, &occurrence, &keys)? {
                origins.insert(item_id.clone(), origin);
            }
        }
        Ok(())
    })();
    found.map_err(fault_text)?;
    Ok(origins)
}

/// `originOfItem(db, itemId)`: the item's origin, or `null`.
pub(crate) fn origin_of_item(connection: &Connection, item_id: &str) -> Result<Value, String> {
    let found = (|| -> Result<Value, Fault> {
        let Some(occurrence) = rows(
            connection,
            "SELECT id, job_id, item_id, fired_at FROM job_occurrences \
             WHERE (item_id = ?1 AND status = 'fired') ORDER BY due_at, id LIMIT 1",
            &[Sql::Text(item_id.to_owned())],
        )
        .map_err(sql)?
        .into_iter()
        .next() else {
            return Ok(Value::Null);
        };
        let keys = finding_keys(connection, &[item_id.to_owned()])?;
        Ok(origin_of(
            connection,
            &mut std::collections::HashMap::new(),
            &occurrence,
            &keys,
        )?
        .unwrap_or(Value::Null))
    })();
    found.map_err(fault_text)
}

fn fault_text(fault: Fault) -> String {
    match fault {
        Fault::Thrown(said) | Fault::Internal(said) => said,
    }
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
    match &kind {
        Sql::Text(name) if name == "git-worktree" || name == "folder" => {
            workspace_label(&kind, &config).map(Value::String)
        }
        _ => Ok(js_value(kind)),
    }
}

/// `workspaceLabel(getWorkspace(…))`: a repository's name, a folder's path, or the kind; the
/// config parsed by its kind's schema, which throws for a git or folder config it refuses.
fn workspace_label(kind: &Sql, config: &Value) -> Result<String, Fault> {
    let refused = || Fault::Internal("ZodError: the workspace's config".into());
    match kind {
        Sql::Text(kind) if kind == "git-worktree" => git_name(config).ok_or_else(refused),
        Sql::Text(kind) if kind == "folder" => folder_path(config).ok_or_else(refused),
        other => Ok(js_text(&js_value(other.clone()))),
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

/// `jobs:checks`' payload: `{ jobId, limit: z.number().int().min(1).max(200).default(50),
/// before: z.string().optional() }`.
struct ChecksInput {
    job_id: String,
    limit: i64,
    before: Option<String>,
}

fn check_checks(payload: Option<&Value>) -> Result<ChecksInput, Vec<String>> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let job_id = match fields.get("jobId") {
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    };
    let limit = match fields.get("limit") {
        None => Some(json!(50)),
        value => z_int(value, 1, Some(200), &mut issues),
    };
    let before = match fields.get("before") {
        None => Some(None),
        Some(Value::String(before)) => Some(Some(before.clone())),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    };
    match (job_id, limit, before) {
        (Some(job_id), Some(limit), Some(before)) if issues.is_empty() => Ok(ChecksInput {
            job_id,
            limit: limit.as_i64().unwrap_or(50),
            before,
        }),
        _ => Err(issues),
    }
}

/// `jobs:events`' payload: `{ jobId, limit: z.number().int().min(1).max(500).default(100) }`.
fn check_events(payload: Option<&Value>) -> Result<(String, i64), Vec<String>> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let job_id = match fields.get("jobId") {
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    };
    let limit = match fields.get("limit") {
        None => Some(json!(100)),
        value => z_int(value, 1, Some(500), &mut issues),
    };
    match (job_id, limit) {
        (Some(job_id), Some(limit)) if issues.is_empty() => {
            Ok((job_id, limit.as_i64().unwrap_or(100)))
        }
        _ => Err(issues),
    }
}

/// `jobChecksCommand`: the page, and the cursor of the page after it.
fn job_checks(store: &Store, input: &ChecksInput) -> Handled {
    read(store, |connection| {
        let none = || Ok(Some(json!({ "checks": [], "nextBefore": null })));
        let Some(job) = job_by_id(connection, &input.job_id)? else {
            return none();
        };
        if job.deleted() || job.kind() != "watch" {
            return none();
        }
        let columns = "id, job_id, started_at, ended_at, answer, detail, finding_count, filed_item_ids, output";
        let found = match &input.before {
            None => rows(
                connection,
                &format!(
                    "SELECT {columns} FROM job_watch_checks WHERE job_id = ?1 \
                     ORDER BY started_at DESC, id DESC LIMIT ?2"
                ),
                &[job.key.clone(), Sql::Integer(input.limit + 1)],
            ),
            Some(before) => {
                let cursor = rows(
                    connection,
                    "SELECT id, started_at FROM job_watch_checks WHERE job_id = ?1 AND id = ?2",
                    &[job.key.clone(), Sql::Text(before.clone())],
                )
                .map_err(sql)?;
                let Some(cursor) = cursor.into_iter().next() else {
                    return none();
                };
                rows(
                    connection,
                    &format!(
                        "SELECT {columns} FROM job_watch_checks WHERE job_id = ?1 \
                         AND (started_at < ?2 OR (started_at = ?2 AND id < ?3)) \
                         ORDER BY started_at DESC, id DESC LIMIT ?4"
                    ),
                    &[
                        job.key.clone(),
                        cursor[1].clone(),
                        cursor[0].clone(),
                        Sql::Integer(input.limit + 1),
                    ],
                )
            }
        }
        .map_err(sql)?;
        let more = i64::try_from(found.len()).unwrap_or(i64::MAX) > input.limit;
        let mut checks = Vec::new();
        for row in found
            .into_iter()
            .take(usize::try_from(input.limit).unwrap_or(usize::MAX))
        {
            let Some(check) = watch_check_row(connection, row)? else {
                return Ok(None);
            };
            checks.push(check);
        }
        let next = if more {
            checks
                .last()
                .map_or(Value::Null, |check| check["id"].clone())
        } else {
            Value::Null
        };
        Ok(Some(json!({ "checks": checks, "nextBefore": next })))
    })
}

/// `watchCheckRow`, held to `JobWatchCheckRowSchema` (`None` where it fails): the check with its
/// output, and each item it filed by key and title.
fn watch_check_row(connection: &Connection, row: Vec<Sql>) -> Result<Option<Value>, Fault> {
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
    let output = js_value(columns.next().unwrap_or(Sql::Null));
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
        && output.is_string()
        && items
            .iter()
            .all(|item| is_string_or_null(&item["key"]) && is_string_or_null(&item["title"]));
    if !holds {
        return Ok(None);
    }
    check.insert("filedItemIds".into(), filed.clone());
    check.insert("output".into(), output);
    check.insert("filedItems".into(), Value::Array(items));
    Ok(Some(Value::Object(check)))
}

/// `jobCostCommand`: `jobCostCents` (`jobs/budget.ts`), the items every occurrence filed summed
/// once each (`sumCostCentsForItems`).
fn job_cost(store: &Store, job_id: &str) -> Handled {
    read(store, |connection| {
        let job = Sql::Text(job_id.to_owned());
        let filed = "SELECT item_id FROM job_occurrences WHERE job_id = ?1 AND item_id IS NOT NULL";
        let runs = total(
            connection,
            &format!(
                "SELECT sum(runs.cost_cents) FROM runs INNER JOIN items ON items.id = runs.item_id \
                 WHERE runs.item_id IN ({filed}) AND items.preview_at IS NULL"
            ),
            &job,
        )?;
        let side_calls = total(
            connection,
            &format!(
                "SELECT sum(side_calls.cost_microcents) FROM side_calls \
                 INNER JOIN items ON items.id = side_calls.item_id \
                 WHERE side_calls.item_id IN ({filed}) AND items.preview_at IS NULL"
            ),
            &job,
        )?;
        let cents = runs + js::math_round(side_calls / 1_000_000.0);
        Ok(cents
            .is_finite()
            .then(|| json!({ "jobId": job_id, "costCents": js::number(cents) })))
    })
}

/// `JobEventOutcomeSchema`'s words.
const EVENT_OUTCOMES: [&str; 8] = [
    "created",
    "deduplicated",
    "rejected_signature",
    "rejected_replay",
    "malformed",
    "over_cap",
    "held",
    "refused",
];

/// `jobEventsCommand`: the deliveries, the count still held, and the newest payload.
fn job_events(store: &Store, job_id: &str, limit: i64) -> Handled {
    read(store, |connection| {
        let Some(job) = job_by_id(connection, job_id)?.filter(|job| !job.deleted()) else {
            return Ok(Some(
                json!({ "events": [], "heldCount": 0, "lastPayload": null }),
            ));
        };
        let found = rows(
            connection,
            "SELECT id, job_id, received_at, event_key, payload, outcome, reason, item_id FROM job_events \
             WHERE job_id = ?1 ORDER BY received_at DESC, id DESC LIMIT ?2",
            &[job.key.clone(), Sql::Integer(limit)],
        )
        .map_err(sql)?;
        let mut events = Vec::with_capacity(found.len());
        for row in found {
            let mut event = Map::new();
            for (key, value) in [
                "id",
                "jobId",
                "receivedAt",
                "eventKey",
                "payload",
                "outcome",
                "reason",
                "itemId",
            ]
            .into_iter()
            .zip(row)
            {
                event.insert(key.into(), js_value(value));
            }
            // `JobEventOutcomeSchema.safeParse(row.outcome).data ?? "malformed"`.
            if !one_of(&event["outcome"], &EVENT_OUTCOMES) {
                event.insert("outcome".into(), json!("malformed"));
            }
            let item = match &event["itemId"] {
                Value::Null => None,
                id => item_key_and_title(connection, &json_to_sql(id))?,
            };
            let (key, title) = item.unwrap_or((Value::Null, Value::Null));
            event.insert("itemKey".into(), key);
            event.insert("itemTitle".into(), title);
            let field = |key: &str| event.get(key).unwrap_or(&Value::Null);
            let holds = field("id").is_string()
                && field("jobId").is_string()
                && is_number(field("receivedAt"))
                && field("eventKey").is_string()
                && field("payload").is_string()
                && is_string_or_null(field("reason"))
                && is_string_or_null(field("itemId"))
                && is_string_or_null(field("itemKey"))
                && is_string_or_null(field("itemTitle"));
            if !holds {
                return Ok(None);
            }
            events.push(Value::Object(event));
        }
        let held = total(
            connection,
            "SELECT count(*) FROM job_events WHERE job_events.job_id = ?1 AND job_events.outcome = 'held' \
             AND NOT EXISTS (SELECT 1 FROM job_events AS released WHERE released.job_id = job_events.job_id \
             AND released.event_key = job_events.event_key AND released.outcome IN ('created', 'refused'))",
            &job.key,
        )?;
        let last = rows(
            connection,
            "SELECT payload FROM job_events WHERE job_id = ?1 AND payload <> '' \
             ORDER BY received_at DESC, id DESC LIMIT 1",
            std::slice::from_ref(&job.key),
        )
        .map_err(sql)?;
        let last = last
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next())
            .map_or(Value::Null, js_value);
        if !is_string_or_null(&last) {
            return Ok(None);
        }
        Ok(Some(json!({
            "events": events,
            "heldCount": js::number(held),
            "lastPayload": last,
        })))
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

// ── The writes ──────────────────────────────────────────────────────

/// What a write's handler came to.
enum Done {
    /// The request is the backend's to answer; nothing was written.
    Forward,
    /// The handler's result, whether it holds to the response schema, and the pushes its
    /// registration makes once it has answered.
    Answer {
        data: Value,
        holds: bool,
        pushes: Vec<(&'static str, Value)>,
    },
}

impl Done {
    fn answered(data: Value, pushes: Vec<(&'static str, Value)>) -> Self {
        Done::Answer {
            data,
            holds: true,
            pushes,
        }
    }
}

/// `{ ok: false, error }` for a handler that threw.
fn fault_answer(channel: &str, fault: Fault) -> Value {
    match fault {
        Fault::Thrown(message) => json!({ "ok": false, "error": { "message": message } }),
        Fault::Internal(detail) => {
            eprintln!("[eo-shell] {channel} could not be answered: {detail}");
            json!({ "ok": false, "error": { "message": "Internal error" } })
        }
    }
}

/// The handler's outcome in the envelope: handed back, or answered after its pushes.
async fn settle(
    writer: Arc<Writer>,
    request: Request,
    written: Result<Result<Done, Fault>, String>,
) -> Value {
    let channel = request.channel.clone();
    match written {
        Err(error) => fault_answer(&channel, Fault::Internal(error)),
        Ok(Err(fault)) => fault_answer(&channel, fault),
        Ok(Ok(Done::Forward)) => writer.forward(request).await,
        Ok(Ok(Done::Answer {
            data,
            holds,
            pushes,
        })) => {
            for (push, payload) in pushes {
                writer.push(push, payload);
            }
            if holds {
                super::ok(data)
            } else {
                json!({
                    "ok": false,
                    "error": {
                        "message": format!(
                            "Error: Handler for \"{channel}\" returned a response that fails its own schema"
                        ),
                    },
                })
            }
        }
    }
}

/// `isReplica(db)`, asked of the backend: whether this desktop is an organisation's replica.
async fn is_replica(writer: &Writer) -> Result<bool, String> {
    let answer = writer.ask("isReplica", json!({ "itemId": null })).await?;
    Ok(answer == Value::Bool(true))
}

/// `jobs:create`.
fn create_job(writer: Arc<Writer>, request: Request) -> Answer {
    Box::pin(async move {
        let mut input = match check_create(request.payload.as_ref()) {
            Ok(input) => input,
            Err(issues) => return super::refused(&request.channel, issues),
        };
        // `scopeOf`: the project asked about, or the active one.
        if input.project.is_none() {
            match writer.write(|transaction| Ok(active_project_id(transaction))) {
                Ok(Ok(active)) => input.project = Some(active.map_or(Value::Null, Value::String)),
                Ok(Err(fault)) => return fault_answer(&request.channel, fault),
                Err(error) => return fault_answer(&request.channel, Fault::Internal(error)),
            }
        }
        let project = input.project.clone().unwrap_or(Value::Null);
        if let Some(place) = &input.runs_on {
            let placed = json!({
                "projectId": project,
                "trigger": input.trigger,
                "pipelineId": input.pipeline.clone().unwrap_or(Value::Null),
                "runsOn": place,
            });
            match placement_refusal(&writer, placed).await {
                Placed::Back => return writer.forward(request).await,
                Placed::Failed(error) => {
                    return fault_answer(&request.channel, Fault::Internal(error));
                }
                Placed::Refused(refusal) => {
                    return settle(writer, request, Ok(Ok(problem(refusal)))).await;
                }
                Placed::Allowed => {}
            }
        }
        let project_replica = match watched_project_replica(&writer, &input.trigger, &project).await
        {
            Ok(replica) => replica,
            Err(error) => return fault_answer(&request.channel, Fault::Internal(error)),
        };
        let now = writer.now();
        let written = writer.write(|transaction| {
            let beyond = Beyond {
                ids: &*writer,
                replica: false,
                project_replica,
            };
            Ok(create_job_in(transaction, now, &input, &beyond))
        });
        settle(writer, request, written).await
    })
}

/// What `refusePlacement` came to.
enum Placed {
    /// The core does not answer it here: the backend's to answer.
    Back,
    Failed(String),
    Refused(String),
    Allowed,
}

/// `refusePlacement(db, context, job)`, asked of the core's job scheduler, which reads how each
/// backend is signed in (rust/W8.md LE-1).
async fn placement_refusal(writer: &Writer, placed: Value) -> Placed {
    let Some(asked) = writer.reach("jobs.placementRefusal", placed) else {
        return Placed::Back;
    };
    match asked.await {
        Err(error) => Placed::Failed(error),
        Ok(Value::String(refusal)) => Placed::Refused(refusal),
        Ok(_) => Placed::Allowed,
    }
}

/// `isProjectReplica(db, projectId)` for a watch trigger's project (`watchTriggerProblem`), asked
/// before the write; `false` for any other trigger, which never asks.
async fn watched_project_replica(
    writer: &Writer,
    trigger: &Value,
    project: &Value,
) -> Result<bool, String> {
    if trigger["kind"] != "watch" || !project.is_string() {
        return Ok(false);
    }
    let answer = writer
        .ask("isProjectReplica", json!({ "projectId": project }))
        .await?;
    Ok(answer == Value::Bool(true))
}

/// `jobs:update`.
fn update_job_channel(writer: Arc<Writer>, request: Request) -> Answer {
    Box::pin(async move {
        let input = match check_update(request.payload.as_ref()) {
            Ok(input) => input,
            Err(issues) => return super::refused(&request.channel, issues),
        };
        let standing = match writer.write(|transaction| Ok(job_by_id(transaction, &input.job_id))) {
            Ok(Ok(standing)) => standing,
            Ok(Err(fault)) => return fault_answer(&request.channel, fault),
            Err(error) => return fault_answer(&request.channel, Fault::Internal(error)),
        };
        // Judged only where the save is a move, against the job as it would be.
        if let (Some(place), Some(standing)) = (&input.edit.runs_on, &standing)
            && job_field(standing, "runsOn") != place
        {
            let placed = json!({
                "projectId": job_field(standing, "projectId"),
                "trigger": input.edit.trigger.as_ref().unwrap_or(job_field(standing, "trigger")),
                "pipelineId": input.edit.pipeline.as_ref().unwrap_or(job_field(standing, "pipelineId")),
                "runsOn": place,
            });
            match placement_refusal(&writer, placed).await {
                Placed::Back => return writer.forward(request).await,
                Placed::Failed(error) => {
                    return fault_answer(&request.channel, Fault::Internal(error));
                }
                Placed::Refused(refusal) => {
                    return settle(writer, request, Ok(Ok(problem(refusal)))).await;
                }
                Placed::Allowed => {}
            }
        }
        let replica = match is_replica(&writer).await {
            Ok(replica) => replica,
            Err(error) => return fault_answer(&request.channel, Fault::Internal(error)),
        };
        let (trigger, project) = standing.as_ref().map_or((Value::Null, Value::Null), |job| {
            (
                input
                    .edit
                    .trigger
                    .clone()
                    .unwrap_or_else(|| job_field(job, "trigger").clone()),
                job_field(job, "projectId").clone(),
            )
        });
        let project_replica = match watched_project_replica(&writer, &trigger, &project).await {
            Ok(replica) => replica,
            Err(error) => return fault_answer(&request.channel, Fault::Internal(error)),
        };
        let now = writer.now();
        let written = writer.write(|transaction| {
            let beyond = Beyond {
                ids: &*writer,
                replica,
                project_replica,
            };
            Ok(update_job_in(
                transaction,
                now,
                &input.job_id,
                &input.edit,
                &beyond,
            ))
        });
        settle(writer, request, written).await
    })
}

/// `jobs:regenerateSecret`.
fn regenerate_secret(writer: Arc<Writer>, request: Request) -> Answer {
    Box::pin(async move {
        let job_id = match check_job_id(request.payload.as_ref()) {
            Ok(job_id) => job_id,
            Err(issues) => return super::refused(&request.channel, issues),
        };
        let Some(secret) = mint_webhook_secret() else {
            return writer.forward(request).await;
        };
        let replica = match is_replica(&writer).await {
            Ok(replica) => replica,
            Err(error) => return fault_answer(&request.channel, Fault::Internal(error)),
        };
        let now = writer.now();
        let written = writer.write(|transaction| {
            let beyond = Beyond {
                ids: &*writer,
                replica,
                project_replica: false,
            };
            Ok(regenerate_secret_in(
                transaction,
                now,
                &job_id,
                &secret,
                &beyond,
            ))
        });
        settle(writer, request, written).await
    })
}

/// `jobs:resume`.
fn resume_job(writer: Arc<Writer>, request: Request) -> Answer {
    Box::pin(async move {
        let job_id = match check_job_id(request.payload.as_ref()) {
            Ok(job_id) => job_id,
            Err(issues) => return super::refused(&request.channel, issues),
        };
        let now = writer.now();
        // `kickWatchIntake`: the core's watch intake, where it runs one.
        let here = writer.reaches("jobs.kickWatch");
        let written =
            writer.write(|transaction| Ok(resume_job_in(transaction, now, &job_id, here)));
        if here
            && matches!(&written, Ok(Ok(Done::Answer { data, .. })) if data["job"]["trigger"]["kind"] == "watch")
            && let Some(kicked) = writer.reach("jobs.kickWatch", json!({}))
            && let Err(error) = kicked.await
        {
            eprintln!("[eo-shell] the watch intake could not be kicked: {error}");
        }
        settle(writer, request, written).await
    })
}

/// `jobs:delete`.
fn delete_job(writer: Arc<Writer>, request: Request) -> Answer {
    Box::pin(async move {
        let (job_id, archive_items) = match check_delete(request.payload.as_ref()) {
            Ok(input) => input,
            Err(issues) => return super::refused(&request.channel, issues),
        };
        let replica = match is_replica(&writer).await {
            Ok(replica) => replica,
            Err(error) => return fault_answer(&request.channel, Fault::Internal(error)),
        };
        let now = writer.now();
        let written = writer.write(|transaction| {
            Ok(delete_job_in(
                transaction,
                now,
                &job_id,
                archive_items,
                replica,
            ))
        });
        settle(writer, request, written).await
    })
}

/// `mintWebhookSecret`: `randomBytes(32).toString("hex")`.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn mint_webhook_secret() -> Option<String> {
    let bytes: [u8; 32] = rand::random();
    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn mint_webhook_secret() -> Option<String> {
    None
}

// ── zod, for the write payloads ─────────────────────────────────────

const DISCRIMINATOR: &str = "Invalid discriminator value. Expected 'manual' | 'schedule' | 'from-discussion' | 'webhook' | 'watch'";
const SCHEDULE_DISCRIMINATOR: &str =
    "Invalid discriminator value. Expected 'daily' | 'weekly' | 'cron'";
const PATH_PATTERN: &str = "Invalid string: must match pattern /^[a-z0-9][a-z0-9-]{2,63}$/";
const RUNS_ON_OPTION: &str = "Invalid option: expected one of \"device\"|\"server\"";

/// `z.string().min(min)`: zod counts code points.
fn z_string(value: Option<&Value>, min: usize, issues: &mut Vec<String>) -> Option<Value> {
    match value {
        Some(Value::String(text)) if text.chars().count() >= min => {
            Some(Value::String(text.clone()))
        }
        Some(Value::String(_)) => {
            issues.push(format!(
                "Too small: expected string to have >={min} characters"
            ));
            None
        }
        other => {
            issues.push(super::expected("string", other));
            None
        }
    }
}

/// `.nullable()` around a check.
fn z_nullable(
    value: Option<&Value>,
    issues: &mut Vec<String>,
    check: impl FnOnce(Option<&Value>, &mut Vec<String>) -> Option<Value>,
) -> Option<Value> {
    match value {
        Some(Value::Null) => Some(Value::Null),
        other => check(other, issues),
    }
}

/// `z.number().int().min(min)`, with `.max(max)` where given. A fraction stops the checks; a
/// number past the safe integers does not.
fn z_int(
    value: Option<&Value>,
    min: i64,
    max: Option<i64>,
    issues: &mut Vec<String>,
) -> Option<Value> {
    let Some(x) = value
        .and_then(Value::as_f64)
        .filter(|_| value.is_some_and(Value::is_number))
    else {
        issues.push(super::expected("number", value));
        return None;
    };
    if x.fract() != 0.0 {
        issues.push("Invalid input: expected int, received number".into());
        return None;
    }
    let before = issues.len();
    if x > MAX_SAFE {
        issues.push("Too big: expected int to be <=9007199254740991".into());
    }
    if x < -MAX_SAFE {
        issues.push("Too small: expected int to be >=-9007199254740991".into());
    }
    #[allow(clippy::cast_precision_loss)]
    if x < min as f64 {
        issues.push(format!("Too small: expected number to be >={min}"));
    }
    #[allow(clippy::cast_precision_loss)]
    if let Some(max) = max
        && x > max as f64
    {
        issues.push(format!("Too big: expected number to be <={max}"));
    }
    (issues.len() == before).then(|| js::number(x))
}

/// Whether a key is an array index, which JavaScript lists before every other key, in order.
fn is_array_index(key: &str) -> bool {
    (key == "0" || (!key.starts_with('0') && !key.is_empty() && key.len() <= 10))
        && key.bytes().all(|byte| byte.is_ascii_digit())
        && key.parse::<u64>().is_ok_and(|index| index < 4_294_967_295)
}

/// An object's entries in the order JavaScript holds them.
fn js_entries(fields: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut indices: Vec<(&String, &Value)> = fields
        .iter()
        .filter(|(key, _)| is_array_index(key))
        .collect();
    indices.sort_by_key(|(key, _)| key.parse::<u64>().unwrap_or(u64::MAX));
    indices.extend(fields.iter().filter(|(key, _)| !is_array_index(key)));
    indices
}

/// A value with every object's keys in JavaScript's order, as `JSON.stringify` writes it.
fn js_ordered(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            js_entries(fields)
                .into_iter()
                .map(|(key, item)| (key.clone(), js_ordered(item)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(js_ordered).collect()),
        other => other.clone(),
    }
}

/// A JSON column as drizzle writes it: `JSON.stringify`, or SQL `NULL` for `null`.
fn json_text(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        value => Sql::Text(js_ordered(value).to_string()),
    }
}

/// `z.record(z.string(), z.string()).default({})`.
fn z_string_record(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    let fields = match value {
        None => return Some(json!({})),
        Some(Value::Object(fields)) => fields,
        other => {
            issues.push(super::expected("record", other));
            return None;
        }
    };
    let before = issues.len();
    let mut out = Map::new();
    for (key, item) in js_entries(fields) {
        if let Some(text) = z_string(Some(item), 0, issues) {
            out.insert(key.clone(), text);
        }
    }
    (issues.len() == before).then_some(Value::Object(out))
}

/// `WebhookMappingSchema.default(EMPTY_WEBHOOK_MAPPING)`.
fn z_mapping(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    let fields = match value {
        None => return Some(json!({ "title": null, "body": null, "eventKey": null, "spec": {} })),
        Some(Value::Object(fields)) => fields,
        other => {
            issues.push(super::expected("object", other));
            return None;
        }
    };
    let nullable_text = |key: &str, issues: &mut Vec<String>| match fields.get(key) {
        None => Some(Value::Null),
        some => z_nullable(some, issues, |value, issues| z_string(value, 0, issues)),
    };
    let title = nullable_text("title", issues);
    let body = nullable_text("body", issues);
    let event_key = nullable_text("eventKey", issues);
    let spec = z_string_record(fields.get("spec"), issues);
    Some(json!({ "title": title?, "body": body?, "eventKey": event_key?, "spec": spec? }))
}

/// `JobScheduleSchema`.
fn z_schedule(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    let Some(Value::Object(fields)) = value else {
        issues.push(super::expected("object", value));
        return None;
    };
    match fields.get("kind").and_then(Value::as_str) {
        Some("daily") => {
            let hour = z_int(fields.get("hour"), 0, Some(23), issues);
            let minute = z_int(fields.get("minute"), 0, Some(59), issues);
            Some(json!({ "kind": "daily", "hour": hour?, "minute": minute? }))
        }
        Some("weekly") => {
            let weekday = z_int(fields.get("weekday"), 0, Some(6), issues);
            let hour = z_int(fields.get("hour"), 0, Some(23), issues);
            let minute = z_int(fields.get("minute"), 0, Some(59), issues);
            Some(json!({ "kind": "weekly", "weekday": weekday?, "hour": hour?, "minute": minute? }))
        }
        Some("cron") => {
            let expression = z_string(fields.get("expression"), 1, issues);
            Some(json!({ "kind": "cron", "expression": expression? }))
        }
        _ => {
            issues.push(SCHEDULE_DISCRIMINATOR.into());
            None
        }
    }
}

/// `JobTriggerSchema`, with its defaults filled.
fn z_trigger(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    let Some(Value::Object(fields)) = value else {
        issues.push(super::expected("object", value));
        return None;
    };
    match fields.get("kind").and_then(Value::as_str) {
        Some("manual") => Some(json!({ "kind": "manual" })),
        Some("schedule") => {
            let schedule = z_schedule(fields.get("schedule"), issues);
            let zone = z_string(fields.get("timeZone"), 1, issues);
            let catch_up = match fields.get("catchUpWithinMinutes") {
                None => Some(json!(180)),
                some => z_int(some, 0, None, issues),
            };
            Some(json!({
                "kind": "schedule",
                "schedule": schedule?,
                "timeZone": zone?,
                "catchUpWithinMinutes": catch_up?,
            }))
        }
        Some("from-discussion") => {
            let conversation = z_string(fields.get("conversationId"), 1, issues);
            Some(json!({ "kind": "from-discussion", "conversationId": conversation? }))
        }
        Some("webhook") => {
            let path = match fields.get("path") {
                Some(Value::String(path)) if is_webhook_path(path) => Some(json!(path)),
                Some(Value::String(_)) => {
                    issues.push(PATH_PATTERN.into());
                    None
                }
                other => {
                    issues.push(super::expected("string", other));
                    None
                }
            };
            let secret = z_string(fields.get("secret"), 32, issues);
            let mapping = z_mapping(fields.get("mapping"), issues);
            Some(
                json!({ "kind": "webhook", "path": path?, "secret": secret?, "mapping": mapping? }),
            )
        }
        Some("watch") => {
            let module = z_string(fields.get("moduleId"), 1, issues);
            let inputs = match fields.get("inputs") {
                None => Some(json!({})),
                Some(Value::Object(inputs)) => Some(normalized(&Value::Object(inputs.clone()))),
                other => {
                    issues.push(super::expected("record", other));
                    None
                }
            };
            let every = z_int(fields.get("everyMinutes"), 1, None, issues);
            let wait = match fields.get("waitWhileOpen") {
                None => Some(json!(false)),
                Some(Value::Bool(flag)) => Some(json!(flag)),
                other => {
                    issues.push(super::expected("boolean", other));
                    None
                }
            };
            Some(json!({
                "kind": "watch",
                "moduleId": module?,
                "inputs": inputs?,
                "everyMinutes": every?,
                "waitWhileOpen": wait?,
            }))
        }
        _ => {
            issues.push(DISCRIMINATOR.into());
            None
        }
    }
}

/// `JobTemplateSchema.nullable()`.
fn z_template(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    let fields = match value {
        Some(Value::Null) => return Some(Value::Null),
        Some(Value::Object(fields)) => fields,
        other => {
            issues.push(super::expected("object", other));
            return None;
        }
    };
    let kind = z_string(fields.get("type"), 1, issues);
    let title = z_string(fields.get("title"), 1, issues);
    let body = match fields.get("body") {
        None => Some(Value::Null),
        some => z_nullable(some, issues, |value, issues| z_string(value, 0, issues)),
    };
    Some(json!({ "type": kind?, "title": title?, "body": body? }))
}

/// An optional field: absent is `None`, anything else is checked.
fn optional(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
    check: impl FnOnce(Option<&Value>, &mut Vec<String>) -> Option<Value>,
) -> Option<Option<Value>> {
    match fields.get(key) {
        None => Some(None),
        some => check(some, issues).map(Some),
    }
}

/// `z.string().nullable()`.
fn nullable_string(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    z_nullable(value, issues, |value, issues| z_string(value, 0, issues))
}

/// `z.number().int().min(min).nullable()`.
fn nullable_count(min: i64) -> impl FnOnce(Option<&Value>, &mut Vec<String>) -> Option<Value> {
    move |value, issues| {
        z_nullable(value, issues, |value, issues| {
            z_int(value, min, None, issues)
        })
    }
}

/// `JobRunsOnSchema`.
fn runs_on(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    match value {
        Some(Value::String(place)) if place == "device" || place == "server" => Some(json!(place)),
        _ => {
            issues.push(RUNS_ON_OPTION.into());
            None
        }
    }
}

/// What `jobs:update` may change, as `EditJobInput` carries it: absent is "leave it".
#[derive(Default)]
struct Edit {
    name: Option<String>,
    trigger: Option<Value>,
    pipeline: Option<Value>,
    template: Option<Value>,
    budget: Option<Value>,
    max_items: Option<Value>,
    runs_on: Option<String>,
    workspace: Option<Value>,
}

struct UpdateInput {
    job_id: String,
    edit: Edit,
}

/// `jobs:update`'s request schema.
fn check_update(payload: Option<&Value>) -> Result<UpdateInput, Vec<String>> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let job_id = z_string(fields.get("jobId"), 0, &mut issues);
    let name = optional(fields, "name", &mut issues, |value, issues| {
        z_string(value, 1, issues)
    });
    let trigger = optional(fields, "trigger", &mut issues, z_trigger);
    let pipeline = optional(fields, "pipelineId", &mut issues, nullable_string);
    let template = optional(fields, "template", &mut issues, z_template);
    let budget = optional(
        fields,
        "budgetPerOccurrenceCents",
        &mut issues,
        nullable_count(0),
    );
    let max_items = optional(fields, "maxItemsPerHour", &mut issues, nullable_count(1));
    let runs_on = optional(fields, "runsOn", &mut issues, runs_on);
    let workspace = optional(fields, "workspaceId", &mut issues, nullable_string);
    let (
        Some(Value::String(job_id)),
        Some(name),
        Some(trigger),
        Some(pipeline),
        Some(template),
        Some(budget),
        Some(max_items),
        Some(runs_on),
        Some(workspace),
    ) = (
        job_id, name, trigger, pipeline, template, budget, max_items, runs_on, workspace,
    )
    else {
        return Err(issues);
    };
    if !issues.is_empty() {
        return Err(issues);
    }
    Ok(UpdateInput {
        job_id,
        edit: Edit {
            name: name.and_then(|name| name.as_str().map(str::to_owned)),
            trigger,
            pipeline,
            template,
            budget,
            max_items,
            runs_on: runs_on.and_then(|place| place.as_str().map(str::to_owned)),
            workspace,
        },
    })
}

/// `jobs:create`'s request schema.
struct CreateInput {
    /// `None` when absent: the active project.
    project: Option<Value>,
    name: String,
    trigger: Value,
    pipeline: Option<Value>,
    template: Option<Value>,
    budget: Option<Value>,
    max_items: Option<Value>,
    runs_on: Option<String>,
    workspace: Option<Value>,
}

fn check_create(payload: Option<&Value>) -> Result<CreateInput, Vec<String>> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let project = optional(fields, "projectId", &mut issues, nullable_string);
    let name = z_string(fields.get("name"), 1, &mut issues);
    let trigger = z_trigger(fields.get("trigger"), &mut issues);
    let pipeline = optional(fields, "pipelineId", &mut issues, nullable_string);
    let template = optional(fields, "template", &mut issues, z_template);
    let budget = optional(
        fields,
        "budgetPerOccurrenceCents",
        &mut issues,
        nullable_count(0),
    );
    let max_items = optional(fields, "maxItemsPerHour", &mut issues, nullable_count(1));
    let runs_on = optional(fields, "runsOn", &mut issues, runs_on);
    let workspace = optional(fields, "workspaceId", &mut issues, nullable_string);
    let (
        Some(project),
        Some(Value::String(name)),
        Some(trigger),
        Some(pipeline),
        Some(template),
        Some(budget),
        Some(max_items),
        Some(runs_on),
        Some(workspace),
    ) = (
        project, name, trigger, pipeline, template, budget, max_items, runs_on, workspace,
    )
    else {
        return Err(issues);
    };
    if !issues.is_empty() {
        return Err(issues);
    }
    Ok(CreateInput {
        project,
        name,
        trigger,
        pipeline,
        template,
        budget,
        max_items,
        runs_on: runs_on.and_then(|place| place.as_str().map(str::to_owned)),
        workspace,
    })
}

/// `jobs:delete`'s: `{ jobId, archiveItems: z.boolean().default(false) }`.
fn check_delete(payload: Option<&Value>) -> Result<(String, bool), Vec<String>> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let job_id = match fields.get("jobId") {
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    };
    let archive = match fields.get("archiveItems") {
        None => Some(false),
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(super::expected("boolean", other));
            None
        }
    };
    match (job_id, archive) {
        (Some(job_id), Some(archive)) => Ok((job_id, archive)),
        _ => Err(issues),
    }
}

// ── What a save reads ───────────────────────────────────────────────

/// A value as a template literal writes it (`${…}`).
fn js_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number
            .as_f64()
            .map_or_else(|| number.to_string(), |x| js::number(x).to_string()),
        other => other.to_string(),
    }
}

fn job_field<'a>(job: &'a Job, key: &str) -> &'a Value {
    job.view.get(key).unwrap_or(&Value::Null)
}

/// One query's single row, every column read.
fn row(
    connection: &Connection,
    query: &str,
    parameters: &[Sql],
) -> Result<Option<Vec<Sql>>, Fault> {
    Ok(rows(connection, query, parameters)
        .map_err(sql)?
        .into_iter()
        .next())
}

/// `getPipeline`, as much of it as a job's save reads; every JSON column parsed as drizzle does.
struct Pipeline {
    id: Value,
    name: Value,
    archived: bool,
    entry: Value,
}

fn pipeline_row(connection: &Connection, id: &Value) -> Result<Option<Pipeline>, Fault> {
    let Some(found) = row(
        connection,
        "SELECT id, name, archived_at, entry_step_id, preview_item, trial_plan, trial_step_sources, \
         trial_design, trial_actions, entry_rules, template_step_ids, template_applied FROM pipelines WHERE id = ?1",
        &[json_to_sql(id)],
    )?
    else {
        return Ok(None);
    };
    for column in &found[4..] {
        json_column(column)?;
    }
    let mut columns = found.into_iter().map(js_value);
    let mut next = || columns.next().unwrap_or(Value::Null);
    Ok(Some(Pipeline {
        id: next(),
        name: next(),
        archived: !next().is_null(),
        entry: next(),
    }))
}

/// `positive_integer`: `z.number().int().positive()`.
fn positive_integer(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|x| x.fract() == 0.0 && x > 0.0 && x <= MAX_SAFE)
}

/// `EntryRulesSchema.safeParse(value).data`.
fn entry_rules_of(value: &Value) -> Option<Vec<Value>> {
    let filled = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    value
        .as_array()?
        .iter()
        .map(|rule| {
            let rule = rule.as_object()?;
            let mut out = Map::new();
            out.insert(
                "kind".into(),
                rule.get("kind").filter(|kind| filled(kind))?.clone(),
            );
            for key in ["field", "module", "message"] {
                if let Some(value) = rule.get(key) {
                    out.insert(
                        key.into(),
                        Some(value).filter(|value| filled(value))?.clone(),
                    );
                }
            }
            for key in ["moduleVersion", "timeoutMs"] {
                if let Some(value) = rule.get(key) {
                    out.insert(
                        key.into(),
                        Some(value).filter(|value| positive_integer(value))?.clone(),
                    );
                }
            }
            if let Some(types) = rule.get("types") {
                let types = types.as_array().filter(|types| !types.is_empty())?;
                if !types.iter().all(filled) {
                    return None;
                }
                out.insert("types".into(), Value::Array(types.clone()));
            }
            Some(Value::Object(out))
        })
        .collect()
}

/// `entryRulesForArrival` for a step that is not retired (a retired one is handed back first):
/// the rules the pipeline holds now. The retired steps are read, as the TypeScript reads them to
/// decide.
fn entry_rules_for_arrival(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    pipeline: &Value,
    step: &Value,
) -> Result<Vec<Value>, Fault> {
    let id = json_to_sql(pipeline);
    let live = match row(
        connection,
        "SELECT entry_rules FROM pipelines WHERE id = ?1",
        std::slice::from_ref(&id),
    )? {
        None => Vec::new(),
        Some(found) => {
            entry_rules_of(&json_column(found.first().unwrap_or(&Sql::Null))?).unwrap_or_default()
        }
    };
    if step.is_null() {
        return Ok(live);
    }
    let retired = rows(
        connection,
        "SELECT id, inputs, results, brief FROM pipeline_steps WHERE pipeline_id = ?1 AND retired_version IS NOT NULL \
         ORDER BY position ASC",
        &[id],
    )
    .map_err(sql)?;
    let mut holds_step = false;
    for found in retired {
        for column in &found[1..] {
            json_column(column)?;
        }
        holds_step |= js_value(found[0].clone()) == *step;
    }
    if !holds_step {
        return Ok(live);
    }
    // `versionForArrival`, whose `ensureCurrentVersion` may file the pipeline's first version
    // (EO-327), then that version's rules, else the live ones.
    let (Value::String(pipeline_id), Value::String(step_id)) = (pipeline, step) else {
        return Ok(live);
    };
    let version = crate::core::jobs::versions::version_for_arrival(
        connection,
        ids,
        now,
        pipeline_id,
        step_id,
    )
    .map_err(sql)?;
    let Some(version) = version else {
        return Ok(live);
    };
    Ok(
        crate::core::jobs::versions::stored_snapshot(connection, &version.id)
            .map_err(sql)?
            .map_or(live, |snapshot| snapshot.entry_rules),
    )
}

/// An item type as `resolveItemType` answers it.
struct ItemType {
    qualified: String,
    container: bool,
    fields: Vec<String>,
}

/// `inScope(projectId)`.
fn type_scope(project: &Value, next: usize) -> (String, Vec<Sql>) {
    if project.is_null() {
        ("item_types.project_id IS NULL".into(), Vec::new())
    } else {
        (
            format!("item_types.project_id = ?{next}"),
            vec![json_to_sql(project)],
        )
    }
}

/// `parseQualifiedItemType(name) ?? name`: `(packSlug, slug)`, or the bare slug.
fn qualified_parts(name: &str) -> (Option<&str>, &str) {
    match name.find(':') {
        Some(at) if at > 0 && at + 1 < name.len() => (Some(&name[..at]), &name[at + 1..]),
        _ => (None, name),
    }
}

/// `resolveItemType(db, projectId, templateType(template))`: the one type, or the refusal.
fn resolve_item_type(
    connection: &Connection,
    project: &Value,
    name: &str,
) -> Result<Result<ItemType, String>, Fault> {
    let (pack, slug) = qualified_parts(name);
    let (scope, mut parameters) = type_scope(project, 1);
    parameters.push(Sql::Text(slug.to_owned()));
    let mut filter = format!("{scope} AND item_types.slug = ?{}", parameters.len());
    if let Some(pack) = pack {
        parameters.push(Sql::Text(pack.to_owned()));
        filter.push_str(&format!(
            " AND item_types.pack_slug = ?{}",
            parameters.len()
        ));
    }
    let found = rows(
        connection,
        &format!(
            "SELECT pack_slug, slug, container, spec_shape, action_overrides FROM item_types WHERE {filter} \
             ORDER BY item_types.pack_slug ASC"
        ),
        &parameters,
    )
    .map_err(sql)?;
    let mut matches = Vec::with_capacity(found.len());
    for type_row in found {
        let shape = json_column(&type_row[3])?;
        json_column(&type_row[4])?;
        let shape = super::items::spec_shape_of(&shape);
        let fields = shape["properties"]
            .as_object()
            .map(|properties| properties.keys().cloned().collect())
            .unwrap_or_default();
        matches.push(ItemType {
            qualified: format!(
                "{}:{}",
                js_text(&js_value(type_row[0].clone())),
                js_text(&js_value(type_row[1].clone()))
            ),
            container: js::drizzle_bool((&type_row[2]).into()),
            fields,
        });
    }
    if matches.len() > 1 {
        let spellings: Vec<String> = matches
            .iter()
            .map(|found| format!("\"{}\"", found.qualified))
            .collect();
        return Ok(Err(format!(
            "More than one pack ships a \"{slug}\" item type here — {}. Say which one you mean.",
            spellings.join(" and ")
        )));
    }
    if let Some(only) = matches.pop() {
        return Ok(Ok(only));
    }
    let asked = match pack {
        None => format!("\"{slug}\""),
        Some(pack) => format!("\"{pack}:{slug}\""),
    };
    let (scope, parameters) = type_scope(project, 1);
    let known = rows(
        connection,
        &format!(
            "SELECT slug, spec_shape, action_overrides FROM item_types WHERE {scope} \
             ORDER BY item_types.created_at ASC, item_types.slug ASC"
        ),
        &parameters,
    )
    .map_err(sql)?;
    let mut slugs = Vec::with_capacity(known.len());
    for type_row in known {
        json_column(&type_row[1])?;
        json_column(&type_row[2])?;
        slugs.push(js_text(&js_value(type_row[0].clone())));
    }
    let alternatives = if slugs.is_empty() {
        "this project has no item types at all.".to_owned()
    } else {
        format!("this project has {}.", slugs.join(", "))
    };
    Ok(Err(format!(
        "There is no {asked} item type here — {alternatives}"
    )))
}

/// A workspace as `getWorkspace` reads it: its config parsed by its kind's schema.
struct Workspace {
    id: Value,
    kind: Value,
    project: Value,
    label: String,
}

fn workspace_by_id(connection: &Connection, id: &Value) -> Result<Option<Workspace>, Fault> {
    let Some(found) = row(
        connection,
        "SELECT id, kind, project_id, config FROM workspaces WHERE id = ?1",
        &[json_to_sql(id)],
    )?
    else {
        return Ok(None);
    };
    let mut columns = found.into_iter();
    let mut next = || columns.next().unwrap_or(Sql::Null);
    let (id, kind, project) = (next(), next(), next());
    let label = workspace_label(&kind, &json_column(&next())?)?;
    Ok(Some(Workspace {
        id: js_value(id),
        kind: js_value(kind),
        project: js_value(project),
        label,
    }))
}

/// `projectWorkspaceList`.
fn project_workspaces(connection: &Connection, project: &Value) -> Result<Vec<Workspace>, Fault> {
    if project.is_null() {
        return Ok(Vec::new());
    }
    let ids = rows(
        connection,
        "SELECT id FROM workspaces WHERE project_id = ?1 ORDER BY position ASC, id ASC",
        &[json_to_sql(project)],
    )
    .map_err(sql)?;
    let mut members = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(found) = workspace_by_id(
            connection,
            &js_value(id.into_iter().next().unwrap_or(Sql::Null)),
        )? {
            members.push(found);
        }
    }
    Ok(members)
}

/// `theRepositories`: the sentence naming the project's repositories.
fn the_repositories(
    connection: &Connection,
    project: &Value,
    members: &[Workspace],
) -> Result<String, Fault> {
    let name = if project.is_null() {
        None
    } else {
        row(
            connection,
            "SELECT name FROM projects WHERE id = ?1",
            &[json_to_sql(project)],
        )?
        .and_then(|found| found.into_iter().next())
    };
    let whose = name.map_or_else(
        || "this job's project".to_owned(),
        |name| format!("\"{}\"", js_text(&js_value(name))),
    );
    if members.is_empty() {
        return Ok(format!("{whose} has no repositories."));
    }
    let names: Vec<String> = members
        .iter()
        .map(|member| format!("\"{}\"", member.label))
        .collect();
    Ok(format!("{whose}'s repositories are {}.", names.join(", ")))
}

/// The entry step as `stepForItem` reads it for an item bound to no version: `getStep`.
struct EntryStep {
    workspace: Value,
    mode_isolated: bool,
    off_board: bool,
}

fn step_row(connection: &Connection, id: &Value) -> Result<Option<EntryStep>, Fault> {
    let Some(found) = row(
        connection,
        "SELECT workspace_id, workspace_mode, off_board, inputs, results, brief FROM pipeline_steps WHERE id = ?1",
        &[json_to_sql(id)],
    )?
    else {
        return Ok(None);
    };
    for column in &found[3..] {
        json_column(column)?;
    }
    Ok(Some(EntryStep {
        workspace: js_value(found[0].clone()),
        // `WorkspaceModeSchema.safeParse(…).data ?? "isolated"`.
        mode_isolated: !matches!(&found[1], Sql::Text(mode) if mode == "read"),
        off_board: js::drizzle_bool((&found[2]).into()),
    }))
}

/// `entryNeedsOwnRepository`: whether the entry step cuts a branch of the item's own repository
/// (isolated, on a git workspace, picking none of its own), asked of the item the job would file.
fn entry_needs_own_repository(
    connection: &Connection,
    project: &Value,
    pipeline: &Value,
    template: &Value,
) -> Result<bool, Fault> {
    if pipeline.is_null() || template.is_null() {
        return Ok(false);
    }
    let Some(found) = pipeline_row(connection, pipeline)? else {
        return Ok(false);
    };
    if found.entry.is_null() {
        return Ok(false);
    }
    let container = match resolve_item_type(connection, project, &js_text(&template["type"]))? {
        Ok(found) => found.container,
        Err(_) => false,
    };
    let step = step_row(connection, &found.entry)?;
    let pick = step
        .as_ref()
        .map_or(Value::Null, |step| step.workspace.clone());
    // `stepPickedWorkspace`: a pick this item's project holds.
    if !pick.is_null()
        && pick != "none"
        && let Some(picked) = workspace_by_id(connection, &pick)?
        && picked.project == *project
    {
        return Ok(false);
    }
    // `worksOnABranch`: the workspace it would work in (no pick, no own: the project's first),
    // used on a branch.
    if pick == "none" {
        return Ok(false);
    }
    let first = project_workspaces(connection, project)?.into_iter().next();
    let isolated = !(container || step.as_ref().is_some_and(|step| step.off_board))
        && step.as_ref().is_none_or(|step| step.mode_isolated);
    Ok(first.is_some_and(|first| first.kind == "git-worktree") && isolated)
}

/// `jobRepositoryProblem`.
fn job_repository_problem(
    connection: &Connection,
    project: &Value,
    workspace: &Value,
    pipeline: &Value,
    template: &Value,
) -> Result<Option<String>, Fault> {
    let members = project_workspaces(connection, project)?;
    if !workspace.is_null() {
        if members.iter().any(|member| member.id == *workspace) {
            return Ok(None);
        }
        let which = match workspace_by_id(connection, workspace)? {
            None => "The repository this job names no longer exists.".to_owned(),
            Some(named) => format!(
                "\"{}\" is not one of this job's project's repositories.",
                named.label
            ),
        };
        return Ok(Some(format!(
            "{which} {}",
            the_repositories(connection, project, &members)?
        )));
    }
    if members.len() == 1 {
        return Ok(None);
    }
    if members.len() > 1 && entry_needs_own_repository(connection, project, pipeline, template)? {
        let name = pipeline_row(connection, pipeline)?.map_or(Value::Null, |found| found.name);
        return Ok(Some(format!(
            "\"{}\" starts new work on a branch of the item's own repository, and this job names none. \
             {} Name the one its items are filed on.",
            js_text(&name),
            the_repositories(connection, project, &members)?
        )));
    }
    Ok(None)
}

/// `listAllJobs`: every live job, oldest first, each read whole.
fn all_live_jobs(connection: &Connection) -> Result<Vec<Job>, Fault> {
    rows(
        connection,
        &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE deleted_at IS NULL ORDER BY created_at ASC, id ASC"),
        &[],
    )
    .map_err(sql)?
    .into_iter()
    .map(to_job)
    .collect()
}

/// `watchTriggerProblem(db, trigger, { projectId, runsOn })` (`jobs/watch.ts`, EO-753): its
/// module, its inputs and where it would run; `project_replica` is `isProjectReplica`, asked
/// before the write.
fn watch_trigger_problem(
    connection: &Connection,
    trigger: &Value,
    project: &Value,
    runs_on: &str,
    project_replica: bool,
) -> Result<Option<String>, Fault> {
    let module_id = trigger["moduleId"].as_str().unwrap_or_default();
    let module = crate::core::jobs::rows::module(connection, module_id).map_err(sql)?;
    if let Some(unfit) = crate::core::jobs::watch::unfit_watch_module(module.as_ref(), module_id) {
        return Ok(Some(unfit));
    }
    let Some(module) = module else {
        return Ok(None);
    };
    let empty = Map::new();
    let declared = module.manifest["inputs"].as_object().unwrap_or(&empty);
    let inputs = trigger["inputs"].as_object().unwrap_or(&empty);
    let undeclared: Vec<String> = inputs
        .keys()
        .filter(|name| !declared.contains_key(*name))
        .map(|name| format!("\"{name}\""))
        .collect();
    if !undeclared.is_empty() {
        return Ok(Some(format!(
            "\"{}\" declares no input {}, so a watch job cannot set {}.",
            module.name,
            undeclared.join(", "),
            if undeclared.len() == 1 { "it" } else { "them" }
        )));
    }
    let wrong: Vec<String> =
        crate::core::jobs::run_module::module_input_problems(&module.manifest, &trigger["inputs"])
            .into_iter()
            .map(|problem| problem.replacen("this step sets", "this job sets", 1))
            .collect();
    if !wrong.is_empty() {
        return Ok(Some(format!(
            "\"{}\" cannot be run with these inputs: {}",
            module.name,
            wrong.join(" ")
        )));
    }
    if runs_on == "server" {
        return Ok(Some(
            "A watch intake runs its module on this machine, so a watch job cannot run on the organisation server."
                .into(),
        ));
    }
    if let Value::String(project_id) = project
        && (crate::core::record::record_role::project_moved_to_the_record(connection, project_id)
            .map_err(sql)?
            || project_replica)
    {
        return Ok(Some(
            "This project is held by your organisation's record, and a watch job runs on this machine only: the record would have to file what it finds."
                .into(),
        ));
    }
    Ok(None)
}

/// `checkFireable`: whether this job could fire as described, or the sentence saying it could
/// not. A watch trigger never reaches it here.
#[allow(clippy::too_many_arguments)]
fn check_fireable(
    connection: &Connection,
    project: &Value,
    trigger: &Value,
    pipeline: &Value,
    template: &Value,
    except: Option<&Value>,
    runs_on: &str,
    workspace: &Value,
    beyond: &Beyond<'_>,
) -> Result<Option<String>, Fault> {
    if pipeline.is_null() || template.is_null() {
        return Ok(Some(
            "A job that fires on its own needs a pipeline to file work on and a template to file."
                .into(),
        ));
    }
    if trigger["kind"] == "watch"
        && let Some(problem) = watch_trigger_problem(
            connection,
            trigger,
            project,
            runs_on,
            beyond.project_replica,
        )?
    {
        return Ok(Some(problem));
    }
    match trigger["kind"].as_str() {
        Some("webhook") => {
            let taken = all_live_jobs(connection)?.into_iter().find(|other| {
                Some(job_field(other, "id")) != except
                    && other.kind() == "webhook"
                    && other.view["trigger"]["path"] == trigger["path"]
            });
            if let Some(taken) = taken {
                return Ok(Some(format!(
                    "\"{}\" already receives webhooks at /{}, and one address cannot belong to two jobs.",
                    js_text(job_field(&taken, "name")),
                    js_text(&trigger["path"])
                )));
            }
        }
        Some("schedule") => {
            let zone = js_text(&trigger["timeZone"]);
            if !desktop_schedule_rs::port::is_known_time_zone(zone.clone())
                .map_err(Fault::Internal)?
            {
                return Ok(Some(format!(
                    "\"{zone}\" is not a time zone this machine knows. IANA names look like \"Europe/Berlin\" or \"America/New_York\"."
                )));
            }
            let compiled = desktop_schedule_rs::port::compile_schedule(trigger["schedule"].clone())
                .map_err(Fault::Internal)?
                .0;
            if compiled["ok"] != true {
                return Ok(Some(js_text(&compiled["problem"])));
            }
        }
        _ => {}
    }
    let Some(found) = pipeline_row(connection, pipeline)? else {
        return Ok(Some("That pipeline no longer exists.".into()));
    };
    if found.archived {
        return Ok(Some(format!(
            "\"{}\" has been deleted, so nothing new can start on it.",
            js_text(&found.name)
        )));
    }
    if found.entry.is_null() {
        return Ok(Some(format!(
            "\"{}\" has no step for new work to start on, so a job cannot file anything on it.",
            js_text(&found.name)
        )));
    }
    if let Err(problem) = resolve_item_type(connection, project, &js_text(&template["type"]))? {
        return Ok(Some(problem));
    }
    job_repository_problem(connection, project, workspace, pipeline, template)
}

/// `hasEntryValue`, of a string or of nothing.
fn has_text(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !super::js_trim(text).is_empty(),
        Value::Array(items) => !items.is_empty(),
        _ => true,
    }
}

/// `fieldLabel`: `_` and `-` runs as spaces, trimmed, the first letter capitalised.
pub(crate) fn field_label(name: &str) -> String {
    let mut words = String::with_capacity(name.len());
    let mut in_run = false;
    for c in name.chars() {
        if c == '_' || c == '-' {
            if !in_run {
                words.push(' ');
            }
            in_run = true;
        } else {
            words.push(c);
            in_run = false;
        }
    }
    let words = super::js_trim(&words);
    let mut chars = words.chars();
    match chars.next() {
        None => String::new(),
        Some(first) if (first as u32) > 0xFFFF => words.to_owned(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
    }
}

/// `withArticle`.
pub(crate) fn with_article(label: &str) -> String {
    let vowel = label
        .chars()
        .next()
        .is_some_and(|first| "aeiouAEIOU".contains(first));
    format!("{} {label}", if vowel { "an" } else { "a" })
}

/// `entryRuleWords`, for a data rule.
fn entry_rule_words(rule: &Value) -> String {
    if let Some(message) = rule["message"].as_str() {
        let message = super::js_trim(message);
        if !message.is_empty() {
            return message.to_owned();
        }
    }
    match rule["kind"].as_str().unwrap_or_default() {
        "field" => with_article(&field_label(rule["field"].as_str().unwrap_or("field"))),
        "description" => "a description".into(),
        "workspace" => "a workspace".into(),
        kind => super::registry::entry_rule_kind(kind)
            .map_or_else(|| format!("\"{kind}\""), |found| found.noun.to_owned()),
    }
}

/// `appliesTo`.
fn applies_to(rule: &Value, item_type: &str) -> bool {
    match rule.get("types").and_then(Value::as_array) {
        None => true,
        Some(types) => types.iter().any(|each| each == item_type),
    }
}

/// `templateRefusal`: the data entry rules of the pipeline, judged on what the template holds
/// (a value a webhook mapping fills counts as there).
fn template_refusal(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    project: &Value,
    trigger: &Value,
    pipeline: &Value,
    template: &Value,
) -> Result<Option<String>, Fault> {
    if pipeline.is_null() || template.is_null() {
        return Ok(None);
    }
    let Ok(item_type) = resolve_item_type(connection, project, &js_text(&template["type"]))? else {
        return Ok(None);
    };
    let empty = json!({ "title": null, "body": null, "eventKey": null, "spec": {} });
    let mapping = if trigger["kind"] == "webhook" {
        &trigger["mapping"]
    } else {
        &empty
    };
    let entry = pipeline_row(connection, pipeline)?.map_or(Value::Null, |found| found.entry);
    let rules = entry_rules_for_arrival(connection, ids, now, pipeline, &entry)?;
    if rules.is_empty() {
        return Ok(None);
    }
    let name = pipeline_row(connection, pipeline)?
        .map_or_else(|| "This pipeline".to_owned(), |found| js_text(&found.name));
    let body = if mapping["body"].is_null() {
        template["body"].clone()
    } else {
        json!("mapped")
    };
    let spec = mapping["spec"].as_object();
    let unmet: Vec<String> = rules
        .iter()
        .filter(|rule| rule["kind"] != "module" && applies_to(rule, &item_type.qualified))
        .filter(|rule| {
            let met = match rule["kind"].as_str().unwrap_or_default() {
                // An own key of the spec, as the evaluator (`entryrules-rs`) reads a JSON object.
                "field" => rule["field"].as_str().is_some_and(|field| {
                    item_type.fields.iter().any(|declared| declared == field)
                        && spec.is_some_and(|spec| spec.contains_key(field))
                }),
                "description" => has_text(&body),
                // No workspace, and no pack state: a template holds neither.
                _ => false,
            };
            !met
        })
        .map(entry_rule_words)
        .collect();
    Ok((!unmet.is_empty()).then(|| {
        format!(
            "\"{name}\" needs these before work can enter it: {}.",
            unmet.join(", ")
        )
    }))
}

/// `moduleRulesNotice`: what the save did not check, where a `module` rule applies to what the
/// job files.
fn module_rules_notice(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    job: &Job,
) -> Result<Value, Fault> {
    let (pipeline, template) = (job_field(job, "pipelineId"), job_field(job, "template"));
    if pipeline.is_null() || template.is_null() {
        return Ok(Value::Null);
    }
    let Some(found) = pipeline_row(connection, pipeline)? else {
        return Ok(Value::Null);
    };
    let Ok(item_type) = resolve_item_type(
        connection,
        job_field(job, "projectId"),
        &js_text(&template["type"]),
    )?
    else {
        return Ok(Value::Null);
    };
    let rules = entry_rules_for_arrival(connection, ids, now, &found.id, &found.entry)?;
    if !rules
        .iter()
        .any(|rule| rule["kind"] == "module" && applies_to(rule, &item_type.qualified))
    {
        return Ok(Value::Null);
    }
    let name = pipeline_row(connection, pipeline)?.map_or(Value::Null, |again| again.name);
    Ok(Value::String(format!(
        "\"{}\" also runs an entry check on what enters it, which was not run now because a job's template is not an item yet. \
         It runs each time this job fires; an item it refuses is a failed occurrence, and you are told why.",
        js_text(&name)
    )))
}

/// `dropWebhookWaiversWithoutEntry(db, at)`: nothing on a replica whose record publishes the
/// pipelines section (`isReplica`, asked before the write, and `publishedSectionRow`).
fn drop_webhook_waivers(connection: &Connection, at: i64, replica: bool) -> Result<(), Fault> {
    if replica
        && crate::core::door::published_section_row(connection, "pipelines")
            .map_err(sql)?
            .is_some()
    {
        return Ok(());
    }
    connection
        .execute(
            "UPDATE pipelines SET webhook_unattended = 0, updated_at = ?1 WHERE pipelines.webhook_unattended = 1 \
             AND NOT EXISTS (SELECT 1 FROM jobs WHERE jobs.pipeline_id = pipelines.id AND jobs.deleted_at IS NULL \
             AND json_extract(jobs.trigger, '$.kind') = 'webhook')",
            [at],
        )
        .map_err(sql)?;
    Ok(())
}

/// A statement whose one returned row is a job.
fn returning_job(
    connection: &Connection,
    query: &str,
    parameters: &[Sql],
) -> Result<Option<Vec<Sql>>, Fault> {
    row(connection, query, parameters)
}

/// `DEFAULT_JOB_RUNS_ON`.
const DEFAULT_RUNS_ON: &str = "device";
const NO_JOB: &str = "That job no longer exists.";
const NEEDS_A_NAME: &str =
    "A job needs a name — it is what the Jobs list shows and what `{{job}}` expands to.";

fn problem(problem: impl Into<String>) -> Done {
    Done::answered(
        json!({ "job": null, "problem": problem.into() }),
        vec![("config:changed", json!({}))],
    )
}

/// A saved job's answer: its summary, no problem, and the notice.
fn saved(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    job: &Job,
    pushes: Vec<(&'static str, Value)>,
    notice: bool,
) -> Result<Done, Fault> {
    let summary = summary(connection, job, now)?;
    let holds = summary_holds(&summary);
    let mut data = json!({ "job": summary, "problem": null });
    if notice {
        data["notice"] = module_rules_notice(connection, ids, now, job)?;
    }
    Ok(Done::Answer {
        data,
        holds,
        pushes,
    })
}

/// What a save reads beyond its own transaction, asked before it (rust/W8.md LE-1).
struct Beyond<'a> {
    /// Where the job's id, and a pipeline's first version, are minted (`uuidv7()`).
    ids: &'a dyn Ids,
    /// `isReplica(db)`: this desktop is an organisation's replica.
    replica: bool,
    /// `isProjectReplica(db, projectId)` for the project a watch job is on.
    project_replica: bool,
}

/// `localPerson(db).id`.
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// `createJobCommand` and `createJob`.
fn create_job_in(
    connection: &Connection,
    now: i64,
    input: &CreateInput,
    beyond: &Beyond<'_>,
) -> Result<Done, Fault> {
    let project = match &input.project {
        Some(project) => project.clone(),
        None => active_project_id(connection)?.map_or(Value::Null, Value::String),
    };
    let pipeline = input.pipeline.clone().unwrap_or(Value::Null);
    let runs_on = input.runs_on.as_deref().unwrap_or(DEFAULT_RUNS_ON);
    let name = super::js_trim(&input.name).to_owned();
    if name.is_empty() {
        return Ok(problem(NEEDS_A_NAME));
    }
    let owner = row(connection, "SELECT id FROM people WHERE id = ?1", &[Sql::Text(LOCAL_PERSON_ID.into())])?
        .and_then(|found| found.into_iter().next())
        .ok_or_else(|| {
            Fault::Thrown(
                "Error: no local person row — migration 0077 creates it, so this database has not been migrated".into(),
            )
        })?;
    let template = input.template.clone().unwrap_or(Value::Null);
    let insert = |pipeline: &Value, template: &Value, workspace: &Value| -> Result<Job, Fault> {
        let found = returning_job(
            connection,
            &format!(
                "INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, template, owner_id, paused_at, paused_reason, \
                 budget_per_occurrence_cents, max_items_per_hour, runs_on, workspace_id, deleted_at, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, ?8, ?9, ?12, ?10, NULL, ?11, ?11) RETURNING {JOB_COLUMNS}"
            ),
            &[
                Sql::Text(beyond.ids.new_id()),
                json_to_sql(&project),
                Sql::Text(name.clone()),
                json_text(&input.trigger),
                json_to_sql(pipeline),
                json_text(template),
                owner.clone(),
                input.budget.as_ref().map_or(Sql::Null, json_to_sql),
                input.max_items.as_ref().map_or(Sql::Null, json_to_sql),
                json_to_sql(workspace),
                Sql::Integer(now),
                Sql::Text(runs_on.to_owned()),
            ],
        )?
        .ok_or_else(|| Fault::Internal("the insert returned nothing".into()))?;
        to_job(found)
    };
    let pushes = || vec![("config:changed", json!({}))];
    if input.trigger["kind"] == "from-discussion" {
        let conversation = input.trigger["conversationId"].clone();
        if item_archived_at(connection, &json_to_sql(&conversation))?.is_none() {
            return Ok(problem(
                "That conversation no longer exists, so there is nothing to record the item as coming from.",
            ));
        }
        let existing = row(
            connection,
            &format!(
                "SELECT {JOB_COLUMNS} FROM jobs WHERE (json_extract(jobs.trigger, '$.kind') = 'from-discussion' \
                 AND json_extract(jobs.trigger, '$.conversationId') IN (?1) AND jobs.deleted_at IS NULL)"
            ),
            &[json_to_sql(&conversation)],
        )?;
        let job = match existing {
            Some(found) => to_job(found)?,
            None => insert(&Value::Null, &Value::Null, &Value::Null)?,
        };
        return saved(connection, beyond.ids, now, &job, pushes(), true);
    }
    let workspace = input.workspace.clone().unwrap_or(Value::Null);
    let refusal = match check_fireable(
        connection,
        &project,
        &input.trigger,
        &pipeline,
        &template,
        None,
        runs_on,
        &workspace,
        beyond,
    )? {
        Some(refusal) => Some(refusal),
        None => template_refusal(
            connection,
            beyond.ids,
            now,
            &project,
            &input.trigger,
            &pipeline,
            &template,
        )?,
    };
    if let Some(refusal) = refusal {
        return Ok(problem(refusal));
    }
    let job = insert(&pipeline, &template, &workspace)?;
    saved(connection, beyond.ids, now, &job, pushes(), true)
}

/// `createJob(db, { projectId, name, trigger, pipelineId, template })` as the gallery's "Use this"
/// makes its schedule (W8 C6): the job's id, the sentence refusing it, or `None` where the
/// backend must answer.
#[allow(clippy::too_many_arguments)]
pub(crate) fn create_scheduled_job(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    project_id: &str,
    name: &str,
    trigger: Value,
    pipeline_id: &str,
    template: Value,
) -> Result<Option<Result<String, String>>, String> {
    let input = CreateInput {
        project: Some(Value::from(project_id)),
        name: name.to_owned(),
        trigger,
        pipeline: Some(Value::from(pipeline_id)),
        template: Some(template),
        budget: None,
        max_items: None,
        runs_on: None,
        workspace: None,
    };
    let beyond = Beyond {
        ids,
        replica: false,
        project_replica: false,
    };
    let done = create_job_in(connection, now, &input, &beyond).map_err(|fault| match fault {
        Fault::Thrown(error) | Fault::Internal(error) => error,
    })?;
    Ok(match done {
        Done::Forward => None,
        Done::Answer { data, .. } => Some(match data["problem"].as_str() {
            Some(problem) => Err(problem.to_owned()),
            None => Ok(data["job"]["id"].as_str().unwrap_or_default().to_owned()),
        }),
    })
}

/// `createJob(db, { projectId, name, trigger: { kind: "from-discussion", conversationId } })` as
/// `recordItemsFromConversation` makes it (rust/W8.md LA-3): the conversation's job, made on its
/// first approval and reused after, as its id; `None` where it is refused (a conversation gone).
pub(crate) fn conversation_job(
    connection: &Connection,
    ids: &dyn Ids,
    now: i64,
    project_id: Value,
    name: &str,
    conversation_id: &str,
) -> Result<Option<String>, String> {
    let input = CreateInput {
        project: Some(project_id),
        name: name.to_owned(),
        trigger: json!({ "kind": "from-discussion", "conversationId": conversation_id }),
        pipeline: None,
        template: None,
        budget: None,
        max_items: None,
        runs_on: None,
        workspace: None,
    };
    let beyond = Beyond {
        ids,
        replica: false,
        project_replica: false,
    };
    let done = create_job_in(connection, now, &input, &beyond).map_err(|fault| match fault {
        Fault::Thrown(error) | Fault::Internal(error) => error,
    })?;
    Ok(match done {
        Done::Forward => None,
        Done::Answer { data, .. } => data["job"]["id"].as_str().map(str::to_owned),
    })
}

/// `updateJob`: the job as it now stands, or the sentence refusing the edit.
fn update_job(
    connection: &Connection,
    now: i64,
    job_id: &str,
    edit: &Edit,
    beyond: &Beyond<'_>,
) -> Result<Result<Job, String>, Fault> {
    let Some(job) = job_by_id(connection, job_id)?.filter(|job| !job.deleted()) else {
        return Ok(Err(NO_JOB.into()));
    };
    if job.kind() == "from-discussion" {
        return Ok(Err("This job belongs to its conversation, so there is nothing here to change. Deleting it is what stops items being recorded as coming from that chat.".into()));
    }
    let name = match &edit.name {
        Some(name) => Value::String(super::js_trim(name).to_owned()),
        None => job_field(&job, "name").clone(),
    };
    if name == "" {
        return Ok(Err(NEEDS_A_NAME.into()));
    }
    let trigger = edit
        .trigger
        .clone()
        .unwrap_or_else(|| job_field(&job, "trigger").clone());
    if trigger["kind"] == "from-discussion" {
        return Ok(Err(
            "A job cannot be turned into a conversation's — pressing Create in a conversation makes its own.".into(),
        ));
    }
    let pipeline = edit
        .pipeline
        .clone()
        .unwrap_or_else(|| job_field(&job, "pipelineId").clone());
    let template = edit
        .template
        .clone()
        .unwrap_or_else(|| job_field(&job, "template").clone());
    let workspace = edit
        .workspace
        .clone()
        .unwrap_or_else(|| job_field(&job, "workspaceId").clone());
    let project = job_field(&job, "projectId").clone();
    let runs_on = edit
        .runs_on
        .clone()
        .or_else(|| job_field(&job, "runsOn").as_str().map(str::to_owned))
        .unwrap_or_else(|| DEFAULT_RUNS_ON.to_owned());
    if let Some(refusal) = check_fireable(
        connection,
        &project,
        &trigger,
        &pipeline,
        &template,
        Some(job_field(&job, "id")),
        &runs_on,
        &workspace,
        beyond,
    )? {
        return Ok(Err(refusal));
    }
    if (edit.trigger.is_some() || edit.pipeline.is_some() || edit.template.is_some())
        && let Some(refusal) = template_refusal(
            connection, beyond.ids, now, &project, &trigger, &pipeline, &template,
        )?
    {
        return Ok(Err(refusal));
    }
    let mut sets = vec![
        "name = ?1",
        "trigger = ?2",
        "pipeline_id = ?3",
        "template = ?4",
        "workspace_id = ?5",
        "updated_at = ?6",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    let mut parameters = vec![
        json_to_sql(&name),
        json_text(&trigger),
        json_to_sql(&pipeline),
        json_text(&template),
        json_to_sql(&workspace),
        Sql::Integer(now),
    ];
    for (column, value) in [
        ("budget_per_occurrence_cents", edit.budget.clone()),
        ("max_items_per_hour", edit.max_items.clone()),
        ("runs_on", edit.runs_on.clone().map(Value::String)),
    ] {
        if let Some(value) = value {
            parameters.push(json_to_sql(&value));
            sets.push(format!("{column} = ?{}", parameters.len()));
        }
    }
    parameters.push(Sql::Text(job_id.to_owned()));
    let found = returning_job(
        connection,
        &format!(
            "UPDATE jobs SET {} WHERE jobs.id = ?{} RETURNING {JOB_COLUMNS}",
            sets.join(", "),
            parameters.len()
        ),
        &parameters,
    )?;
    let Some(found) = found else {
        return Ok(Err(NO_JOB.into()));
    };
    drop_webhook_waivers(connection, now, beyond.replica)?;
    Ok(Ok(to_job(found)?))
}

/// `updateJobCommand`.
fn update_job_in(
    connection: &Connection,
    now: i64,
    job_id: &str,
    edit: &Edit,
    beyond: &Beyond<'_>,
) -> Result<Done, Fault> {
    match update_job(connection, now, job_id, edit, beyond)? {
        Err(refusal) => Ok(problem(refusal)),
        Ok(job) => saved(
            connection,
            beyond.ids,
            now,
            &job,
            vec![("config:changed", json!({}))],
            true,
        ),
    }
}

/// `regenerateWebhookSecretCommand`.
fn regenerate_secret_in(
    connection: &Connection,
    now: i64,
    job_id: &str,
    secret: &str,
    beyond: &Beyond<'_>,
) -> Result<Done, Fault> {
    let refused =
        |problem: &str| Done::answered(json!({ "job": null, "problem": problem }), Vec::new());
    let Some(job) = job_by_id(connection, job_id)?.filter(|job| !job.deleted()) else {
        return Ok(refused(NO_JOB));
    };
    if job.kind() != "webhook" {
        return Ok(refused(
            "This job is not triggered by a webhook, so it has no secret to replace.",
        ));
    }
    let mut trigger = job_field(&job, "trigger").clone();
    trigger["secret"] = Value::String(secret.to_owned());
    let edit = Edit {
        trigger: Some(trigger),
        ..Edit::default()
    };
    match update_job(connection, now, job_id, &edit, beyond)? {
        Err(problem) => Ok(refused(&problem)),
        Ok(job) => saved(connection, beyond.ids, now, &job, Vec::new(), false),
    }
}

/// `resumeJobCommand`: `resumeJob`, then for a watch job `resumeWatch` where the core runs the
/// watch intake it kicks (`watch`); elsewhere a watch job is the backend's to resume.
fn resume_job_in(
    connection: &Connection,
    now: i64,
    job_id: &str,
    watch_kicked_here: bool,
) -> Result<Done, Fault> {
    let id = Sql::Text(job_id.to_owned());
    let stored = row(
        connection,
        "SELECT trigger FROM jobs WHERE id = ?1",
        std::slice::from_ref(&id),
    )?;
    let watch = stored
        .and_then(|found| found.into_iter().next())
        .and_then(|trigger| json_column(&trigger).ok())
        .and_then(|trigger| parse_trigger(&trigger))
        .is_some_and(|trigger| trigger["kind"] == "watch");
    if watch && !watch_kicked_here {
        return Ok(Done::Forward);
    }
    let found = returning_job(
        connection,
        &format!(
            "UPDATE jobs SET paused_at = NULL, paused_reason = NULL, updated_at = ?1 WHERE jobs.id = ?2 RETURNING {JOB_COLUMNS}"
        ),
        &[Sql::Integer(now), id],
    )?;
    let Some(found) = found else {
        return Ok(Done::answered(json!({ "job": null }), Vec::new()));
    };
    let job = to_job(found)?;
    // `resumeWatch`: checked at once, its failure count started again (EO-753); the kick follows
    // the commit.
    if job.kind() == "watch" {
        #[allow(clippy::cast_precision_loss)]
        let at = now as f64;
        crate::core::jobs::rows::save_watch_state(
            connection,
            job_field(&job, "id").as_str().unwrap_or_default(),
            crate::core::jobs::rows::WatchPatch {
                consecutive_failures: Some(0.0),
                last_error: Some(None),
                next_check_at: Some(Some(at)),
                ..crate::core::jobs::rows::WatchPatch::default()
            },
        )
        .map_err(sql)?;
    }
    let summary = summary(connection, &job, now)?;
    Ok(Done::Answer {
        holds: summary_holds(&summary),
        data: json!({ "job": summary }),
        pushes: Vec::new(),
    })
}

/// `getItem(db, id)?.archivedAt`: `None` for no item (one with no type is none), else when it
/// was archived (`Null` for a live one).
fn item_archived_at(connection: &Connection, id: &Sql) -> Result<Option<Sql>, Fault> {
    let Some(found) = row(
        connection,
        "SELECT items.id, items.archived_at, items.spec FROM items \
         INNER JOIN item_types ON items.type_id = item_types.id WHERE items.id = ?1",
        std::slice::from_ref(id),
    )?
    else {
        return Ok(None);
    };
    json_column(&found[2])?;
    for extension in rows(
        connection,
        "SELECT data FROM item_extensions WHERE item_id = ?1",
        std::slice::from_ref(&found[0]),
    )
    .map_err(sql)?
    {
        json_column(extension.first().unwrap_or(&Sql::Null))?;
    }
    Ok(Some(found[1].clone()))
}

/// `setItemArchived(db, id, at)`.
fn archive_item(connection: &Connection, id: &Sql, at: i64) -> Result<(), Fault> {
    connection
        .execute(
            "UPDATE items SET archived_at = ?1 WHERE items.id = ?2",
            (at, id),
        )
        .map_err(sql)?;
    Ok(())
}

/// `deleteJobCommand` and `deleteJob`.
fn delete_job_in(
    connection: &Connection,
    now: i64,
    job_id: &str,
    archive_items: bool,
    replica: bool,
) -> Result<Done, Fault> {
    let config = ("config:changed", json!({}));
    let Some(job) = job_by_id(connection, job_id)?.filter(|job| !job.deleted()) else {
        return Ok(Done::answered(
            json!({ "deleted": false, "archivedItemCount": 0 }),
            vec![config],
        ));
    };
    if job.kind() == "from-discussion" {
        let conversation = json_to_sql(&job.view["trigger"]["conversationId"]);
        if matches!(
            item_archived_at(connection, &conversation)?,
            Some(Sql::Null)
        ) {
            archive_item(connection, &conversation, now)?;
        }
    }
    let mut archived = 0_u32;
    if archive_items {
        let fired = rows(
            connection,
            "SELECT item_id FROM job_occurrences WHERE (job_id = ?1 AND status = 'fired') ORDER BY due_at ASC, id ASC",
            &[Sql::Text(job_id.to_owned())],
        )
        .map_err(sql)?;
        let mut seen: Vec<Sql> = Vec::new();
        for item in fired
            .into_iter()
            .filter_map(|found| found.into_iter().next())
        {
            if matches!(item, Sql::Null) || seen.contains(&item) {
                continue;
            }
            seen.push(item.clone());
            if matches!(item_archived_at(connection, &item)?, Some(Sql::Null)) {
                archive_item(connection, &item, now)?;
                archived += 1;
            }
        }
    }
    let marked = returning_job(
        connection,
        &format!(
            "UPDATE jobs SET deleted_at = ?1, updated_at = ?1 WHERE jobs.id = ?2 RETURNING {JOB_COLUMNS}"
        ),
        &[Sql::Integer(now), Sql::Text(job_id.to_owned())],
    )?;
    if let Some(marked) = marked {
        drop_webhook_waivers(connection, now, replica)?;
        to_job(marked)?;
    }
    Ok(Done::answered(
        json!({ "deleted": true, "archivedItemCount": archived }),
        vec![("items:changed", json!({})), config],
    ))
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
