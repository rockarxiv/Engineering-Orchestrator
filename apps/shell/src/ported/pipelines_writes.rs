//! The writes of one route group made in Rust (`src/ported/PORTING.md`, "Writes"): the
//! channels whose handlers only write the database and emit pushes. The candidates are every
//! write channel of pipelines:*, pipeline:*, pipelineSteps:*, steps:*, modules:*, moduleVersions:*,
//! moduleTests:*, moduleSecrets:*, environmentVariables:*, scenario:*.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]. A candidate that
//! reaches the engine, the supervisor, the outbox, the file system, the keychain or the network
//! stays with the backend; the reasons are recorded here.
//!
//! Ported:
//!
//! - `pipelines:discardEdits` (`ipc/suggestionCommands.ts`, `discardEditsCommand`): the
//!   published version's own document written back over a diverged pipeline, as
//!   `restoreVersion` (`ipc/sectionCommands.ts`) writes it through `replacePipelineGraph`
//!   (`db/repos/pipelineStepsRepo.ts`), with `ensureCurrentVersion`, `catchUpCurrentVersion`,
//!   `createPipelineVersion` and `setCurrentVersion` (`pipelineVersionsRepo.ts`),
//!   `stepModuleVersion` and `pinEntryRules` (`moduleVersionsRepo.ts`); then the mark taken off
//!   (`clearDivergence`), and `config:changed` pushed whatever the answer (`announcePipeline`).
//!   It is not one of the channels a published section locks (`SECTION_LOCKED_CHANNELS`), so
//!   `sectionLockFor` answers it without asking `isReplica`. Tables: `pipelines`,
//!   `pipeline_steps`, `step_routes`, `pipeline_versions`, `published_sections`, `items` and
//!   `module_versions`. The TypeScript makes the graph's rewrite one transaction and the cleared
//!   mark a second write after it; here both are one, which leaves the same rows.
//!
//!   A handler that throws (a JSON column that does not parse, a live step or route the
//!   snapshot schema refuses, a version on another pipeline, a row a foreign key refuses) is
//!   answered "Internal error" with nothing written, as a packaged backend answers it.
//!
//! - Five of the channels a published pipelines section locks (`SECTION_LOCKED_CHANNELS`),
//!   each answered through `locked`: `Writer::section_lock` asked first, with the payload as it
//!   came, exactly where `handleIpcRequest` asks `sectionLockFor` (whether this desktop is a
//!   replica is in the backend's memory); its refusal answered as it is, and only then the
//!   payload checked against the contract. Each pushes `config:changed` on every answer it
//!   returns (`announcePipeline`), and nothing where it throws. None calls the engine or
//!   announces anything else.
//!   - `pipelines:create` (`createPipelineCommand`): `pipelineHome` over the project named or
//!     `activeProjectId` (`ui.activeProjectId`, else the oldest live project), refusing none, a
//!     project that has gone, and the gallery's Preview (`previewProjectId`, its setting bound as
//!     better-sqlite3 binds it); then `createPipeline`, every column drizzle names, positioned at
//!     `Date.now()`. Tables: `projects`, `app_settings`, `pipelines`.
//!   - `pipelines:update` (`updatePipelineCommand`): the fields sent and `updated_at`, the
//!     pipeline read back through `getPipeline` (every JSON column parsed) and held to
//!     `PipelineViewSchema` after the push, as `handleIpcRequest` holds it. Table: `pipelines`.
//!   - `pipelines:setWebhookUnattended` (`setWebhookUnattendedCommand`): turning it on reads the
//!     pipeline's live jobs as `toJob` does (`pipelineHasWebhookEntry`), so a trigger or template
//!     its schema refuses throws, as `JobTriggerSchema.parse` does; this zod counts a string's
//!     `.min` in code points. Tables: `pipelines`, `jobs`.
//!   - `pipelines:delete` (`deletePipelineCommand`): the pipeline's live steps, every item joined
//!     to its type with its extensions, and every queued or running run, hydrated as their
//!     repositories do; refused while a run is active on an item standing on one of those steps,
//!     archived ones included; otherwise each such item not yet archived is (`setItemArchived`,
//!     which neither moves it nor touches `updated_at`), and the pipeline too. Tables:
//!     `pipeline_steps`, `items`, `item_types`, `item_extensions`, `runs`, `pipelines`.
//!   - `modules:archive` (`archiveModuleCommand`): refused while any step of any pipeline,
//!     retired ones included, runs the module (`usageByModuleId` over `listPipelineSteps`).
//!     Tables: `modules`, `pipeline_steps`.
//!
//! Left with the backend, because each needs more than the database and its pushes:
//!
//! - The other locked channels, for what they do besides the lock, which is now askable:
//!   - `pipeline:save` (`savePipeline`) judges the graph against the pack registry built at start
//!     (`registryForProject`, the entry rule kinds and step kinds), cancels superseded runs
//!     (`engine.cancelRun`, which no effect kind announces) and wakes the engine, and clears a
//!     removed step's secrets from the keychain-encrypted files (`clearStepSecrets`). The pack
//!     registry must move first.
//!   - `pipelines:import` validates the document against pack-contributed schemas, writes agents
//!     and item types from the registry, asks the runtimes who is signed in
//!     (`signedInBackends`) and schedules the imported modules' tests.
//!     The pack registry and the runtimes must move first.
//!   - `modules:save` and `moduleVersions:restore` schedule the module's tests in the runner's
//!     in-memory queue (`moduleTests.schedule`), which runs module code in the module host;
//!     `modules:approve` runs them there and waits; `moduleVersions:restore` also follows an
//!     approved version onto pipelines (`followApprovedModule`). The module test runner must
//!     move first.
//!   - `scenario:apply` is a module save (the runner again), and wakes the engine.
//! - `pipeline:keepOwnVersion` resolves a held template update on `conflictRecord()`, which is
//!   the organisation's record (the outbox, the network) wherever the backend was given one.
//! - `pipeline:moveStepItems` moves each item through `recordFor(db).applyTransition`, the
//!   record's transition path (invariant 1), with a Jira push and an assignee on arrival.
//! - `pipelines:suggest` sends the pipeline to the organisation server (`managed.client()`).
//! - `steps:setOwner` adopts a person or group this machine does not have yet by asking the
//!   organisation's list (`fromTheList`, the network).
//! - `moduleTests:save` and `moduleTests:delete` write the case and then `runner.schedule` the
//!   module's tests: the runner's in-memory queue, and module code run in the module host.
//!   `moduleTests:run` runs them and waits.
//! - `moduleSecrets:set` and `moduleSecrets:clear` write the keychain-encrypted files in the
//!   scope directories under userData; `environmentVariables:set` and
//!   `environmentVariables:clear` write the variable files beside them. The file system and the
//!   keychain, not the database.
//! - `scenario:open` creates the module's thread and answers `conversationView`, which reads
//!   the supervisor's in-memory drafts (`liveDrafts`) and the runtimes' capabilities.
//!   `scenario:clear`, `scenario:send` and `scenario:answer` cancel runs and wake the engine
//!   (`engine.cancelRun`, `engine.notifyStateChange`); `scenario:send` also promotes attachments
//!   from staged storage on disk.

use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use super::js;
use super::store::Store;
use super::write::{Writer, new_id};
use super::{expected, object};
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 6] = [
    "modules:archive",
    "pipelines:create",
    "pipelines:delete",
    "pipelines:discardEdits",
    "pipelines:setWebhookUnattended",
    "pipelines:update",
];

/// `discardEditsCommand`'s refusals, word for word.
const NOTHING_EDITED: &str =
    "Nothing has been edited locally on this pipeline, so there is nothing to discard.";
const NOT_HELD: &str = "This machine does not hold the version your organisation published, so there is nothing to put back. \
     It will arrive on the next sync — try again then.";
/// `PIPELINE_NEEDS_PROJECT` (`ipc/pipelineHome.ts`).
const PIPELINE_NEEDS_PROJECT: &str = "A pipeline belongs to a project, and there is no project to put this one on. Make a project first, then try again. Nothing was written.";
/// `WEBHOOK_UNATTENDED_NO_ENTRY` (`packages/core/src/webhookUnattended.ts`).
const WEBHOOK_UNATTENDED_NO_ENTRY: &str = "No webhook job files onto this pipeline, so there is nothing to send on unread. Nothing was changed.";
/// `ACTIVE_PROJECT_KEY` (`ipc/repositoryCommands.ts`) and `PREVIEW_PROJECT_KEY`
/// (`gallery/commands.ts`).
const ACTIVE_PROJECT_KEY: &str = "ui.activeProjectId";
const PREVIEW_PROJECT_KEY: &str = "gallery.previewProjectId";
/// zod's issue for an empty `z.string().min(1)`.
const TOO_SHORT: &str = "Too small: expected string to have >=1 characters";

/// `DEFAULT_WATCH_GIVE_UP_HOURS` (`packages/core/src/watch.ts`).
const DEFAULT_WATCH_GIVE_UP_HOURS: i64 = 168;
/// `MODULE_ENTRY_RULE_KIND` (`packages/core/src/entryRules.ts`).
const MODULE_ENTRY_RULE_KIND: &str = "module";
/// `Number.MAX_SAFE_INTEGER`, zod's bound on `.int()`.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let _ = store;
    let discard = Arc::clone(&writer);
    router
        .with(
            "pipelines:discardEdits",
            move |request: Request| -> Answer {
                super::answer(&request, check_pipeline_id, |pipeline_id| {
                    let now = discard.now();
                    let answer = discard
                        .write(|transaction| discard_edits(transaction, now, &pipeline_id))?;
                    // `announcePipeline`: every answer, refusals included.
                    discard.push("config:changed", json!({}));
                    // The response schema, after the writes and the push as in
                    // `handleIpcRequest`: `version` is `z.number().int().positive().nullable()`.
                    match &answer["version"] {
                        Value::Null => Ok(answer),
                        version => match version.as_f64() {
                            Some(it) if it.fract() == 0.0 && it > 0.0 && it <= MAX_SAFE => {
                                Ok(answer)
                            }
                            _ => Err("a version number the response schema refuses".to_owned()),
                        },
                    }
                })
            },
        )
        .with("pipelines:create", locked(&writer, check_create, create))
        .with("pipelines:update", locked(&writer, check_update, update))
        .with("pipelines:delete", locked(&writer, check_id, delete))
        .with(
            "pipelines:setWebhookUnattended",
            locked(&writer, check_webhook_unattended, set_webhook_unattended),
        )
        .with("modules:archive", locked(&writer, check_id, archive_module))
}

/// A channel in `SECTION_LOCKED_CHANNELS`, answered as `handleIpcRequest` answers one: the lock
/// asked of the backend first, with the payload as it came, before anything reads it; then the
/// payload checked, and the write made.
fn locked<P: Send + 'static>(
    writer: &Arc<Writer>,
    check: fn(Option<&Value>) -> Result<P, Vec<String>>,
    run: fn(&Writer, P) -> Result<Value, String>,
) -> impl Fn(Request) -> Answer + Send + Sync + 'static {
    let writer = Arc::clone(writer);
    move |request: Request| -> Answer {
        let writer = Arc::clone(&writer);
        Box::pin(async move {
            match writer
                .section_lock(&request.channel, request.payload.as_ref())
                .await
            {
                Ok(Some(refusal)) => refusal,
                Ok(None) => super::answer(&request, check, |payload| run(&writer, payload)).await,
                Err(error) => {
                    eprintln!(
                        "[eo-shell] {} could not ask for the section lock: {error}",
                        request.channel
                    );
                    json!({ "ok": false, "error": { "message": "Internal error" } })
                }
            }
        })
    }
}

/// `z.object({ pipelineId: z.string() })`.
fn check_pipeline_id(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let fields = object(payload)?;
    match fields.get("pipelineId") {
        Some(Value::String(id)) => Ok(id.clone()),
        other => Err(vec![expected("string", other)]),
    }
}

// ── The payloads of the locked channels ────────────────────────────

/// `pipelines:create`'s payload.
struct Create {
    project_id: Option<String>,
    name: String,
    icon: Option<String>,
}

/// `pipelines:update`'s payload: each optional field absent, or what it is set to.
struct Update {
    id: String,
    name: Option<String>,
    icon: Option<Option<String>>,
    position: Option<f64>,
}

/// `pipelines:setWebhookUnattended`'s payload.
struct WebhookUnattended {
    pipeline_id: String,
    unattended: bool,
}

/// `z.string()`, its issue added where it fails.
fn a_string(value: Option<&Value>, issues: &mut Vec<String>) -> Option<String> {
    match value {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.string().min(1)`.
fn a_name(value: Option<&Value>, issues: &mut Vec<String>) -> Option<String> {
    let name = a_string(value, issues)?;
    if name.is_empty() {
        issues.push(TOO_SHORT.to_owned());
        return None;
    }
    Some(name)
}

/// `z.string().nullable()`.
fn a_nullable_string(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Option<String>> {
    match value {
        Some(Value::Null) => Some(None),
        other => a_string(other, issues).map(Some),
    }
}

/// `z.object({ projectId: z.string().nullable(), name: z.string().min(1), icon:
/// z.string().nullable().optional() })`.
fn check_create(payload: Option<&Value>) -> Result<Create, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let project_id = a_nullable_string(fields.get("projectId"), &mut issues);
    let name = a_name(fields.get("name"), &mut issues);
    let icon = match fields.get("icon") {
        None => Some(None),
        some => a_nullable_string(some, &mut issues),
    };
    match (project_id, name, icon) {
        (Some(project_id), Some(name), Some(icon)) if issues.is_empty() => Ok(Create {
            project_id,
            name,
            icon,
        }),
        _ => Err(issues),
    }
}

/// `z.object({ id: z.string(), name: z.string().min(1).optional(), icon:
/// z.string().nullable().optional(), position: z.number().optional() })`.
fn check_update(payload: Option<&Value>) -> Result<Update, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = a_string(fields.get("id"), &mut issues);
    let name = match fields.get("name") {
        None => Some(None),
        some => a_name(some, &mut issues).map(Some),
    };
    let icon = match fields.get("icon") {
        None => Some(None),
        some => a_nullable_string(some, &mut issues).map(Some),
    };
    let position = match fields.get("position") {
        None => Some(None),
        Some(Value::Number(number)) => number.as_f64().map(Some),
        other => {
            issues.push(expected("number", other));
            None
        }
    };
    match (id, name, icon, position) {
        (Some(id), Some(name), Some(icon), Some(position)) if issues.is_empty() => Ok(Update {
            id,
            name,
            icon,
            position,
        }),
        _ => Err(issues),
    }
}

/// `z.object({ id: z.string() })`.
fn check_id(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let fields = object(payload)?;
    match fields.get("id") {
        Some(Value::String(id)) => Ok(id.clone()),
        other => Err(vec![expected("string", other)]),
    }
}

/// `z.object({ pipelineId: z.string(), unattended: z.boolean() })`.
fn check_webhook_unattended(payload: Option<&Value>) -> Result<WebhookUnattended, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let pipeline_id = a_string(fields.get("pipelineId"), &mut issues);
    let unattended = match fields.get("unattended") {
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    };
    match (pipeline_id, unattended) {
        (Some(pipeline_id), Some(unattended)) if issues.is_empty() => Ok(WebhookUnattended {
            pipeline_id,
            unattended,
        }),
        _ => Err(issues),
    }
}

// ── pipelines:create, :update, :setWebhookUnattended, :delete ────────

/// `announcePipeline(createPipelineCommand(db, payload))`.
fn create(writer: &Writer, payload: Create) -> Result<Value, String> {
    let now = writer.now();
    let answer = writer.write(|transaction| create_pipeline(transaction, now, &payload))?;
    writer.push("config:changed", json!({}));
    Ok(answer)
}

/// `createPipelineCommand`: an empty pipeline on the project named, or else the one the window
/// is on, positioned at `Date.now()`; or the refusal, with nothing written.
fn create_pipeline(connection: &Connection, now: i64, payload: &Create) -> Fallible<Value> {
    let named = match &payload.project_id {
        Some(id) => Some(Sql::Text(id.clone())),
        None => active_project_id(connection)?,
    };
    let Some(project_id) = pipeline_home(connection, named)? else {
        return Ok(json!({ "pipeline": null, "problem": PIPELINE_NEEDS_PROJECT }));
    };
    // `createPipeline`, every column drizzle names: its defaults (`false`, `[]`) bound, NULL for
    // the rest.
    let id = new_id();
    let icon = payload.icon.clone().map_or(Sql::Null, Sql::Text);
    connection.execute(
        "INSERT INTO pipelines (id, project_id, name, icon, entry_step_id, position, preview_item, trial_at, \
         trial_conversation_id, trial_target_pipeline_id, trial_plan, trial_step_sources, trial_design, trial_actions, \
         archived_at, current_version_id, diverged_from_version_id, diverged_at, webhook_unattended, entry_rules, \
         template_slug, template_version, template_base_id, template_step_ids, template_base_moved_at, \
         template_applied, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, NULL, ?5, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, \
         0, '[]', NULL, NULL, NULL, NULL, NULL, NULL, ?5, ?5)",
        rusqlite::params_from_iter([
            Sql::Text(id.clone()),
            project_id.clone(),
            Sql::Text(payload.name.clone()),
            icon.clone(),
            Sql::Integer(now),
        ]),
    )?;
    Ok(json!({
        "pipeline": {
            "id": id,
            "projectId": raw(&project_id),
            "name": payload.name,
            "icon": raw(&icon),
            "entryStepId": null,
            "position": now,
            "archivedAt": null,
        },
        "problem": null,
    }))
}

/// `pipelineHome`: the project a new pipeline goes on, or none where there is no project, it has
/// gone, or it is the gallery's Preview.
fn pipeline_home(connection: &Connection, project_id: Option<Sql>) -> Fallible<Option<Sql>> {
    let Some(project_id) = project_id else {
        return Ok(None);
    };
    let found: Option<Sql> = connection
        .query_row(
            "SELECT id FROM projects WHERE id = ?1",
            [&project_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(found) = found else {
        return Ok(None);
    };
    if preview_project_id(connection)?.is_some_and(|preview| preview == found) {
        return Ok(None);
    }
    Ok(Some(found))
}

/// `activeProjectId`: the stored project where it is a live one, else the oldest live one.
fn active_project_id(connection: &Connection) -> Fallible<Option<Sql>> {
    let mut statement =
        connection.prepare("SELECT id, archived_at FROM projects ORDER BY created_at ASC")?;
    let live: Vec<Sql> = statement
        .query_map([], |row| Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|(_, archived)| *archived == Sql::Null)
        .map(|(id, _)| id)
        .collect();
    drop(statement);
    let Some(first) = live.first().cloned() else {
        return Ok(None);
    };
    let stored = setting(connection, ACTIVE_PROJECT_KEY)?;
    Ok(Some(
        live.into_iter()
            .find(|id| matches!((id, &stored), (Sql::Text(id), Some(Value::String(stored))) if id == stored))
            .unwrap_or(first),
    ))
}

/// `previewProjectId`: the remembered project, while it exists. The remembered value is bound as
/// better-sqlite3 binds it: a number as a double, and one it cannot bind throws.
fn preview_project_id(connection: &Connection) -> Fallible<Option<Sql>> {
    let bound = match setting(connection, PREVIEW_PROJECT_KEY)? {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(id)) => Sql::Text(id),
        Some(Value::Number(number)) => Sql::Real(number.as_f64().unwrap_or(f64::NAN)),
        Some(_) => {
            return Err(broken(
                "SQLite3 can only bind numbers, strings, bigints, buffers, and null",
            ));
        }
    };
    connection
        .query_row("SELECT id FROM projects WHERE id = ?1", [bound], |row| {
            row.get(0)
        })
        .optional()
}

/// `getSetting`: the stored JSON, parsed (a value that is not JSON throws), or nothing.
fn setting(connection: &Connection, key: &str) -> Fallible<Option<Value>> {
    let value: Option<Sql> = connection
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()?;
    value.map(|value| json_column(&value)).transpose()
}

/// `announcePipeline(updatePipelineCommand(db, payload))`, the answer then held to
/// `PipelineViewSchema` as `handleIpcRequest` holds it: after the write and the push.
fn update(writer: &Writer, payload: Update) -> Result<Value, String> {
    let now = writer.now();
    let view = writer.write(|transaction| update_pipeline(transaction, now, &payload))?;
    writer.push("config:changed", json!({}));
    if !pipeline_view_parses(&view) {
        return Err("a pipeline the response schema refuses".to_owned());
    }
    Ok(json!({ "pipeline": view }))
}

/// `updatePipelineCommand`: the fields sent, and `updated_at`, written; the pipeline read back.
/// An unknown pipeline throws.
fn update_pipeline(connection: &Connection, now: i64, payload: &Update) -> Fallible<Value> {
    if pipeline_row(connection, &payload.id)?.is_none() {
        return Err(broken(format!("no pipeline {}", payload.id)));
    }
    let mut sets = vec!["updated_at = ?2".to_owned()];
    let mut values = vec![Sql::Text(payload.id.clone()), Sql::Integer(now)];
    if let Some(name) = &payload.name {
        values.push(Sql::Text(name.clone()));
        sets.push(format!("name = ?{}", values.len()));
    }
    if let Some(icon) = &payload.icon {
        values.push(icon.clone().map_or(Sql::Null, Sql::Text));
        sets.push(format!("icon = ?{}", values.len()));
    }
    if let Some(position) = payload.position {
        // better-sqlite3 binds a JavaScript number as a double.
        values.push(Sql::Real(position));
        sets.push(format!("position = ?{}", values.len()));
    }
    connection.execute(
        &format!("UPDATE pipelines SET {} WHERE id = ?1", sets.join(", ")),
        rusqlite::params_from_iter(values),
    )?;
    let updated = pipeline_row(connection, &payload.id)?
        .ok_or_else(|| broken(format!("no pipeline {}", payload.id)))?;
    Ok(updated.view)
}

/// A `pipelines` row as `getPipeline` reads it: its view, and whether it may send unread.
struct PipelineRow {
    view: Value,
    webhook_unattended: bool,
}

/// `getPipeline`: every JSON column parsed as drizzle parses it (one that is not JSON throws).
fn pipeline_row(connection: &Connection, id: &str) -> Fallible<Option<PipelineRow>> {
    let row: Option<Vec<Sql>> = connection
        .query_row(
            "SELECT id, project_id, name, icon, entry_step_id, position, archived_at, webhook_unattended, \
             preview_item, trial_plan, trial_step_sources, trial_design, trial_actions, entry_rules, \
             template_step_ids, template_applied FROM pipelines WHERE id = ?1",
            [id],
            |row| (0..16).map(|index| row.get(index)).collect(),
        )
        .optional()?;
    let Some(row) = row else {
        return Ok(None);
    };
    for column in &row[8..] {
        json_column(column)?;
    }
    let mut view = Map::new();
    for (index, key) in [
        "id",
        "projectId",
        "name",
        "icon",
        "entryStepId",
        "position",
        "archivedAt",
    ]
    .iter()
    .enumerate()
    {
        view.insert((*key).to_owned(), raw(&row[index]));
    }
    Ok(Some(PipelineRow {
        view: Value::Object(view),
        webhook_unattended: js::drizzle_bool((&row[7]).into()),
    }))
}

/// `PipelineViewSchema.safeParse(view).success`.
fn pipeline_view_parses(view: &Value) -> bool {
    let field = |key: &str| view.get(key).unwrap_or(&Value::Null);
    let finite = |value: &Value| value.as_f64().is_some_and(f64::is_finite);
    field("id").is_string()
        && field("name").is_string()
        && ["projectId", "icon", "entryStepId"]
            .iter()
            .all(|key| matches!(field(key), Value::Null | Value::String(_)))
        && finite(field("position"))
        && (field("archivedAt").is_null() || finite(field("archivedAt")))
}

/// `announcePipeline(setWebhookUnattendedCommand(db, payload))`.
fn set_webhook_unattended(writer: &Writer, payload: WebhookUnattended) -> Result<Value, String> {
    let now = writer.now();
    let answer = writer.write(|transaction| webhook_unattended(transaction, now, &payload))?;
    writer.push("config:changed", json!({}));
    Ok(answer)
}

/// `setWebhookUnattendedCommand`: turning it on refused where no webhook job files onto the
/// pipeline; the column written only where it changes. An unknown pipeline throws.
fn webhook_unattended(
    connection: &Connection,
    now: i64,
    payload: &WebhookUnattended,
) -> Fallible<Value> {
    let Some(existing) = pipeline_row(connection, &payload.pipeline_id)? else {
        return Err(broken(format!("no pipeline {}", payload.pipeline_id)));
    };
    if payload.unattended && !has_webhook_entry(connection, &payload.pipeline_id)? {
        return Ok(json!({
            "unattended": existing.webhook_unattended,
            "refused": WEBHOOK_UNATTENDED_NO_ENTRY,
        }));
    }
    if existing.webhook_unattended != payload.unattended {
        connection.execute(
            "UPDATE pipelines SET webhook_unattended = ?2, updated_at = ?3 WHERE id = ?1",
            (&payload.pipeline_id, i64::from(payload.unattended), now),
        )?;
    }
    Ok(json!({ "unattended": payload.unattended, "refused": null }))
}

/// `pipelineHasWebhookEntry`: every live job on the pipeline read as `toJob` reads it (a trigger
/// or template its schema refuses throws), and whether one is a webhook's.
pub(crate) fn has_webhook_entry(connection: &Connection, pipeline_id: &str) -> Fallible<bool> {
    let mut statement = connection.prepare(
        "SELECT trigger, template FROM jobs WHERE (pipeline_id = ?1 AND deleted_at IS NULL)",
    )?;
    let rows: Vec<(Sql, Sql)> = statement
        .query_map([pipeline_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    let mut webhook = false;
    for (trigger, template) in &rows {
        let trigger = json_column(trigger)?;
        let kind = job_trigger_kind(&trigger)
            .ok_or_else(|| broken("a job trigger JobTriggerSchema refuses"))?;
        let template = json_column(template)?;
        if !template.is_null() && !job_template_parses(&template) {
            return Err(broken("a job template JobTemplateSchema refuses"));
        }
        webhook |= kind == "webhook";
    }
    Ok(webhook)
}

/// `pipelines:delete`, announced.
fn delete(writer: &Writer, pipeline_id: String) -> Result<Value, String> {
    let now = writer.now();
    let answer = writer.write(|transaction| delete_pipeline(transaction, now, &pipeline_id))?;
    writer.push("config:changed", json!({}));
    Ok(answer)
}

/// `deletePipelineCommand`: refused while a run is active on an item standing on one of the
/// pipeline's live steps; otherwise each of those items not yet archived is, and the pipeline
/// too. The reads hydrate every step of the pipeline, every typed item, their extensions and
/// every active run as the repositories do, so a JSON column that is not JSON throws.
fn delete_pipeline(connection: &Connection, now: i64, pipeline_id: &str) -> Fallible<Value> {
    // `listStepsForPipeline`.
    let mut statement = connection.prepare(
        "SELECT id, inputs, results, brief FROM pipeline_steps \
         WHERE (pipeline_id = ?1 AND retired_version IS NULL) ORDER BY position ASC",
    )?;
    let steps: Vec<[Sql; 4]> = statement
        .query_map([pipeline_id], |row| {
            Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    for step in &steps {
        for column in &step[1..] {
            json_column(column)?;
        }
    }
    let step_ids: Vec<&Sql> = steps.iter().map(|step| &step[0]).collect();

    // `listItemsIncludingArchived`: every item joined to its type, then their extensions.
    let mut statement = connection.prepare(
        "SELECT items.id, items.step_id, items.archived_at, items.spec FROM items \
         INNER JOIN item_types ON items.type_id = item_types.id",
    )?;
    let items: Vec<[Sql; 4]> = statement
        .query_map([], |row| {
            Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    for item in &items {
        json_column(&item[3])?;
    }
    if !items.is_empty() {
        let mut statement = connection.prepare(
            "SELECT data FROM item_extensions WHERE item_id IN \
             (SELECT items.id FROM items INNER JOIN item_types ON items.type_id = item_types.id)",
        )?;
        let data: Vec<Sql> = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        drop(statement);
        for data in &data {
            json_column(data)?;
        }
    }

    // `listActiveRuns`.
    let mut statement = connection.prepare(
        "SELECT item_id, dispatched_in, result, verification, checks FROM runs \
         WHERE status IN ('queued', 'running')",
    )?;
    let runs: Vec<[Sql; 5]> = statement
        .query_map([], |row| {
            Ok([
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ])
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    for run in &runs {
        for column in &run[1..] {
            json_column(column)?;
        }
    }

    let on_pipeline: Vec<&[Sql; 4]> = items
        .iter()
        .filter(|item| item[1] != Sql::Null && step_ids.contains(&&item[1]))
        .collect();
    if on_pipeline
        .iter()
        .any(|item| runs.iter().any(|run| run[0] == item[0]))
    {
        return Ok(json!({ "deleted": false, "archivedItemCount": 0, "blockedByActiveRun": true }));
    }
    let mut archived = 0_i64;
    for item in on_pipeline {
        if item[2] != Sql::Null {
            continue;
        }
        connection.execute(
            "UPDATE items SET archived_at = ?2 WHERE id = ?1",
            (&item[0], now),
        )?;
        archived += 1;
    }
    connection.execute(
        "UPDATE pipelines SET archived_at = ?2, updated_at = ?2 WHERE id = ?1",
        (pipeline_id, now),
    )?;
    Ok(json!({ "deleted": true, "archivedItemCount": archived, "blockedByActiveRun": false }))
}

// ── modules:archive ────────────────────────────────────────────────

/// `announcePipeline(archiveModuleCommand(db, payload))`.
fn archive_module(writer: &Writer, module_id: String) -> Result<Value, String> {
    let now = writer.now();
    let answer = writer.write(|transaction| archive(transaction, now, &module_id))?;
    writer.push("config:changed", json!({}));
    Ok(answer)
}

/// `archiveModuleCommand`: refused while a step, any step of any pipeline, retired ones
/// included, runs the module; an unknown module is answered as not archived.
fn archive(connection: &Connection, now: i64, module_id: &str) -> Fallible<Value> {
    // `getModule`, whose manifest is parsed.
    let manifest: Option<Sql> = connection
        .query_row(
            "SELECT manifest FROM modules WHERE id = ?1",
            [module_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(manifest) = manifest else {
        return Ok(json!({ "archived": false, "usedByStepCount": 0 }));
    };
    json_column(&manifest)?;
    // `usageByModuleId`, over `listPipelineSteps`.
    let mut statement = connection
        .prepare("SELECT type, entry_action, inputs, results, brief FROM pipeline_steps")?;
    let steps: Vec<[Sql; 5]> = statement
        .query_map([], |row| {
            Ok([
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ])
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    let mut used = 0_i64;
    for step in &steps {
        for column in &step[2..] {
            json_column(column)?;
        }
        if matches!(&step[0], Sql::Text(kind) if kind == "module")
            && matches!(&step[1], Sql::Text(module) if module == module_id)
        {
            used += 1;
        }
    }
    if used > 0 {
        return Ok(json!({ "archived": false, "usedByStepCount": used }));
    }
    connection.execute(
        "UPDATE modules SET archived_at = ?2, updated_at = ?2 WHERE id = ?1",
        (module_id, now),
    )?;
    Ok(json!({ "archived": true, "usedByStepCount": 0 }))
}

// ── JobTriggerSchema and JobTemplateSchema, as `toJob` parses them ──

/// The kind of a trigger `JobTriggerSchema` accepts, or nothing where it refuses it.
fn job_trigger_kind(trigger: &Value) -> Option<&str> {
    let fields = trigger.as_object()?;
    let kind = fields.get("kind")?.as_str()?;
    let get = |key: &str| fields.get(key);
    let accepted = match kind {
        "manual" => true,
        "schedule" => {
            job_schedule_parses(get("schedule")?)
                && filled_text(get("timeZone"), 1)
                && get("catchUpWithinMinutes").is_none_or(|minutes| int_in(minutes, 0.0, MAX_SAFE))
        }
        "from-discussion" => filled_text(get("conversationId"), 1),
        "webhook" => {
            get("path")
                .and_then(Value::as_str)
                .is_some_and(webhook_path)
                && filled_text(get("secret"), 32)
                && get("mapping").is_none_or(webhook_mapping_parses)
        }
        "watch" => {
            filled_text(get("moduleId"), 1)
                && get("inputs").is_none_or(Value::is_object)
                && get("everyMinutes").is_some_and(|every| int_in(every, 1.0, MAX_SAFE))
                && get("waitWhileOpen").is_none_or(Value::is_boolean)
        }
        _ => false,
    };
    accepted.then_some(kind)
}

/// `JobScheduleSchema`.
fn job_schedule_parses(schedule: &Value) -> bool {
    let Some(fields) = schedule.as_object() else {
        return false;
    };
    let in_range = |key: &str, high: f64| {
        fields
            .get(key)
            .is_some_and(|value| int_in(value, 0.0, high))
    };
    match fields.get("kind").and_then(Value::as_str) {
        Some("daily") => in_range("hour", 23.0) && in_range("minute", 59.0),
        Some("weekly") => {
            in_range("weekday", 6.0) && in_range("hour", 23.0) && in_range("minute", 59.0)
        }
        Some("cron") => filled_text(fields.get("expression"), 1),
        _ => false,
    }
}

/// `WebhookMappingSchema`.
fn webhook_mapping_parses(mapping: &Value) -> bool {
    let Some(fields) = mapping.as_object() else {
        return false;
    };
    ["title", "body", "eventKey"].iter().all(|key| {
        matches!(
            fields.get(*key),
            None | Some(Value::Null | Value::String(_))
        )
    }) && fields.get("spec").is_none_or(|spec| {
        spec.as_object()
            .is_some_and(|spec| spec.values().all(Value::is_string))
    })
}

/// `JobTemplateSchema`.
fn job_template_parses(template: &Value) -> bool {
    let Some(fields) = template.as_object() else {
        return false;
    };
    filled_text(fields.get("type"), 1)
        && filled_text(fields.get("title"), 1)
        && matches!(
            fields.get("body"),
            None | Some(Value::Null | Value::String(_))
        )
}

/// `WEBHOOK_PATH_PATTERN`: `/^[a-z0-9][a-z0-9-]{2,63}$/`.
fn webhook_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    (3..=64).contains(&bytes.len())
        && bytes
            .first()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// `z.string().min(least)`, which this zod counts in code points (`$ZodCheckMinLength`).
fn filled_text(value: Option<&Value>, least: usize) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|text| text.chars().count() >= least)
}

/// `z.number().int().min(low).max(high)`.
fn int_in(value: &Value, low: f64, high: f64) -> bool {
    value.as_f64().is_some_and(|number| {
        number.is_finite()
            && number.fract() == 0.0
            && number.abs() <= MAX_SAFE
            && number >= low
            && number <= high
    })
}

/// What a write here fails with: SQLite's errors, and the handler's own throws.
type Fallible<T> = rusqlite::Result<T>;

/// A throw in the TypeScript: the transaction is rolled back and the channel answers an error.
fn broken(message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(message.into().into())
}

// ── discardEditsCommand ─────────────────────────────────────────────

fn discard_edits(connection: &Connection, now: i64, pipeline_id: &str) -> Fallible<Value> {
    let refuse =
        |problem: String| json!({ "discarded": false, "version": null, "problem": problem });
    let Some(diverged_from) = divergence(connection, pipeline_id)? else {
        return Ok(refuse(NOTHING_EDITED.to_owned()));
    };
    // `publishedPipelineRow(…)?.versionId ?? divergence(…)?.versionId ?? null`, where a
    // divergence's own version is never null (`?? ""`).
    let published: Option<Sql> = connection
        .query_row(
            "SELECT version_id FROM published_sections WHERE section = 'pipelines' AND subject_id = ?1",
            [pipeline_id],
            |row| row.get(0),
        )
        .optional()?;
    let version_id = match published {
        Some(id) if id != Sql::Null => id,
        _ => diverged_from,
    };
    let version: Option<(Sql, Sql)> = connection
        .query_row(
            "SELECT id, number FROM pipeline_versions WHERE id = ?1",
            [&version_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((version_id, number)) = version else {
        return Ok(refuse(NOT_HELD.to_owned()));
    };
    if let Some(problem) = restore_version(connection, now, pipeline_id, &version_id, &number)? {
        return Ok(refuse(problem));
    }
    // `clearDivergence`.
    connection.execute(
        "UPDATE pipelines SET diverged_from_version_id = NULL, diverged_at = NULL, updated_at = ?2 WHERE id = ?1",
        (pipeline_id, now),
    )?;
    Ok(json!({ "discarded": true, "version": raw(&number), "problem": null }))
}

/// `divergence`: the version a diverged pipeline was made from (`""` where the row names none),
/// or nothing where it has not diverged or does not exist.
fn divergence(connection: &Connection, pipeline_id: &str) -> Fallible<Option<Sql>> {
    let row: Option<(Sql, Sql)> = connection
        .query_row(
            "SELECT diverged_from_version_id, diverged_at FROM pipelines WHERE id = ?1",
            [pipeline_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(match row {
        None | Some((_, Sql::Null)) => None,
        Some((Sql::Null, _)) => Some(Sql::Text(String::new())),
        Some((version, _)) => Some(version),
    })
}

/// `restoreVersion`: the version's document written back as the live graph, or why not.
fn restore_version(
    connection: &Connection,
    now: i64,
    pipeline_id: &str,
    version_id: &Sql,
    number: &Sql,
) -> Fallible<Option<String>> {
    let label = format!("v{}", js_text(number));
    let Some(snapshot) = stored_snapshot(connection, version_id)? else {
        return Ok(Some(format!(
            "EO cannot read the document {label} froze, so there is nothing to roll back to."
        )));
    };
    match replace_graph(connection, now, pipeline_id, &snapshot, version_id)? {
        Ok(()) => Ok(None),
        Err(holding) => {
            let holding: Vec<String> = holding
                .iter()
                .map(|(name, count)| format!("{name} ({count})"))
                .collect();
            Ok(Some(format!(
                "Rolling back to {label} would remove a step work is standing on: {}. \
                 Move that work first — it goes through the ordinary transition path and each item is told why.",
                holding.join(", ")
            )))
        }
    }
}

// ── replacePipelineGraph, as restoreVersion calls it ────────────────

/// A step holding items (`StepHoldingItems`): its name and how many.
type Holding = (String, String);

/// `replacePipelineGraph(db, pipelineId, steps, routes, { entryStepId, entryRules,
/// republishVersionId })` with the steps and routes `restoreVersion` maps out of the snapshot:
/// no workspace, owner, watch, brief or module pin among the steps' fields, so those are left as
/// the rows have them, and each module step pinned afresh (`stepModuleVersion`).
fn replace_graph(
    connection: &Connection,
    now: i64,
    pipeline_id: &str,
    snapshot: &Snapshot,
    republish: &Sql,
) -> Fallible<Result<(), Vec<Holding>>> {
    let outgoing = ensure_current_version(connection, now, pipeline_id)?;

    let mut statement = connection
        .prepare("SELECT id, name, retired_version FROM pipeline_steps WHERE pipeline_id = ?1")?;
    let existing: Vec<(Sql, Sql, Sql)> = statement
        .query_map([pipeline_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);

    // `new Map(steps.map((step) => [step.id, step]))`: first position, last value.
    let mut incoming: Vec<(String, &Map<String, Value>)> = Vec::new();
    for step in &snapshot.steps {
        let id = text_field(step, "id")?;
        match incoming.iter_mut().find(|(known, _)| *known == id) {
            Some(entry) => entry.1 = step,
            None => incoming.push((id, step)),
        }
    }
    let is_incoming =
        |id: &Sql| matches!(id, Sql::Text(id) if incoming.iter().any(|(known, _)| known == id));
    let removed: Vec<Sql> = existing
        .iter()
        .filter(|(id, _, retired)| *retired == Sql::Null && !is_incoming(id))
        .map(|(id, _, _)| id.clone())
        .collect();

    if !removed.is_empty() {
        let marks = vec!["?"; removed.len()].join(", ");
        let mut statement = connection.prepare(&format!(
            "SELECT step_id, count(*), count(archived_at) FROM items WHERE step_id IN ({marks}) GROUP BY step_id"
        ))?;
        let counts: Vec<(Sql, i64)> = statement
            .query_map(rusqlite::params_from_iter(removed.iter()), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(statement);
        let holding: Vec<Holding> = counts
            .into_iter()
            .filter(|(step_id, count)| *step_id != Sql::Null && *count != 0)
            .map(|(step_id, count)| {
                let name = existing
                    .iter()
                    .find(|(id, _, _)| *id == step_id)
                    .map_or_else(|| js_text(&step_id), |(_, name, _)| js_text(name));
                (name, count.to_string())
            })
            .collect();
        if !holding.is_empty() {
            return Ok(Err(holding));
        }
    }

    let outgoing = catch_up_current_version(connection, now, pipeline_id)?.or(outgoing);

    connection.execute(
        "DELETE FROM step_routes WHERE pipeline_id = ?1",
        [pipeline_id],
    )?;

    if !removed.is_empty() {
        let marks: Vec<String> = (2..=removed.len() + 1)
            .map(|index| format!("?{index}"))
            .collect();
        let retired = outgoing
            .as_ref()
            .map_or(Sql::Integer(1), |version| version.number.clone());
        let mut values = vec![retired];
        values.extend(removed.iter().cloned());
        connection.execute(
            &format!(
                "UPDATE pipeline_steps SET retired_version = ?1 WHERE id IN ({})",
                marks.join(", ")
            ),
            rusqlite::params_from_iter(values),
        )?;
    }

    for (id, step) in &incoming {
        let kind = step.get("type").cloned().unwrap_or(Value::Null);
        let module_version = match (kind.as_str(), step.get("entryAction")) {
            (Some("module"), Some(Value::String(module))) => {
                default_module_version(connection, module)?
            }
            _ => Value::Null,
        };
        let field = |key: &str| bind(step.get(key).unwrap_or(&Value::Null));
        let json_field =
            |key: &str| Sql::Text(step.get(key).map_or_else(String::new, Value::to_string));
        let known = existing
            .iter()
            .any(|(existing, _, _)| matches!(existing, Sql::Text(existing) if existing == id));
        if known {
            connection.execute(
                "UPDATE pipeline_steps SET pipeline_id = ?2, position = ?3, name = ?4, type = ?5, agent_id = ?6, \
                 entry_action = ?7, instructions_summary = ?8, is_terminal = ?9, plan_mode = ?10, off_board = ?11, \
                 retired_version = NULL, module_version = ?12, inputs = ?13, timeout_ms = ?14, workspace_mode = ?15, \
                 results = ?16 WHERE id = ?1",
                rusqlite::params_from_iter([
                    Sql::Text(id.clone()),
                    Sql::Text(pipeline_id.to_owned()),
                    field("position"),
                    field("name"),
                    field("type"),
                    field("agentId"),
                    field("entryAction"),
                    field("instructionsSummary"),
                    field("isTerminal"),
                    field("planMode"),
                    field("offBoard"),
                    bind(&module_version),
                    json_field("inputs"),
                    field("timeoutMs"),
                    field("workspaceMode"),
                    json_field("results"),
                ]),
            )?;
        } else {
            connection.execute(
                "INSERT INTO pipeline_steps (id, pipeline_id, position, name, type, agent_id, entry_action, \
                 instructions_summary, is_terminal, plan_mode, off_board, retired_version, module_version, inputs, \
                 timeout_ms, watch_every_minutes, watch_give_up_hours, watch_never_gives_up, workspace_mode, \
                 workspace_id, owner_person_id, owner_group_id, results, brief) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, ?12, ?13, ?14, NULL, NULL, 0, ?15, \
                 NULL, NULL, NULL, ?16, NULL)",
                rusqlite::params_from_iter([
                    Sql::Text(id.clone()),
                    Sql::Text(pipeline_id.to_owned()),
                    field("position"),
                    field("name"),
                    field("type"),
                    field("agentId"),
                    field("entryAction"),
                    field("instructionsSummary"),
                    field("isTerminal"),
                    field("planMode"),
                    field("offBoard"),
                    bind(&module_version),
                    json_field("inputs"),
                    field("timeoutMs"),
                    field("workspaceMode"),
                    json_field("results"),
                ]),
            )?;
        }
    }

    for route in &snapshot.routes {
        let field = |key: &str| bind(route.get(key).unwrap_or(&Value::Null));
        connection.execute(
            "INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params_from_iter([
                Sql::Text(new_id()),
                Sql::Text(pipeline_id.to_owned()),
                field("fromStepId"),
                field("resultKey"),
                field("label"),
                field("tone"),
                field("target"),
                field("position"),
                field("traversalLimit"),
            ]),
        )?;
    }

    // `setEntryStep`, the rules pinned (`pinEntryRules`), and `updated_at` once more.
    connection.execute(
        "UPDATE pipelines SET entry_step_id = ?2, updated_at = ?3 WHERE id = ?1",
        (pipeline_id, bind(&snapshot.entry_step_id), now),
    )?;
    let rules = pin_entry_rules(connection, &snapshot.entry_rules)?;
    connection.execute(
        "UPDATE pipelines SET entry_rules = ?2 WHERE id = ?1",
        (pipeline_id, Value::Array(rules).to_string()),
    )?;
    connection.execute(
        "UPDATE pipelines SET updated_at = ?2 WHERE id = ?1",
        (pipeline_id, now),
    )?;

    // `setCurrentVersion`.
    let found: Option<Sql> = connection
        .query_row(
            "SELECT id FROM pipeline_versions WHERE id = ?1 AND pipeline_id = ?2",
            (republish, pipeline_id),
            |row| row.get(0),
        )
        .optional()?;
    let Some(found) = found else {
        return Err(broken(format!(
            "no version {} on pipeline {pipeline_id}",
            js_text(republish)
        )));
    };
    connection.execute(
        "UPDATE pipelines SET current_version_id = ?2 WHERE id = ?1",
        (pipeline_id, found),
    )?;
    Ok(Ok(()))
}

/// `defaultModuleVersion`: the module's newest approved version, else its newest, else null.
fn default_module_version(connection: &Connection, module_id: &str) -> Fallible<Value> {
    let mut statement = connection.prepare(
        "SELECT number, approved_at FROM module_versions WHERE module_id = ?1 ORDER BY number ASC",
    )?;
    let rows: Vec<(Sql, Sql)> = statement
        .query_map([module_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let chosen = rows
        .iter()
        .rev()
        .find(|(_, approved)| *approved != Sql::Null)
        .or_else(|| rows.last());
    Ok(chosen.map_or(Value::Null, |(number, _)| raw(number)))
}

/// `pinEntryRules`: each module rule that names no version pinned to `defaultModuleVersion`.
fn pin_entry_rules(connection: &Connection, rules: &[Value]) -> Fallible<Vec<Value>> {
    let mut pinned = Vec::with_capacity(rules.len());
    for rule in rules {
        let mut rule = rule.clone();
        if let Value::Object(fields) = &mut rule {
            let module = match fields.get("module") {
                Some(Value::String(module)) => Some(module.clone()),
                _ => None,
            };
            if let Some(module) = module
                && fields.get("kind").and_then(Value::as_str) == Some(MODULE_ENTRY_RULE_KIND)
                && !fields.contains_key("moduleVersion")
            {
                let version = default_module_version(connection, &module)?;
                if version != Value::Null {
                    fields.insert("moduleVersion".to_owned(), version);
                }
            }
        }
        pinned.push(rule);
    }
    Ok(pinned)
}

// ── Versions ───────────────────────────────────────────────────────

/// `PipelineVersionRow`, as far as this needs it.
struct Version {
    id: Sql,
    number: Sql,
}

/// `ensureCurrentVersion`: the version the pipeline is on, filing a v1 of its live graph (and
/// binding the items on it that are bound to none) where it has never had one.
fn ensure_current_version(
    connection: &Connection,
    now: i64,
    pipeline_id: &str,
) -> Fallible<Option<Version>> {
    let current: Option<Sql> = connection
        .query_row(
            "SELECT current_version_id FROM pipelines WHERE id = ?1",
            [pipeline_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(current) = current else {
        return Ok(None);
    };
    if current != Sql::Null
        && let Some(version) = version_row(connection, &current)?
    {
        return Ok(Some(version));
    }
    let version = create_pipeline_version(connection, now, pipeline_id)?;
    connection.execute(
        "UPDATE items SET pipeline_version_id = ?1 WHERE pipeline_id = ?2 AND pipeline_version_id IS NULL",
        (&version.id, pipeline_id),
    )?;
    Ok(Some(version))
}

fn version_row(connection: &Connection, id: &Sql) -> Fallible<Option<Version>> {
    connection
        .query_row(
            "SELECT id, number FROM pipeline_versions WHERE id = ?1",
            [id],
            |row| {
                Ok(Version {
                    id: row.get(0)?,
                    number: row.get(1)?,
                })
            },
        )
        .optional()
}

/// `catchUpCurrentVersion`: where the live graph says something the current version's document
/// does not, the live graph filed as a version of its own and the items bound to the outgoing one
/// bound to it.
fn catch_up_current_version(
    connection: &Connection,
    now: i64,
    pipeline_id: &str,
) -> Fallible<Option<Version>> {
    let Some(current) = ensure_current_version(connection, now, pipeline_id)? else {
        return Ok(None);
    };
    let Some(stored) = stored_snapshot(connection, &current.id)? else {
        return Ok(Some(current));
    };
    let live = live_snapshot(connection, pipeline_id)?;
    if same_graph(&stored, &live) {
        return Ok(Some(current));
    }
    let caught_up = create_pipeline_version(connection, now, pipeline_id)?;
    connection.execute(
        "UPDATE items SET pipeline_version_id = ?1, updated_at = ?2 WHERE pipeline_id = ?3 AND pipeline_version_id = ?4",
        (&caught_up.id, now, pipeline_id, &current.id),
    )?;
    Ok(Some(caught_up))
}

/// `createPipelineVersion(db, pipelineId, null, null)`: the live graph frozen as the next number,
/// and the pipeline pointed at it.
fn create_pipeline_version(
    connection: &Connection,
    now: i64,
    pipeline_id: &str,
) -> Fallible<Version> {
    let snapshot = live_snapshot(connection, pipeline_id)?;
    let highest: Option<Sql> = connection
        .query_row(
            "SELECT number FROM pipeline_versions WHERE pipeline_id = ?1 ORDER BY number DESC LIMIT 1",
            [pipeline_id],
            |row| row.get(0),
        )
        .optional()?;
    let number = match highest {
        None | Some(Sql::Null) => Sql::Integer(1),
        Some(Sql::Integer(highest)) => Sql::Integer(highest + 1),
        Some(other) => bind(&js::number(js::sql_to_number((&other).into()) + 1.0)),
    };
    let id = new_id();
    connection.execute(
        "INSERT INTO pipeline_versions (id, pipeline_id, number, steps, routes, entry_step_id, entry_rules, created_at, created_by, release_notes) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL)",
        rusqlite::params_from_iter([
            Sql::Text(id.clone()),
            Sql::Text(pipeline_id.to_owned()),
            number.clone(),
            Sql::Text(Value::Array(snapshot.steps.into_iter().map(Value::Object).collect()).to_string()),
            Sql::Text(Value::Array(snapshot.routes.into_iter().map(Value::Object).collect()).to_string()),
            bind(&snapshot.entry_step_id),
            Sql::Text(Value::Array(snapshot.entry_rules).to_string()),
            Sql::Integer(now),
        ]),
    )?;
    connection.execute(
        "UPDATE pipelines SET current_version_id = ?2 WHERE id = ?1",
        (pipeline_id, &id),
    )?;
    Ok(Version {
        id: Sql::Text(id),
        number,
    })
}

/// `sameGraph`: one entry step, and one graph as a diff reads it (`diffableGraph`).
fn same_graph(a: &Snapshot, b: &Snapshot) -> bool {
    // Compared as `JSON.stringify` writes them, key order included.
    let (left, right) = (diffable(a).to_string(), diffable(b).to_string());
    a.entry_step_id == b.entry_step_id && left == right
}

/// `diffableGraph`: the steps and routes less what is a fact about this machine.
fn diffable(snapshot: &Snapshot) -> Value {
    let pick = |from: &Map<String, Value>, keys: &[&str]| -> Value {
        Value::Object(
            keys.iter()
                .map(|key| {
                    (
                        (*key).to_owned(),
                        from.get(*key).cloned().unwrap_or(Value::Null),
                    )
                })
                .collect(),
        )
    };
    let steps: Vec<Value> = snapshot
        .steps
        .iter()
        .map(|step| {
            let mut out = match pick(
                step,
                &[
                    "id",
                    "position",
                    "name",
                    "type",
                    "agentId",
                    "entryAction",
                    "instructionsSummary",
                    "isTerminal",
                    "planMode",
                    "offBoard",
                    "watch",
                    "moduleVersion",
                    "brief",
                ],
            ) {
                Value::Object(out) => out,
                _ => Map::new(),
            };
            let results: Vec<Value> = step
                .get("results")
                .and_then(Value::as_array)
                .map(|results| {
                    results
                        .iter()
                        .map(|result| match result {
                            Value::Object(result) => {
                                pick(result, &["key", "label", "tone", "requiresComment"])
                            }
                            other => other.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.insert("results".to_owned(), Value::Array(results));
            Value::Object(out)
        })
        .collect();
    let routes: Vec<Value> = snapshot
        .routes
        .iter()
        .map(|route| {
            pick(
                route,
                &[
                    "fromStepId",
                    "resultKey",
                    "label",
                    "target",
                    "tone",
                    "position",
                    "traversalLimit",
                ],
            )
        })
        .collect();
    json!({ "entryRules": snapshot.entry_rules, "steps": steps, "routes": routes })
}

// ── PipelineGraphSnapshotSchema ─────────────────────────────────────

/// A graph document, as `PipelineGraphSnapshotSchema` parses one: each step and route in the
/// schema's own key order with its defaults filled in, every other key dropped.
struct Snapshot {
    steps: Vec<Map<String, Value>>,
    routes: Vec<Map<String, Value>>,
    entry_step_id: Value,
    entry_rules: Vec<Value>,
}

/// `versionSnapshot` / `snapshotOf`: the document a version row holds, or nothing where its JSON
/// is not one this build reads. A column that is not JSON at all fails the read, as drizzle's
/// `JSON.parse` throws.
fn stored_snapshot(connection: &Connection, version_id: &Sql) -> Fallible<Option<Snapshot>> {
    let row: Option<(Sql, Sql, Sql, Sql)> = connection
        .query_row(
            "SELECT steps, routes, entry_step_id, entry_rules FROM pipeline_versions WHERE id = ?1",
            [version_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((steps, routes, entry_step_id, entry_rules)) = row else {
        return Ok(None);
    };
    let steps = json_column(&steps)?;
    let routes = json_column(&routes)?;
    let entry_rules = json_column(&entry_rules)?;
    Ok(snapshot(
        &steps,
        &routes,
        Some(&raw(&entry_step_id)),
        Some(&entry_rules),
    ))
}

/// `liveSnapshot`: the graph as it stands, parsed (a parse that fails throws).
fn live_snapshot(connection: &Connection, pipeline_id: &str) -> Fallible<Snapshot> {
    let mut statement = connection.prepare(
        "SELECT id, pipeline_id, position, name, type, agent_id, entry_action, instructions_summary, is_terminal, \
         plan_mode, workspace_mode, workspace_id, off_board, owner_person_id, owner_group_id, inputs, timeout_ms, \
         watch_every_minutes, watch_give_up_hours, watch_never_gives_up, results, module_version, brief \
         FROM pipeline_steps WHERE (pipeline_id = ?1 AND retired_version IS NULL) ORDER BY position ASC",
    )?;
    let rows: Vec<Vec<Sql>> = statement
        .query_map([pipeline_id], |row| {
            (0..23).map(|index| row.get(index)).collect()
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    let mut steps = Vec::with_capacity(rows.len());
    for row in &rows {
        steps.push(Value::Object(to_step(row)?));
    }

    let mut statement = connection.prepare(
        "SELECT id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit \
         FROM step_routes WHERE pipeline_id = ?1 ORDER BY position ASC",
    )?;
    let routes: Vec<Value> = statement
        .query_map([pipeline_id], |row| {
            let mut route = Map::new();
            for (index, key) in [
                "id",
                "pipelineId",
                "fromStepId",
                "resultKey",
                "label",
                "tone",
                "target",
                "position",
                "traversalLimit",
            ]
            .iter()
            .enumerate()
            {
                let value: Sql = row.get(index)?;
                route.insert((*key).to_owned(), raw(&value));
            }
            Ok(Value::Object(route))
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);

    let pipeline: Option<(Sql, Sql)> = connection
        .query_row(
            "SELECT entry_step_id, entry_rules FROM pipelines WHERE id = ?1",
            [pipeline_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (entry_step_id, entry_rules) = match pipeline {
        Some((entry_step_id, entry_rules)) => {
            // `EntryRulesSchema.safeParse(row.entryRules).data ?? []`.
            let rules = entry_rules_of(Some(&json_column(&entry_rules)?)).unwrap_or_default();
            (raw(&entry_step_id), Value::Array(rules))
        }
        None => (Value::Null, json!([])),
    };
    snapshot(
        &Value::Array(steps),
        &Value::Array(routes),
        Some(&entry_step_id),
        Some(&entry_rules),
    )
    .ok_or_else(|| broken("the live graph fails PipelineGraphSnapshotSchema"))
}

/// `toStep`: a `pipeline_steps` row as `PipelineStep`, the columns the TypeScript parses parsed.
fn to_step(row: &[Sql]) -> Fallible<Map<String, Value>> {
    let column = |index: usize| row.get(index).cloned().unwrap_or(Sql::Null);
    let flag = |index: usize| Value::Bool(js::drizzle_bool((&column(index)).into()));
    let workspace_mode = match column(10) {
        Sql::Text(mode) if mode == "isolated" || mode == "read" => Value::String(mode),
        _ => Value::String("isolated".to_owned()),
    };
    let inputs = inputs_of(Some(&json_column(&column(15))?)).unwrap_or_else(|| json!({}));
    let watch = match (column(17), column(18)) {
        (Sql::Null, _) | (_, Sql::Null) => Value::Null,
        (every, give_up) => {
            let mut watch = Map::new();
            watch.insert("everyMinutes".to_owned(), raw(&every));
            watch.insert("giveUpAfterHours".to_owned(), raw(&give_up));
            if js::drizzle_bool((&column(19)).into()) {
                watch.insert("neverGivesUp".to_owned(), Value::Bool(true));
            }
            Value::Object(watch)
        }
    };
    let results = match json_column(&column(20))? {
        Value::Array(results) => results
            .iter()
            .map(step_result)
            .collect::<Option<Vec<Value>>>()
            .map_or_else(|| json!([]), Value::Array),
        _ => json!([]),
    };
    // `storedBrief`: none for an empty or unreadable list.
    let brief = match brief_of(&json_column(&column(22))?) {
        Some(Value::Array(parts)) if !parts.is_empty() => Value::Array(parts),
        _ => Value::Null,
    };
    let mut step = Map::new();
    for (key, value) in [
        ("id", raw(&column(0))),
        ("pipelineId", raw(&column(1))),
        ("position", raw(&column(2))),
        ("name", raw(&column(3))),
        ("type", raw(&column(4))),
        ("agentId", raw(&column(5))),
        ("entryAction", raw(&column(6))),
        ("instructionsSummary", raw(&column(7))),
        ("isTerminal", flag(8)),
        ("planMode", flag(9)),
        ("workspaceMode", workspace_mode),
        ("workspaceId", raw(&column(11))),
        ("offBoard", flag(12)),
        ("ownerPersonId", raw(&column(13))),
        ("ownerGroupId", raw(&column(14))),
        ("inputs", inputs),
        ("timeoutMs", raw(&column(16))),
        ("watch", watch),
        ("results", results),
        ("moduleVersion", raw(&column(21))),
        ("brief", brief),
    ] {
        step.insert(key.to_owned(), value);
    }
    Ok(step)
}

/// `PipelineGraphSnapshotSchema.safeParse({ steps, routes, entryStepId, entryRules })`.
fn snapshot(
    steps: &Value,
    routes: &Value,
    entry_step_id: Option<&Value>,
    entry_rules: Option<&Value>,
) -> Option<Snapshot> {
    let steps = steps
        .as_array()?
        .iter()
        .map(snapshot_step)
        .collect::<Option<Vec<_>>>()?;
    let routes = routes
        .as_array()?
        .iter()
        .map(snapshot_route)
        .collect::<Option<Vec<_>>>()?;
    let entry_step_id = defaulted(entry_step_id, Value::Null, nullable_string)?;
    let entry_rules = match entry_rules {
        None => Vec::new(),
        some => entry_rules_of(some)?,
    };
    Some(Snapshot {
        steps,
        routes,
        entry_step_id,
        entry_rules,
    })
}

/// `PipelineStepViewSchema.extend({ offBoard, ownerPersonId, ownerGroupId })`.
fn snapshot_step(value: &Value) -> Option<Map<String, Value>> {
    let step = value.as_object()?;
    let get = |key: &str| step.get(key);
    let mut out = Map::new();
    let mut put = |key: &str, value: Value| {
        out.insert(key.to_owned(), value);
    };
    put("id", string(get("id"))?);
    put("pipelineId", string(get("pipelineId"))?);
    put("position", number(get("position"))?);
    put("name", string(get("name"))?);
    put(
        "type",
        one_of(get("type"), &["agent", "user", "builtin", "module"])?,
    );
    put(
        "agentId",
        defaulted(get("agentId"), Value::Null, nullable_string)?,
    );
    put("entryAction", nullable_string(get("entryAction"))?);
    put(
        "instructionsSummary",
        nullable_string(get("instructionsSummary"))?,
    );
    put("isTerminal", boolean(get("isTerminal"))?);
    put("planMode", boolean(get("planMode"))?);
    put(
        "workspaceMode",
        defaulted(get("workspaceMode"), json!("isolated"), |value| {
            one_of(value, &["isolated", "read"])
        })?,
    );
    put(
        "workspaceId",
        defaulted(get("workspaceId"), Value::Null, nullable_string)?,
    );
    put("inputs", defaulted(get("inputs"), json!({}), inputs_of)?);
    put(
        "timeoutMs",
        defaulted(get("timeoutMs"), Value::Null, |value| {
            nullable(value, positive_integer)
        })?,
    );
    put(
        "watch",
        defaulted(get("watch"), Value::Null, |value| nullable(value, watch_of))?,
    );
    put(
        "results",
        defaulted(get("results"), json!([]), |value| {
            value?
                .as_array()?
                .iter()
                .map(step_result)
                .collect::<Option<Vec<_>>>()
                .map(Value::Array)
        })?,
    );
    put(
        "moduleVersion",
        defaulted(get("moduleVersion"), Value::Null, |value| {
            nullable(value, positive_integer)
        })?,
    );
    put(
        "brief",
        defaulted(get("brief"), Value::Null, |value| match value {
            Some(Value::Null) => Some(Value::Null),
            Some(other) => brief_of(other),
            None => None,
        })?,
    );
    put(
        "offBoard",
        defaulted(get("offBoard"), json!(false), boolean)?,
    );
    put(
        "ownerPersonId",
        defaulted(get("ownerPersonId"), Value::Null, nullable_string)?,
    );
    put(
        "ownerGroupId",
        defaulted(get("ownerGroupId"), Value::Null, nullable_string)?,
    );
    Some(out)
}

/// `StepRouteViewSchema`.
fn snapshot_route(value: &Value) -> Option<Map<String, Value>> {
    let route = value.as_object()?;
    let get = |key: &str| route.get(key);
    let mut out = Map::new();
    for key in ["id", "pipelineId", "fromStepId", "resultKey", "label"] {
        out.insert(key.to_owned(), string(get(key))?);
    }
    out.insert(
        "tone".to_owned(),
        one_of(get("tone"), &["success", "warning", "info", "danger"])?,
    );
    out.insert("target".to_owned(), string(get("target"))?);
    out.insert("position".to_owned(), number(get("position"))?);
    out.insert(
        "traversalLimit".to_owned(),
        defaulted(get("traversalLimit"), Value::Null, |value| {
            nullable(value, |value| {
                let limit = integer(value)?;
                (limit.as_f64()? >= 1.0).then_some(limit)
            })
        })?,
    );
    Some(out)
}

/// `StepResultSchema`.
fn step_result(value: &Value) -> Option<Value> {
    let result = value.as_object()?;
    let mut out = Map::new();
    out.insert("key".to_owned(), filled_string(result.get("key"))?);
    out.insert("label".to_owned(), filled_string(result.get("label"))?);
    out.insert(
        "tone".to_owned(),
        defaulted(result.get("tone"), json!("info"), |value| {
            one_of(value, &["success", "warning", "info", "danger"])
        })?,
    );
    out.insert(
        "requiresComment".to_owned(),
        defaulted(result.get("requiresComment"), json!(false), boolean)?,
    );
    Some(Value::Object(out))
}

/// `StepWatchSchema`.
fn watch_of(value: Option<&Value>) -> Option<Value> {
    let watch = value?.as_object()?;
    let mut out = Map::new();
    out.insert(
        "everyMinutes".to_owned(),
        number(watch.get("everyMinutes"))?,
    );
    out.insert(
        "giveUpAfterHours".to_owned(),
        defaulted(
            watch.get("giveUpAfterHours"),
            json!(DEFAULT_WATCH_GIVE_UP_HOURS),
            number,
        )?,
    );
    if let Some(never) = watch.get("neverGivesUp") {
        out.insert("neverGivesUp".to_owned(), boolean(Some(never))?);
    }
    Some(Value::Object(out))
}

/// `StepBriefSchema`: a list of parts, each one of three shapes by `show`.
fn brief_of(value: &Value) -> Option<Value> {
    value
        .as_array()?
        .iter()
        .map(|part| {
            let part = part.as_object()?;
            let mut out = Map::new();
            let show = part.get("show")?.as_str()?;
            out.insert("show".to_owned(), json!(show));
            match show {
                "output" => {
                    out.insert("step".to_owned(), filled_string(part.get("step"))?);
                }
                "comment" => {
                    for key in ["kind", "role"] {
                        if let Some(value) = part.get(key) {
                            out.insert(key.to_owned(), filled_string(Some(value))?);
                        }
                    }
                }
                "field" => {
                    out.insert("field".to_owned(), filled_string(part.get("field"))?);
                }
                _ => return None,
            }
            Some(Value::Object(out))
        })
        .collect::<Option<Vec<_>>>()
        .map(Value::Array)
}

/// `EntryRulesSchema`.
fn entry_rules_of(value: Option<&Value>) -> Option<Vec<Value>> {
    value?
        .as_array()?
        .iter()
        .map(|rule| {
            let rule = rule.as_object()?;
            let mut out = Map::new();
            out.insert("kind".to_owned(), filled_string(rule.get("kind"))?);
            for key in ["field", "module"] {
                if let Some(value) = rule.get(key) {
                    out.insert(key.to_owned(), filled_string(Some(value))?);
                }
            }
            for key in ["moduleVersion", "timeoutMs"] {
                if let Some(value) = rule.get(key) {
                    out.insert(key.to_owned(), positive_integer(Some(value))?);
                }
            }
            if let Some(types) = rule.get("types") {
                let types = types.as_array()?;
                if types.is_empty() {
                    return None;
                }
                let types = types
                    .iter()
                    .map(|kind| filled_string(Some(kind)))
                    .collect::<Option<Vec<_>>>()?;
                out.insert("types".to_owned(), Value::Array(types));
            }
            if let Some(message) = rule.get("message") {
                out.insert("message".to_owned(), filled_string(Some(message))?);
            }
            Some(Value::Object(out))
        })
        .collect()
}

/// `StepInputsSchema`: a record of strings, numbers and booleans.
fn inputs_of(value: Option<&Value>) -> Option<Value> {
    let inputs = value?.as_object()?;
    inputs
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::String(_) | Value::Bool(_) => value.clone(),
                Value::Number(_) => number(Some(value))?,
                _ => return None,
            };
            Some((key.clone(), value))
        })
        .collect::<Option<Map<String, Value>>>()
        .map(Value::Object)
}

// ── zod's primitives ───────────────────────────────────────────────

/// `.default(fallback)`: the fallback for an absent key, `check` for anything else.
fn defaulted(
    value: Option<&Value>,
    fallback: Value,
    check: impl FnOnce(Option<&Value>) -> Option<Value>,
) -> Option<Value> {
    match value {
        None => Some(fallback),
        some => check(some),
    }
}

/// `.nullable()`.
fn nullable(
    value: Option<&Value>,
    check: impl FnOnce(Option<&Value>) -> Option<Value>,
) -> Option<Value> {
    match value {
        Some(Value::Null) => Some(Value::Null),
        other => check(other),
    }
}

fn string(value: Option<&Value>) -> Option<Value> {
    value.filter(|value| value.is_string()).cloned()
}

/// `z.string().min(1)`.
fn filled_string(value: Option<&Value>) -> Option<Value> {
    value
        .filter(|value| value.as_str().is_some_and(|text| !text.is_empty()))
        .cloned()
}

fn nullable_string(value: Option<&Value>) -> Option<Value> {
    nullable(value, string)
}

fn boolean(value: Option<&Value>) -> Option<Value> {
    value.filter(|value| value.is_boolean()).cloned()
}

/// `z.enum(options)`.
fn one_of(value: Option<&Value>, options: &[&str]) -> Option<Value> {
    value
        .filter(|value| value.as_str().is_some_and(|text| options.contains(&text)))
        .cloned()
}

/// `z.number()`, written as JavaScript holds it.
fn number(value: Option<&Value>) -> Option<Value> {
    let number = value?.as_f64().filter(|number| number.is_finite())?;
    Some(js::number(number))
}

/// `z.number().int()`: a safe integer.
fn integer(value: Option<&Value>) -> Option<Value> {
    let number = number(value)?;
    let it = number.as_f64()?;
    (it.fract() == 0.0 && it.abs() <= MAX_SAFE).then_some(number)
}

/// `z.number().int().positive()`.
fn positive_integer(value: Option<&Value>) -> Option<Value> {
    let number = integer(value)?;
    (number.as_f64()? > 0.0).then_some(number)
}

// ── Columns and values ─────────────────────────────────────────────

/// A column as better-sqlite3 hands it to JavaScript.
fn raw(value: &Sql) -> Value {
    match value {
        Sql::Null => Value::Null,
        Sql::Integer(integer) => json!(integer),
        Sql::Real(real) => js::number(*real),
        Sql::Text(text) => Value::String(text.clone()),
        Sql::Blob(bytes) => json!({ "type": "Buffer", "data": bytes }),
    }
}

/// A value as drizzle binds it: a boolean as 0 or 1, anything else as itself.
fn bind(value: &Value) -> Sql {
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

/// `${value}` for a column value.
fn js_text(value: &Sql) -> String {
    match raw(value) {
        Value::String(text) => text,
        other => other.to_string(),
    }
}

/// A string field the schema has already checked.
fn text_field(fields: &Map<String, Value>, key: &str) -> Fallible<String> {
    fields
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| broken(format!("a step without its {key}")))
}

/// A JSON column as drizzle reads it: NULL stays null, anything else is `JSON.parse`d, keys in
/// the order JavaScript gives an object's own keys.
fn json_column(value: &Sql) -> Fallible<Value> {
    let text = match value {
        Sql::Null => return Ok(Value::Null),
        Sql::Text(text) => text.clone(),
        Sql::Integer(number) => number.to_string(),
        Sql::Real(number) => js::number(*number).to_string(),
        Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    };
    serde_json::from_str(&text)
        .map(js_key_order)
        .map_err(|error| broken(format!("JSON.parse: {error}")))
}

/// An object's keys as JavaScript orders them: integer-like keys first, ascending, then the rest
/// in the order they were written.
fn js_key_order(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(js_key_order).collect()),
        Value::Object(fields) => {
            let mut indices: Vec<(u32, String, Value)> = Vec::new();
            let mut rest = Map::new();
            for (key, value) in fields {
                match array_index(&key) {
                    Some(index) => indices.push((index, key, js_key_order(value))),
                    None => {
                        rest.insert(key, js_key_order(value));
                    }
                }
            }
            indices.sort_by_key(|(index, _, _)| *index);
            let mut out: Map<String, Value> = indices
                .into_iter()
                .map(|(_, key, value)| (key, value))
                .collect();
            out.extend(rest);
            Value::Object(out)
        }
        other => other,
    }
}

/// A key JavaScript treats as an array index: `0`, or digits without a leading zero, below 2³²−1.
fn array_index(key: &str) -> Option<u32> {
    if key.is_empty()
        || !key.bytes().all(|byte| byte.is_ascii_digit())
        || (key.len() > 1 && key.starts_with('0'))
    {
        return None;
    }
    key.parse::<u32>().ok().filter(|index| *index != u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_keys_as_javascript_does() {
        let parsed = js_key_order(
            serde_json::from_str(r#"{"b":1,"10":2,"2":3,"02":4,"a":5}"#).unwrap_or_default(),
        );
        let keys: Vec<&str> = parsed
            .as_object()
            .map(|fields| fields.keys().map(String::as_str).collect())
            .unwrap_or_default();
        assert_eq!(keys, ["2", "10", "b", "02", "a"]);
    }

    #[test]
    fn fills_a_steps_defaults_in_the_schemas_order() {
        let step = snapshot_step(&json!({
            "planMode": false, "isTerminal": true, "instructionsSummary": null, "entryAction": null,
            "type": "user", "name": "Review", "position": 2.0, "pipelineId": "p", "id": "s", "extra": 1,
            "results": [{ "label": "Yes", "key": "yes" }],
        }));
        assert_eq!(
            step.map(|step| Value::Object(step).to_string()),
            Some(
                r#"{"id":"s","pipelineId":"p","position":2,"name":"Review","type":"user","agentId":null,"entryAction":null,"instructionsSummary":null,"isTerminal":true,"planMode":false,"workspaceMode":"isolated","workspaceId":null,"inputs":{},"timeoutMs":null,"watch":null,"results":[{"key":"yes","label":"Yes","tone":"info","requiresComment":false}],"moduleVersion":null,"brief":null,"offBoard":false,"ownerPersonId":null,"ownerGroupId":null}"#
                    .to_owned()
            )
        );
        assert!(snapshot_step(&json!({ "id": "s" })).is_none());
    }
}
