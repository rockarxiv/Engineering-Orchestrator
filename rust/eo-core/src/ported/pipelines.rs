//! The pure reads of one route group, answered in Rust from the backend's database
//! (`src/ported/PORTING.md`). The candidates: Pipelines and modules: `pipelines:list`, `pipelineSteps:list`, `pipeline:versions`, `modules:list`, `modules:readiness`, `moduleVersions:list`, `moduleVersions:get`, `moduleTests:list`, `moduleSecrets:list`, `environmentVariables:list`.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]; a candidate that
//! turns out to write, or to need what only the backend holds, stays with the backend.
//!
//! Ported, from `ipc/domainQueries.ts` (`listPipelineViews`), `ipc/moduleCommands.ts`
//! (`listModuleVersionsCommand`, `getModuleVersionCommand`) and `ipc/moduleTestCommands.ts`
//! (`listModuleTestsCommand`), over `db/repos/pipelineStepsRepo.ts`, `modulesRepo.ts`,
//! `moduleVersionsRepo.ts` and `moduleTestsRepo.ts`:
//!
//! - `pipelines:list`: `pipelines`, `pipeline_steps`, `projects`, `items` and the
//!   `pipelines.sharedUntilSplit` setting.
//! - `moduleVersions:list`, `moduleVersions:get`: `modules`, `module_versions`, `module_tests`,
//!   and `pipeline_steps` with `pipelines` for the pins (`livePins`).
//! - `moduleTests:list`: `modules` and `module_tests`.
//! - `pipelineSteps:list` (`listPipelineStepViews`, recorded on its own in
//!   `ported-pipelines-steps.json`, [`STEPS_CHANNELS`]), every field of each column head: the
//!   board's steps (`listStepsForPipeline` less the off-board ones, through `toStep` and
//!   `toStepView`) and who runs each agent step (`stepAgentOf`, `stepAgentProblem` against the
//!   pipeline's own project); the routes; where work enters, its rules as `EntryRulesSchema`
//!   reads them, the refusal's sentence (`entryRuleWords`, `entryRefusalSentence`) and each rule's
//!   line (`shownEntryRule`, with `versionLabel` and `describeDuration`), a module rule by its
//!   module's name and a pack's kind in its own words (`super::registry::entry_rule_kind`); the
//!   kind the steps inherit (`projectWorkspaceKind`) and the project's workspaces through
//!   `workspaceView`, whose `problem` stats the disk (`super::workspaces`); what each head says is
//!   checked (`stepVerifications`: `stepWorkspaceKind`, `super::registry::verification_of_kind`)
//!   and who a person's step waits on (a group always, a person only outside solo mode); the
//!   hand-off targets (`listRoutableStepsElsewhere`, by pipeline); what each step holds
//!   (`stepOccupancy`: items archived ones and all, the active runs, `listIncomingHandOffs`); the
//!   current version with its author's name (`versionAuthorName`: a person, a module update, a
//!   template update); what is finishing on older versions (`itemsOnOlderVersions`); the ghosts
//!   (`listRetiredStepsForPipeline` against the live items); `webhook.entry`, the pipeline's live
//!   jobs read through `JobTriggerSchema` and `JobTemplateSchema` (`super::jobs`) and
//!   `webhook.unattended`; and `outsideReach` (`outsideReachByStep`): a step whose agent can reach
//!   a deliverable server whose setup — the pack's (`super::registry::pack_connector`), else the
//!   row's own as `ConnectorSetupSchema` reads it — says it has side effects
//!   (`sideEffectingServersByStep`), a builtin that sends (`builtinHasSideEffects`), and a module
//!   whose manifest sends or creates. The rows `registryForProject` reads are read as it reads
//!   them (`super::knowledge`), so a row it would throw on fails here too. The answer is held to
//!   the response schema; a stored value it refuses (a position stored as text, a tone or a type
//!   it has no word for, a time limit or a version that is not a positive whole number) is
//!   answered in the deterministic words an unpackaged backend gives that failure, and a throw
//!   in a packaged one's. Nothing is handed back: every part of the answer is the database, the
//!   disk, or the folds the shell holds.
//!
//! Left with the backend:
//!
//! - `modules:readiness` searches `PATH` on this device (`searchDirectories`, the file system)
//!   and resolves secrets and variables from the scope directories under userData
//!   (`moduleReadiness`, `readOrganisationSecretEntry`), and names the device.
//! - `moduleSecrets:list` and `environmentVariables:list` list the scope directories under
//!   userData (`listSecretNames` decrypts each value to decide whether it is "set",
//!   `listVariables` reads each value from its file): the file system and the keychain, not the
//!   database.
//! - `modules:list` is a pure read, but its answer carries `portabilityWarnings` and
//!   `moduleMachineSpecificWarnings` read off each module's code, manifest and cases, and a
//!   SHA-256 fingerprint for `testsStale`. Their Rust ports (`rust/core-portability-rs`,
//!   `rust/core-machinespecific-rs`, regular-expression driven) are crates the shell does not
//!   depend on yet, and nor is a SHA-256; it waits for those dependencies.
//! - `pipeline:versions` is a pure read too, but its answer is `diffVersions` over each
//!   version's document, parsed through the step and route view schemas, with every line of
//!   the diff worded by `entryRuleWords`, `watchLine`, `briefWords` and `describeDuration`.
//!   Its port is `rust/core-pipelineversions-rs`, which the shell does not depend on yet (and
//!   which asks for a newer Rust than the shell's); it waits for that dependency.
//!
//! Every JSON column drizzle selects is `JSON.parse`d as the row is read, so a row whose JSON
//! does not parse fails the read here as it throws there; and every answer is held to the
//! contract's response schema, so a stored value the schema refuses fails the answer rather
//! than reaching the caller.

use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Number, Value, json};

use super::store::Store;
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 4] = [
    "pipelines:list",
    "moduleVersions:list",
    "moduleVersions:get",
    "moduleTests:list",
];

/// `SHARED_UNTIL_SPLIT_SETTING` (`pipelineStepsRepo.ts`).
const SHARED_UNTIL_SPLIT_KEY: &str = "pipelines.sharedUntilSplit";
/// `SUGGESTIONS_PIPELINE_NAME` (`packages/core/src/suggestions.ts`).
const SUGGESTIONS_PIPELINE_NAME: &str = "Pipeline changes";
/// `MODULE_ENTRY_RULE_KIND` (`packages/core/src/entryRules.ts`).
const MODULE_ENTRY_RULE_KIND: &str = "module";
const NO_MODULE: &str = "That module no longer exists.";
/// `Number.MAX_SAFE_INTEGER`, zod's bounds on `.int()`.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// The JSON columns of `pipelines` drizzle parses on every `select()`.
pub(crate) const PIPELINE_JSON: [&str; 8] = [
    "preview_item",
    "trial_plan",
    "trial_step_sources",
    "trial_design",
    "trial_actions",
    "entry_rules",
    "template_step_ids",
    "template_applied",
];

/// The column heads, which the folds and the disk checks unblocked, recorded on their own
/// (`ported-pipelines-steps.json`).
pub const STEPS_CHANNELS: [&str; 1] = ["pipelineSteps:list"];

pub fn register(router: Router, store: Arc<Store>) -> Router {
    let steps = Arc::clone(&store);
    let pipelines = Arc::clone(&store);
    let versions = Arc::clone(&store);
    let version = Arc::clone(&store);
    let tests = store;
    router
        .with("pipelines:list", move |request: Request| -> Answer {
            super::answer(&request, check_pipelines_list, |payload| {
                read(&pipelines, |connection| {
                    list_pipelines(connection, &payload)
                })
            })
        })
        .with("moduleVersions:list", move |request: Request| -> Answer {
            super::answer(&request, check_module_id, |module_id| {
                read(&versions, |connection| {
                    list_module_versions(connection, &module_id)
                })
            })
        })
        .with("moduleVersions:get", move |request: Request| -> Answer {
            super::answer(&request, check_module_version, |(module_id, number)| {
                read(&version, |connection| {
                    get_module_version(connection, &module_id, number)
                })
            })
        })
        .with("pipelineSteps:list", move |request: Request| -> Answer {
            step_views::answer(&steps, &request)
        })
        .with("moduleTests:list", move |request: Request| -> Answer {
            super::answer(&request, check_module_id, |module_id| {
                read(&tests, |connection| {
                    list_module_tests(connection, &module_id)
                })
            })
        })
}

/// One read on the store's connection, its own failures and SQLite's alike.
fn read(
    store: &Store,
    read: impl FnOnce(&Connection) -> Result<Value, String>,
) -> Result<Value, String> {
    store
        .read(|connection| Ok(read(connection)))
        .and_then(|it| it)
}

fn sql<T>(result: rusqlite::Result<T>) -> Result<T, String> {
    result.map_err(|error| error.to_string())
}

// ── The contract's requests ─────────────────────────────────────────

/// `pipelines:list`'s payload.
struct PipelinesList {
    /// `input.projectId ?? undefined`: a null project is no project at all.
    project_id: Option<String>,
    include_archived: bool,
}

/// `z.object(…)` itself: anything but an object is refused whole.
fn object(payload: Option<&Value>) -> Result<&Map<String, Value>, Vec<String>> {
    match payload {
        Some(Value::Object(map)) => Ok(map),
        _ => Err(vec![expected("object", payload)]),
    }
}

fn expected(kind: &str, value: Option<&Value>) -> String {
    format!(
        "Invalid input: expected {kind}, received {}",
        super::received(value)
    )
}

/// `z.object({ projectId: z.string().nullable().optional(), includeArchived: z.boolean().optional() })`.
fn check_pipelines_list(payload: Option<&Value>) -> Result<PipelinesList, Vec<String>> {
    let map = object(payload)?;
    let mut issues = Vec::new();
    let project_id = match map.get("projectId") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let include_archived = match map.get("includeArchived") {
        None => false,
        Some(Value::Bool(flag)) => *flag,
        other => {
            issues.push(expected("boolean", other));
            false
        }
    };
    if issues.is_empty() {
        Ok(PipelinesList {
            project_id,
            include_archived,
        })
    } else {
        Err(issues)
    }
}

/// A required `z.string()` field.
fn string_field(map: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> String {
    match map.get(key) {
        Some(Value::String(text)) => text.clone(),
        other => {
            issues.push(expected("string", other));
            String::new()
        }
    }
}

/// `z.object({ moduleId: z.string() })`.
fn check_module_id(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let map = object(payload)?;
    let mut issues = Vec::new();
    let module_id = string_field(map, "moduleId", &mut issues);
    if issues.is_empty() {
        Ok(module_id)
    } else {
        Err(issues)
    }
}

/// `z.object({ moduleId: z.string(), number: z.number().int().positive() })`.
pub(crate) fn check_module_version(payload: Option<&Value>) -> Result<(String, f64), Vec<String>> {
    let map = object(payload)?;
    let mut issues = Vec::new();
    let module_id = string_field(map, "moduleId", &mut issues);
    let number = positive_int(map.get("number"), &mut issues);
    match number {
        Some(number) if issues.is_empty() => Ok((module_id, number)),
        _ => Err(issues),
    }
}

/// `z.number().int().positive()` in zod 4: a fraction is refused alone; past the safe range is
/// refused and then also held to `> 0`.
fn positive_int(value: Option<&Value>, issues: &mut Vec<String>) -> Option<f64> {
    let Some(number) = value.and_then(Value::as_f64) else {
        issues.push(expected("number", value));
        return None;
    };
    if number.fract() != 0.0 {
        issues.push("Invalid input: expected int, received number".into());
        return None;
    }
    let before = issues.len();
    if number > MAX_SAFE {
        issues.push("Too big: expected int to be <=9007199254740991".into());
    } else if number < -MAX_SAFE {
        issues.push("Too small: expected int to be >=-9007199254740991".into());
    }
    if number <= 0.0 {
        issues.push("Too small: expected number to be >0".into());
    }
    (issues.len() == before).then_some(number)
}

// ── pipelines:list ──────────────────────────────────────────────────

/// One `pipelines` row, as `toPipeline` reads it.
struct PipelineRow {
    id: Sql,
    project_id: Sql,
    name: Sql,
    icon: Sql,
    entry_step_id: Sql,
    position: Sql,
    archived_at: Sql,
}

/// `listPipelineViews`.
fn list_pipelines(connection: &Connection, input: &PipelinesList) -> Result<Value, String> {
    let scope = match input.project_id.as_deref() {
        None => PipelineScope::Every,
        Some(project) => PipelineScope::Project(Some(project)),
    };
    let rows = live_pipelines(connection, scope, input.include_archived)?;
    let mut answered = Vec::new();
    for pipeline in rows {
        if !input.include_archived && !holds_work(connection, &pipeline.id)? {
            continue;
        }
        answered.push(json!({
            "id": string(&pipeline.id)?,
            "projectId": nullable_string(&pipeline.project_id)?,
            "name": string(&pipeline.name)?,
            "icon": nullable_string(&pipeline.icon)?,
            "entryStepId": nullable_string(&pipeline.entry_step_id)?,
            "position": number(&pipeline.position)?,
            "archivedAt": nullable_number(&pipeline.archived_at)?,
        }));
    }
    Ok(json!({ "pipelines": answered }))
}

/// Which pipelines `listPipelines(db, projectId)` is asked for: `undefined` (every one), `null`
/// (the project-less ones) or a project's.
pub(crate) enum PipelineScope<'a> {
    Every,
    Project(Option<&'a str>),
}

/// `listPipelines(db, projectId).map((pipeline) => pipeline.id)`.
pub(crate) fn listed_pipeline_ids(
    connection: &Connection,
    scope: PipelineScope<'_>,
) -> Result<Vec<String>, String> {
    live_pipelines(connection, scope, false)?
        .into_iter()
        .map(|pipeline| match pipeline.id {
            Sql::Text(id) => Ok(id),
            _ => Err("pipelines.id is not text".to_owned()),
        })
        .collect()
}

/// `listPipelines(db, projectId, includeArchived).map((pipeline) => pipeline.id)`.
pub(crate) fn listed_pipeline_ids_with(
    connection: &Connection,
    scope: PipelineScope<'_>,
    include_archived: bool,
) -> Result<Vec<Sql>, String> {
    Ok(live_pipelines(connection, scope, include_archived)?
        .into_iter()
        .map(|pipeline| pipeline.id)
        .collect())
}

/// `listPipelines(db, projectId, includeArchived)`.
fn live_pipelines(
    connection: &Connection,
    scope: PipelineScope<'_>,
    include_archived: bool,
) -> Result<Vec<PipelineRow>, String> {
    let query = format!(
        "SELECT id, project_id, name, icon, entry_step_id, position, archived_at, {} \
         FROM pipelines WHERE trial_at IS NULL ORDER BY position ASC, id ASC",
        PIPELINE_JSON.join(", ")
    );
    let mut statement = sql(connection.prepare_cached(&query))?;
    let rows = sql(statement.query_map([], |row| {
        let mut json = Vec::with_capacity(PIPELINE_JSON.len());
        for index in 0..PIPELINE_JSON.len() {
            json.push(row.get::<_, Sql>(7 + index)?);
        }
        Ok((
            PipelineRow {
                id: row.get(0)?,
                project_id: row.get(1)?,
                name: row.get(2)?,
                icon: row.get(3)?,
                entry_step_id: row.get(4)?,
                position: row.get(5)?,
                archived_at: row.get(6)?,
            },
            json,
        ))
    }))?;
    let mut live = Vec::new();
    for row in rows {
        let (pipeline, json) = sql(row)?;
        for value in &json {
            json_column(value)?;
        }
        if include_archived || pipeline.archived_at == Sql::Null {
            live.push(pipeline);
        }
    }
    let project_id = match scope {
        PipelineScope::Every => return Ok(live),
        PipelineScope::Project(None) => {
            return Ok(live
                .into_iter()
                .filter(|pipeline| pipeline.project_id == Sql::Null)
                .collect());
        }
        PipelineScope::Project(Some(project_id)) => project_id,
    };

    let managed_at: Option<Sql> = sql(connection
        .query_row(
            "SELECT managed_at FROM projects WHERE id = ?1",
            [project_id],
            |row| row.get(0),
        )
        .optional())?;
    let managed = !matches!(managed_at, None | Some(Sql::Null));
    let served: Vec<Sql> = if managed {
        let mut statement = sql(connection
            .prepare_cached("SELECT DISTINCT pipeline_id FROM items WHERE project_id = ?1"))?;
        let rows = sql(statement.query_map([project_id], |row| row.get::<_, Sql>(0)))?;
        sql(rows.collect())?
    } else {
        Vec::new()
    };
    let unsplit = Unsplit::of(setting(connection, SHARED_UNTIL_SPLIT_KEY)?)?;

    let mut kept = Vec::new();
    for pipeline in live {
        let own = matches!(&pipeline.project_id, Sql::Text(id) if id == project_id);
        let shared = pipeline.project_id == Sql::Null
            && (managed || unsplit.has(&pipeline.id) || stays_shared(connection, &pipeline)?);
        let is_served = served.iter().any(|id| same_text(id, &pipeline.id));
        if own || shared || is_served {
            kept.push(pipeline);
        }
    }
    Ok(kept)
}

/// `getSetting` before its fallback, on a connection already held (`Store::setting` takes the
/// connection itself, so it cannot be asked from inside a read).
fn setting(connection: &Connection, key: &str) -> Result<Option<Value>, String> {
    let stored: Option<Sql> = sql(connection
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional())?;
    stored.map(|value| json_column(&value)).transpose()
}

/// `new Set(getSetting<string[]>(db, SHARED_UNTIL_SPLIT_SETTING, []))`: what a `Set` is made
/// of whatever is stored, a string's code points included, and a `TypeError` for anything
/// that is not iterable.
enum Unsplit {
    Ids(Vec<Value>),
    Characters(String),
}

impl Unsplit {
    fn of(stored: Option<Value>) -> Result<Self, String> {
        match stored {
            None | Some(Value::Null) => Ok(Self::Ids(Vec::new())),
            Some(Value::Array(ids)) => Ok(Self::Ids(ids)),
            Some(Value::String(text)) => Ok(Self::Characters(text)),
            Some(other) => Err(format!("{SHARED_UNTIL_SPLIT_KEY} is not iterable: {other}")),
        }
    }

    fn has(&self, id: &Sql) -> bool {
        let Sql::Text(id) = id else { return false };
        match self {
            Self::Ids(ids) => ids.iter().any(|it| it.as_str() == Some(id.as_str())),
            Self::Characters(text) => {
                let mut characters = id.chars();
                matches!((characters.next(), characters.next()), (Some(only), None) if text.contains(only))
            }
        }
    }
}

/// `staysShared`: the Suggestions queue, or a pipeline whose every step, retired ones
/// included, is off the board.
fn stays_shared(connection: &Connection, pipeline: &PipelineRow) -> Result<bool, String> {
    if matches!(&pipeline.name, Sql::Text(name) if name == SUGGESTIONS_PIPELINE_NAME) {
        return Ok(true);
    }
    let mut statement =
        sql(connection
            .prepare_cached("SELECT off_board FROM pipeline_steps WHERE pipeline_id = ?1"))?;
    let rows = sql(statement.query_map([&pipeline.id], |row| row.get::<_, Sql>(0)))?;
    let off_board: Vec<Sql> = sql(rows.collect())?;
    Ok(!off_board.is_empty() && off_board.iter().all(boolean))
}

/// `holdsWork`: no live step at all, or one on the board. The steps are read whole
/// (`listStepsForPipeline`), so their JSON is parsed.
fn holds_work(connection: &Connection, pipeline_id: &Sql) -> Result<bool, String> {
    let mut statement = sql(connection.prepare_cached(
        "SELECT off_board, inputs, results, brief FROM pipeline_steps \
         WHERE pipeline_id = ?1 AND retired_version IS NULL ORDER BY position ASC",
    ))?;
    let rows = sql(statement.query_map([pipeline_id], |row| {
        Ok([row.get::<_, Sql>(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
    }))?;
    let mut any = false;
    let mut on_board = false;
    for row in rows {
        let [off_board, inputs, results, brief] = sql(row)?;
        json_column(&inputs)?;
        json_column(&results)?;
        json_column(&brief)?;
        any = true;
        on_board |= !boolean(&off_board);
    }
    Ok(!any || on_board)
}

// ── A module's tests and versions ───────────────────────────────────

/// `getModule`: the module's name, or `None` when there is no row. The manifest is parsed as
/// drizzle reads it.
fn module_name(connection: &Connection, module_id: &str) -> Result<Option<Sql>, String> {
    let row: Option<(Sql, Sql)> = sql(connection
        .query_row(
            "SELECT name, manifest FROM modules WHERE id = ?1",
            [module_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional())?;
    row.map(|(name, manifest)| json_column(&manifest).map(|_| name))
        .transpose()
}

/// `listModuleTestsCommand`.
fn list_module_tests(connection: &Connection, module_id: &str) -> Result<Value, String> {
    if module_name(connection, module_id)?.is_none() {
        return Ok(json!({ "tests": [], "problem": NO_MODULE }));
    }
    let mut statement = sql(connection.prepare_cached(
        "SELECT id, module_id, description, source, created_at, updated_at FROM module_tests \
         WHERE module_id = ?1 ORDER BY created_at ASC, id ASC",
    ))?;
    let rows = sql(statement.query_map([module_id], |row| {
        Ok([
            row.get::<_, Sql>(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get(5)?,
        ])
    }))?;
    let mut tests = Vec::new();
    for row in rows {
        let [id, module, description, source, created_at, updated_at] = sql(row)?;
        tests.push(json!({
            "id": string(&id)?,
            "moduleId": string(&module)?,
            "description": string(&description)?,
            "source": string(&source)?,
            "createdAt": number(&created_at)?,
            "updatedAt": number(&updated_at)?,
        }));
    }
    Ok(json!({ "tests": tests, "problem": null }))
}

/// The module's live cases in the shape a version holds them (`liveTests`), held to
/// `ModuleVersionTestSchema`.
fn live_tests(connection: &Connection, module_id: &str) -> Result<Vec<Value>, String> {
    let mut statement = sql(connection.prepare_cached(
        "SELECT id, description, source, created_at, updated_at FROM module_tests \
         WHERE module_id = ?1 ORDER BY created_at ASC, id ASC",
    ))?;
    let rows = sql(statement.query_map([module_id], |row| {
        Ok([
            row.get::<_, Sql>(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
        ])
    }))?;
    let mut tests = Vec::new();
    for row in rows {
        let [id, description, source, created_at, updated_at] = sql(row)?;
        tests.push(json!({
            "id": string(&id)?,
            "description": string(&description)?,
            "source": string(&source)?,
            "createdAt": number(&created_at)?,
            "updatedAt": number(&updated_at)?,
        }));
    }
    Ok(tests)
}

/// One `module_versions` row (`versionRows`), its JSON parsed.
struct VersionRow {
    id: Sql,
    number: Sql,
    name: Sql,
    description: Sql,
    code: Sql,
    manifest: Value,
    tests: Value,
    approved_at: Sql,
    created_at: Sql,
}

/// Every kept version of one module, oldest first.
fn version_rows(connection: &Connection, module_id: &str) -> Result<Vec<VersionRow>, String> {
    let mut statement = sql(connection.prepare_cached(
        "SELECT id, number, name, description, code, manifest, tests, approved_at, created_at \
         FROM module_versions WHERE module_id = ?1 ORDER BY number ASC",
    ))?;
    let rows = sql(statement.query_map([module_id], |row| {
        Ok([
            row.get::<_, Sql>(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get(5)?,
            row.get(6)?,
            row.get(7)?,
            row.get(8)?,
        ])
    }))?;
    let mut versions = Vec::new();
    for row in rows {
        let [
            id,
            number,
            name,
            description,
            code,
            manifest,
            tests,
            approved_at,
            created_at,
        ] = sql(row)?;
        versions.push(VersionRow {
            id,
            number,
            name,
            description,
            code,
            manifest: json_column(&manifest)?,
            tests: json_column(&tests)?,
            approved_at,
            created_at,
        });
    }
    Ok(versions)
}

/// The pins of each version (`livePins`): by version, the names of the pipelines whose
/// current graph runs it, deduplicated and in `localeCompare` order.
fn live_pins(connection: &Connection, module_id: &str) -> Result<Vec<(f64, Vec<String>)>, String> {
    let mut statement = sql(connection.prepare_cached(
        "select s.module_version as version, p.name as name from pipeline_steps s join pipelines p on p.id = s.pipeline_id
           where s.type = 'module' and s.entry_action = ?1 and s.module_version is not null and s.retired_version is null
             and p.archived_at is null and p.trial_at is null
         union
         select json_extract(r.value, '$.moduleVersion'), p.name from pipelines p, json_each(p.entry_rules) r
           where json_valid(p.entry_rules) and json_type(p.entry_rules) = 'array'
             and json_extract(r.value, '$.kind') = ?2 and json_extract(r.value, '$.module') = ?3
             and p.archived_at is null and p.trial_at is null",
    ))?;
    let rows = sql(
        statement.query_map([module_id, MODULE_ENTRY_RULE_KIND, module_id], |row| {
            Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?))
        }),
    )?;
    let mut pins: Vec<(f64, Vec<String>)> = Vec::new();
    for row in rows {
        let (version, name) = sql(row)?;
        let version = match version {
            Sql::Integer(version) => version as f64,
            Sql::Real(version) => version,
            _ => continue,
        };
        let name = match name {
            Sql::Text(name) => name,
            other => return Err(format!("a pipeline's name is not text: {other:?}")),
        };
        let index = match pins.iter().position(|(pinned, _)| *pinned == version) {
            Some(index) => index,
            None => {
                pins.push((version, Vec::new()));
                pins.len() - 1
            }
        };
        let names = &mut pins[index].1;
        if !names.contains(&name) {
            names.push(name);
        }
        names.sort_by(|a, b| collate(a, b));
    }
    Ok(pins)
}

/// `pins.get(row.number)`: a `Map` keyed by number, so only a numeric column finds one.
fn pinned_by(pins: &[(f64, Vec<String>)], number: &Sql) -> Vec<String> {
    let number = match number {
        Sql::Integer(number) => *number as f64,
        Sql::Real(number) => *number,
        _ => return Vec::new(),
    };
    pins.iter()
        .find(|(pinned, _)| *pinned == number)
        .map(|(_, names)| names.clone())
        .unwrap_or_default()
}

/// `toSummary`, held to `ModuleVersionSummarySchema`.
fn summary(
    row: &VersionRow,
    current: bool,
    test_count: Value,
    pins: &[(f64, Vec<String>)],
) -> Result<Map<String, Value>, String> {
    let mut summary = Map::new();
    summary.insert("number".into(), positive_integer(&row.number)?);
    summary.insert("createdAt".into(), number(&row.created_at)?);
    summary.insert("approvedAt".into(), nullable_number(&row.approved_at)?);
    summary.insert("approved".into(), Value::Bool(row.approved_at != Sql::Null));
    summary.insert("current".into(), Value::Bool(current));
    summary.insert("testCount".into(), count(test_count)?);
    summary.insert("pinnedBy".into(), json!(pinned_by(pins, &row.number)));
    Ok(summary)
}

/// `listModuleVersions(db, moduleId)`: each filed version's summary, newest first (the repo's,
/// `core::repo::modules`).
pub(crate) fn module_versions(
    connection: &Connection,
    module_id: &str,
) -> Result<Vec<Value>, String> {
    let rows = version_rows(connection, module_id)?;
    let pins = live_pins(connection, module_id)?;
    let newest = rows.last().map(|row| row.id.clone());
    let mut versions = Vec::new();
    for row in &rows {
        let current = Some(&row.id) == newest.as_ref();
        let test_count = if current {
            json!(live_tests(connection, module_id)?.len())
        } else {
            js_length(&row.tests)?
        };
        versions.push(Value::Object(summary(row, current, test_count, &pins)?));
    }
    versions.reverse();
    Ok(versions)
}

/// `listModuleVersionsCommand`.
fn list_module_versions(connection: &Connection, module_id: &str) -> Result<Value, String> {
    if module_name(connection, module_id)?.is_none() {
        return Ok(json!({ "versions": [], "problem": NO_MODULE }));
    }
    let rows = version_rows(connection, module_id)?;
    let pins = live_pins(connection, module_id)?;
    let newest = rows.last().map(|row| row.id.clone());
    let mut versions = Vec::new();
    for row in &rows {
        let current = Some(&row.id) == newest.as_ref();
        let test_count = if current {
            json!(live_tests(connection, module_id)?.len())
        } else {
            js_length(&row.tests)?
        };
        versions.push(Value::Object(summary(row, current, test_count, &pins)?));
    }
    versions.reverse();
    Ok(json!({ "versions": versions, "problem": null }))
}

/// `getModuleVersionCommand`.
fn get_module_version(
    connection: &Connection,
    module_id: &str,
    number: f64,
) -> Result<Value, String> {
    let Some(name) = module_name(connection, module_id)? else {
        return Ok(json!({ "version": null, "problem": NO_MODULE }));
    };
    let rows = version_rows(connection, module_id)?;
    let found = rows.iter().find(|row| match row.number {
        Sql::Integer(stored) => stored as f64 == number,
        Sql::Real(stored) => stored == number,
        _ => false,
    });
    let Some(row) = found else {
        return Ok(json!({
            "version": null,
            "problem": format!(
                "\"{}\" has no v{} — it was never filed, or has since been deleted.",
                template_text(&name),
                number as i64
            ),
        }));
    };
    let current = rows.last().map(|last| &last.id) == Some(&row.id);
    let tests = if current {
        live_tests(connection, module_id)?
    } else {
        match &row.tests {
            Value::Array(tests) => tests
                .iter()
                .map(version_test)
                .collect::<Result<Vec<_>, _>>()?,
            other => return Err(format!("a version's tests are not a list: {other}")),
        }
    };
    let mut version = summary(
        row,
        current,
        json!(tests.len()),
        &live_pins(connection, module_id)?,
    )?;
    version.insert("name".into(), string(&row.name)?);
    version.insert("description".into(), string(&row.description)?);
    version.insert("code".into(), string(&row.code)?);
    version.insert("manifest".into(), manifest(&row.manifest)?);
    version.insert("tests".into(), Value::Array(tests));
    Ok(json!({ "version": version, "problem": null }))
}

/// A value in a template literal, as `${…}` writes it.
fn template_text(value: &Sql) -> String {
    match value {
        Sql::Null => "null".into(),
        Sql::Integer(number) => number.to_string(),
        Sql::Real(number) => js_number(*number).to_string(),
        Sql::Text(text) => text.clone(),
        Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// `(row.tests as ModuleVersionTest[]).length` on whatever the column held.
fn js_length(value: &Value) -> Result<Value, String> {
    match value {
        Value::Array(items) => Ok(json!(items.len())),
        Value::String(text) => Ok(json!(text.encode_utf16().count())),
        Value::Object(map) => Ok(map.get("length").cloned().unwrap_or(Value::Null)),
        Value::Null => Err("cannot read the length of null".into()),
        _ => Ok(Value::Null),
    }
}

/// `z.number().int().nonnegative()`.
fn count(value: Value) -> Result<Value, String> {
    match value.as_f64() {
        Some(count) if count.fract() == 0.0 && (0.0..=MAX_SAFE).contains(&count) => {
            Ok(js_number(count))
        }
        _ => Err(format!("a test count the schema refuses: {value}")),
    }
}

// ── The contract's response schemas ─────────────────────────────────

/// A JSON column as drizzle reads it: NULL stays null, anything else is `JSON.parse`d.
fn json_column(value: &Sql) -> Result<Value, String> {
    let text = match value {
        Sql::Null => return Ok(Value::Null),
        Sql::Text(text) => text.clone(),
        Sql::Integer(number) => number.to_string(),
        Sql::Real(number) => js_number(*number).to_string(),
        Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    };
    serde_json::from_str(&text).map_err(|error| format!("JSON.parse: {error}"))
}

/// `z.string()`.
fn string(value: &Sql) -> Result<Value, String> {
    match value {
        Sql::Text(text) => Ok(Value::String(text.clone())),
        other => Err(format!("not a string: {other:?}")),
    }
}

/// `z.string().nullable()`.
fn nullable_string(value: &Sql) -> Result<Value, String> {
    match value {
        Sql::Null => Ok(Value::Null),
        other => string(other),
    }
}

/// `z.number()`: finite.
fn number(value: &Sql) -> Result<Value, String> {
    match value {
        Sql::Integer(number) => Ok(json!(number)),
        Sql::Real(number) if number.is_finite() => Ok(js_number(*number)),
        other => Err(format!("not a number: {other:?}")),
    }
}

/// `z.number().nullable()`.
fn nullable_number(value: &Sql) -> Result<Value, String> {
    match value {
        Sql::Null => Ok(Value::Null),
        other => number(other),
    }
}

/// `z.number().int().positive()`.
fn positive_integer(value: &Sql) -> Result<Value, String> {
    let number = number(value)?;
    match number.as_f64() {
        Some(it) if it.fract() == 0.0 && it > 0.0 && it <= MAX_SAFE => Ok(number),
        _ => Err(format!("not a positive integer: {number}")),
    }
}

/// A JavaScript number as `JSON.stringify` writes it and `serde_json` reads that back: a whole
/// number short of 1e21 is written in digits (and read back as an integer where one fits),
/// anything else as a float. `-0` is written `0`.
fn js_number(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 1e21 {
        if number == 0.0 {
            return json!(0);
        }
        if number > 0.0 && number < 18_446_744_073_709_551_616.0 {
            return json!(number as u64);
        }
        if (-9_223_372_036_854_775_808.0..0.0).contains(&number) {
            return json!(number as i64);
        }
    }
    Number::from_f64(number).map_or(Value::Null, Value::Number)
}

/// A number from stored JSON, as it comes back out of `JSON.parse` and `JSON.stringify`.
fn json_number(number: &Number) -> Value {
    match number.as_f64() {
        Some(it) => js_number(it),
        None => Value::Number(number.clone()),
    }
}

/// `ModuleVersionTestSchema`: an object of these fields, every other key dropped.
fn version_test(value: &Value) -> Result<Value, String> {
    let Value::Object(test) = value else {
        return Err(format!("a version's test is not an object: {value}"));
    };
    let text = |key: &str| match test.get(key) {
        Some(Value::String(text)) => Ok(Value::String(text.clone())),
        other => Err(format!("a version's test has no {key}: {other:?}")),
    };
    let numeric = |key: &str| match test.get(key) {
        Some(Value::Number(number)) => Ok(json_number(number)),
        other => Err(format!("a version's test has no {key}: {other:?}")),
    };
    Ok(json!({
        "id": text("id")?,
        "description": text("description")?,
        "source": text("source")?,
        "createdAt": numeric("createdAt")?,
        "updatedAt": numeric("updatedAt")?,
    }))
}

/// `ModuleManifestSchema` (`packages/core/src/schemas/modules.ts`), defaults filled in and
/// unknown keys dropped, as the response's parse leaves it.
fn manifest(value: &Value) -> Result<Value, String> {
    let refused = |what: &str| format!("a manifest the schema refuses: {what}");
    let Value::Object(manifest) = value else {
        return Err(refused("not an object"));
    };
    let mut parsed = Map::new();
    for key in ["name", "description"] {
        match manifest.get(key) {
            Some(Value::String(text)) if !text.is_empty() => {
                parsed.insert(key.into(), Value::String(text.clone()));
            }
            _ => return Err(refused(key)),
        }
    }
    let inputs = match manifest.get("inputs") {
        None => Map::new(),
        Some(Value::Object(inputs)) => {
            let mut parsed = Map::new();
            for (name, input) in inputs {
                parsed.insert(
                    name.clone(),
                    module_input(input).ok_or_else(|| refused("inputs"))?,
                );
            }
            parsed
        }
        Some(_) => return Err(refused("inputs")),
    };
    parsed.insert("inputs".into(), Value::Object(inputs));
    let needs = match manifest.get("needs") {
        None => Some(json!({
            "bin": [], "env": [], "network": false, "item": false,
            "comment": false, "attach": false, "create": false,
        })),
        Some(needs) => module_needs(needs),
    };
    parsed.insert("needs".into(), needs.ok_or_else(|| refused("needs"))?);
    match manifest.get("results") {
        Some(Value::Array(results))
            if !results.is_empty()
                && results
                    .iter()
                    .all(|result| matches!(result, Value::String(it) if !it.is_empty())) =>
        {
            parsed.insert("results".into(), Value::Array(results.clone()));
        }
        _ => return Err(refused("results")),
    }
    for key in ["sideEffects", "watch", "entryCheck"] {
        match manifest.get(key) {
            None => {}
            Some(Value::Bool(flag)) => {
                parsed.insert(key.into(), Value::Bool(*flag));
            }
            Some(_) => return Err(refused(key)),
        }
    }
    Ok(Value::Object(parsed))
}

/// `ModuleInputSchema`.
fn module_input(value: &Value) -> Option<Value> {
    let Value::Object(input) = value else {
        return None;
    };
    let mut parsed = Map::new();
    match input.get("type") {
        Some(Value::String(kind)) if ["string", "number", "boolean"].contains(&kind.as_str()) => {
            parsed.insert("type".into(), Value::String(kind.clone()));
        }
        _ => return None,
    }
    match input.get("description") {
        None => {}
        Some(Value::String(text)) => {
            parsed.insert("description".into(), Value::String(text.clone()));
        }
        Some(_) => return None,
    }
    match input.get("default") {
        None => {}
        Some(Value::Number(number)) => {
            parsed.insert("default".into(), json_number(number));
        }
        Some(scalar @ (Value::String(_) | Value::Bool(_) | Value::Null)) => {
            parsed.insert("default".into(), scalar.clone());
        }
        Some(_) => return None,
    }
    Some(Value::Object(parsed))
}

/// `ModuleNeedsSchema`, each field defaulted.
fn module_needs(value: &Value) -> Option<Value> {
    let Value::Object(needs) = value else {
        return None;
    };
    let mut parsed = Map::new();
    let strings = |key: &str, valid: fn(&str) -> bool| match needs.get(key) {
        None => Some(Value::Array(Vec::new())),
        Some(Value::Array(items))
            if items
                .iter()
                .all(|item| matches!(item, Value::String(it) if valid(it))) =>
        {
            Some(Value::Array(items.clone()))
        }
        Some(_) => None,
    };
    parsed.insert("bin".into(), strings("bin", |bin| !bin.is_empty())?);
    parsed.insert("env".into(), strings("env", env_name)?);
    for key in ["network", "item", "comment", "attach", "create"] {
        let flag = match needs.get(key) {
            None => false,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => return None,
        };
        parsed.insert(key.into(), Value::Bool(flag));
    }
    Some(Value::Object(parsed))
}

/// `MODULE_ENV_NAME_PATTERN`: `^[A-Za-z_][A-Za-z0-9_]*$`.
fn env_name(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|it| it.is_ascii_alphanumeric() || it == '_')
}

// ── What JavaScript does with a stored value ────────────────────────

/// A boolean column as drizzle reads it: `Number(value) === 1`.
fn boolean(value: &Sql) -> bool {
    match value {
        Sql::Integer(number) => *number == 1,
        Sql::Real(number) => *number == 1.0,
        Sql::Text(text) => string_to_number(text) == Some(1.0),
        Sql::Null | Sql::Blob(_) => false,
    }
}

/// `pipeline.id` in a `Set` of `items.pipeline_id`: the same string.
fn same_text(a: &Sql, b: &Sql) -> bool {
    matches!((a, b), (Sql::Text(a), Sql::Text(b)) if a == b)
}

/// JavaScript's `Number(text)`, `None` for `NaN`.
fn string_to_number(text: &str) -> Option<f64> {
    let trimmed = text.trim_matches(|c: char| {
        // JavaScript's WhiteSpace and LineTerminator: U+FEFF but not U+0085.
        matches!(
            c,
            '\t' | '\n'
                | '\u{b}'
                | '\u{c}'
                | '\r'
                | ' '
                | '\u{a0}'
                | '\u{1680}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
        ) || ('\u{2000}'..='\u{200a}').contains(&c)
    });
    if trimmed.is_empty() {
        return Some(0.0);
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
            if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
                return None;
            }
            return Some(digits.chars().fold(0.0, |total, digit| {
                total * f64::from(radix) + f64::from(digit.to_digit(radix).unwrap_or(0))
            }));
        }
    }
    let unsigned = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    if unsigned == "Infinity" {
        return Some(if trimmed.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => (&unsigned[..at], Some(&unsigned[at + 1..])),
        None => (unsigned, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |part: &str| part.chars().all(|c| c.is_ascii_digit());
    let mantissa_ok =
        digits(whole) && digits(fraction) && !(whole.is_empty() && fraction.is_empty());
    let exponent_ok = exponent.is_none_or(|it| {
        let it = it.strip_prefix(['+', '-']).unwrap_or(it);
        !it.is_empty() && digits(it)
    });
    if !(mantissa_ok && exponent_ok) {
        return None;
    }
    trimmed.parse::<f64>().ok()
}

// ── localeCompare ───────────────────────────────────────────────────
//
// `a.localeCompare(b)` in V8's default locale, as `rust/context-rs` approximates it: the ICU
// root collation (non-ignorable punctuation; letters by base, then accents, then case) for
// Latin, Greek, kana, Han, digits, ASCII punctuation and emoji. Copied rather than depended on:
// the shell does not depend on that crate.

/// Accented letters and the base and combining mark they decompose to (NFD), per mark.
const COMPOSED: [(char, &str, &str); 8] = [
    ('\u{300}', "AEIOUaeiou", "ÀÈÌÒÙàèìòù"),
    (
        '\u{301}',
        "AEIOUYaeiouyΑΕΗΙΟΥΩαεηιουω",
        "ÁÉÍÓÚÝáéíóúýΆΈΉΊΌΎΏάέήίόύώ",
    ),
    ('\u{302}', "AEIOUaeiou", "ÂÊÎÔÛâêîôû"),
    ('\u{303}', "ANOano", "ÃÑÕãñõ"),
    ('\u{307}', "I", "İ"),
    ('\u{308}', "AEIOUaeiouyΙΥιυ", "ÄËÏÖÜäëïöüÿΪΫϊϋ"),
    ('\u{30A}', "Aa", "Åå"),
    ('\u{327}', "Cc", "Çç"),
];
/// Whitespace, then punctuation and ASCII symbols, in CLDR root order.
const VARIABLE: &str = "\t\n\u{b}\u{c}\r\u{85} \u{a0}_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~";
/// The combining marks whose secondary order is not their code point order.
const MARKS: &str = "\u{301}\u{300}\u{306}\u{302}\u{30C}\u{30A}\u{308}\u{30B}\u{303}\u{307}";
const COMMON: u32 = 5;

/// The collation elements of one character, as `[primary, secondary, tertiary]`.
fn weights(c: char, out: &mut Vec<[u32; 3]>) {
    let cp = u32::from(c);
    if matches!(cp, 0..=8 | 0xE..=0x1F | 0x7F..=0x84 | 0x86..=0x9F | 0x200B..=0x200F | 0x2060..=0x2064 | 0xFEFF)
    {
        return; // ignorable: controls and format characters, the byte order mark among them
    }
    if (0x300..=0x36F).contains(&cp) {
        let rank = MARKS
            .chars()
            .position(|m| m == c)
            .map_or(0x40 + cp - 0x300, |i| 0x20 + i as u32);
        out.push([0, rank, COMMON]);
        return;
    }
    for (mark, bases, composed) in if c.is_ascii() { &[][..] } else { &COMPOSED } {
        if let Some(i) = composed.chars().position(|x| x == c) {
            weights(bases.chars().nth(i).unwrap_or(c), out);
            weights(*mark, out);
            return;
        }
    }
    if c == 'ß' {
        out.extend([[0x30_0000 + 18 * 2, COMMON, COMMON + 2]; 2]);
        return;
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    let tertiary = match c {
        'ς' => COMMON + 2,
        _ if lower == c => COMMON,
        _ => COMMON + 1,
    };
    let lc = u32::from(lower);
    let primary = if lower.is_ascii_lowercase() {
        0x30_0000 + (lc - u32::from('a')) * 2
    } else if c.is_ascii_digit() {
        0x20_0000 + cp
    } else if let Some(i) = VARIABLE.chars().position(|x| x == c) {
        1 + i as u32
    } else if c == '$' {
        0x1F_0000 // currency: after the other symbols
    } else if (0x3B1..=0x3C9).contains(&lc) {
        0x31_0000 + if lc == 0x3C2 { 0x3C3 } else { lc }
    } else if (0x3041..=0x3096).contains(&cp) || (0x30A1..=0x30F6).contains(&cp) {
        let kana = if cp >= 0x30A1 { cp - 0x60 } else { cp };
        out.push([
            0x32_0000 + kana,
            COMMON,
            if cp >= 0x30A1 { COMMON + 1 } else { COMMON },
        ]);
        return;
    } else if c.is_alphanumeric() {
        0x40_0000 + lc
    } else {
        0x1000 + cp // other symbols, emoji among them: after punctuation, before digits
    };
    out.push([primary, COMMON, tertiary]);
}

fn collate(a: &str, b: &str) -> std::cmp::Ordering {
    let plain = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    if plain(a) && plain(b) {
        return a.cmp(b); // digits, then letters, with nothing at the lower levels
    }
    let elements = |s: &str| {
        let mut out = Vec::new();
        s.chars().for_each(|c| weights(c, &mut out));
        out
    };
    let (x, y) = (elements(a), elements(b));
    for level in 0..3 {
        let order = x
            .iter()
            .map(|w| w[level])
            .filter(|&w| w != 0)
            .cmp(y.iter().map(|w| w[level]).filter(|&w| w != 0));
        if order.is_ne() {
            return order;
        }
    }
    std::cmp::Ordering::Equal
}

// ── pipelineSteps:list ──────────────────────────────────────────────

/// `pipelineSteps:list` (`listPipelineStepViews`), each column head whole: the steps on the
/// board and who runs each agent step, the routes, where work enters and what it must have
/// there, the hand-off targets, what each step holds, the project's workspaces, what each head
/// says is checked and who a person's step waits on, the version and what is finishing on older
/// ones, the ghosts, whether a webhook files here, and what reaches outside EO.
/// `listPipelineStepViews(db, { pipelineId })` before its answer is held to the response schema:
/// what `resolvedTrialGraph` reads of a trial (W8 C8b).
pub(crate) fn pipeline_step_views(
    connection: &rusqlite::Connection,
    pipeline_id: &str,
) -> Result<serde_json::Value, String> {
    step_views::list(connection, pipeline_id)
}

pub(crate) mod step_views {
    use std::collections::{HashMap, HashSet};

    use rusqlite::Connection;
    use rusqlite::types::Value as Sql;
    use serde_json::{Map, Value, json};

    use super::super::items::{self, all, take};
    use super::super::store::Store;
    use super::super::{jobs, knowledge, registry, workspaces};
    use super::{MODULE_ENTRY_RULE_KIND, PIPELINE_JSON, PipelineScope};
    use crate::router::{Answer, Request};

    type Read<T> = Result<T, String>;

    /// `NONE_KIND` (`packages/core/src/schemas/workspaces.ts`), which is also `NO_WORKSPACE`.
    const NONE_KIND: &str = "none";
    /// `PREVIEW_AGENT_KEY` (`packages/core/src/domain.ts`).
    const PREVIEW_AGENT_KEY: &str = "eoPreviewAgent";
    const MODULE_AUTHOR_PREFIX: &str = "module:";
    const TEMPLATE_AUTHOR_PREFIX: &str = "template:";
    const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

    /// `handleIpcRequest` around `listPipelineStepViews`: the payload checked, the handler run,
    /// its answer held to the response schema — a failure there in the words an unpackaged
    /// backend gives it, which are its own; a throw in a packaged one's.
    pub(super) fn answer(store: &Store, request: &Request) -> Answer {
        let channel = &request.channel;
        let pipeline_id = match check(request.payload.as_ref()) {
            Err(issues) => return super::super::ready(super::super::refused(channel, issues)),
            Ok(pipeline_id) => pipeline_id,
        };
        let read = store
            .read(|connection| Ok(list(connection, &pipeline_id)))
            .and_then(|it| it);
        super::super::ready(match read {
            Ok(answer) if holds_to_schema(&answer) => super::super::ok(answer),
            Ok(_) => json!({
                "ok": false,
                "error": {
                    "message": format!(
                        "Error: Handler for \"{channel}\" returned a response that fails its own schema"
                    ),
                },
            }),
            Err(error) => {
                eprintln!("[eo-shell] {channel} could not be read: {error}");
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        })
    }

    /// `z.object({ pipelineId: z.string() })`.
    fn check(payload: Option<&Value>) -> Result<String, Vec<String>> {
        let fields = super::super::object(payload)?;
        match fields.get("pipelineId") {
            Some(Value::String(id)) => Ok(id.clone()),
            other => Err(vec![super::super::expected("string", other)]),
        }
    }

    // ── Rows ────────────────────────────────────────────────────────

    /// A column as better-sqlite3 hands it to JavaScript.
    fn js(value: &Sql) -> Value {
        items::stored_js(value)
    }

    /// A JSON column as drizzle reads it: `JSON.parse` of what the driver hands over.
    fn json_column(value: &Sql, what: &str) -> Read<Value> {
        let text = match value {
            Sql::Null => return Ok(Value::Null),
            Sql::Text(text) => text.clone(),
            Sql::Integer(number) => number.to_string(),
            #[allow(clippy::cast_precision_loss)]
            Sql::Real(number) => super::js_number(*number).to_string(),
            Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        };
        serde_json::from_str(&text).map_err(|error| format!("{what}: JSON.parse: {error}"))
    }

    /// An id column, which only a database somebody else wrote holds as anything but text.
    fn id_of(value: &Sql, what: &str) -> Read<Option<String>> {
        match value {
            Sql::Null => Ok(None),
            Sql::Text(text) => Ok(Some(text.clone())),
            _ => Err(format!("{what} is not text")),
        }
    }

    /// A JavaScript number from JSON, written as `JSON.stringify` writes it.
    fn normalized(value: &Value) -> Value {
        match value {
            Value::Number(number) => number.as_f64().map_or(Value::Null, super::js_number),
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

    /// One `pipeline_steps` row, as `toStep` reads it.
    struct Step {
        id: String,
        pipeline_id: String,
        kind: Value,
        agent_id: Option<String>,
        entry_action: Option<String>,
        workspace_id: Option<String>,
        off_board: bool,
        owner_person_id: Option<String>,
        owner_group_id: Option<String>,
        name: Value,
        /// `toStepView`.
        view: Value,
    }

    impl Step {
        fn is(&self, kind: &str) -> bool {
            self.kind.as_str() == Some(kind)
        }
    }

    const STEP_COLUMNS: &str = "id, pipeline_id, position, name, type, agent_id, entry_action, instructions_summary, \
         is_terminal, plan_mode, workspace_mode, workspace_id, off_board, owner_person_id, owner_group_id, inputs, \
         timeout_ms, watch_every_minutes, watch_give_up_hours, watch_never_gives_up, results, module_version, brief, \
         retired_version";

    /// `toStep`, and the view `toStepView` makes of it.
    fn to_step(mut row: Vec<Sql>) -> Read<Step> {
        let flag = |value: &Sql| items::js_bool(value);
        let inputs = inputs_of(&json_column(&row[15], "pipeline_steps.inputs")?)
            .unwrap_or_else(|| json!({}));
        let results = items::step_results(&json_column(&row[20], "pipeline_steps.results")?)
            .map_or_else(|| json!([]), Value::Array);
        let brief = match brief_of(&json_column(&row[22], "pipeline_steps.brief")?) {
            Some(parts) if !parts.is_empty() => Value::Array(parts),
            _ => Value::Null,
        };
        let watch = match (&row[17], &row[18]) {
            (Sql::Null, _) | (_, Sql::Null) => Value::Null,
            (every, give_up) => {
                let mut watch = Map::new();
                watch.insert("everyMinutes".into(), js(every));
                watch.insert("giveUpAfterHours".into(), js(give_up));
                if flag(&row[19]) {
                    watch.insert("neverGivesUp".into(), Value::Bool(true));
                }
                Value::Object(watch)
            }
        };
        let workspace_mode = match &row[10] {
            Sql::Text(mode) if mode == "isolated" || mode == "read" => mode.clone(),
            _ => "isolated".to_owned(),
        };
        let view = json!({
            "id": js(&row[0]),
            "pipelineId": js(&row[1]),
            "position": js(&row[2]),
            "name": js(&row[3]),
            "type": js(&row[4]),
            "agentId": js(&row[5]),
            "entryAction": js(&row[6]),
            "instructionsSummary": js(&row[7]),
            "isTerminal": flag(&row[8]),
            "planMode": flag(&row[9]),
            "workspaceMode": workspace_mode,
            "workspaceId": js(&row[11]),
            "inputs": inputs,
            "timeoutMs": js(&row[16]),
            "watch": watch,
            "results": results,
            "moduleVersion": js(&row[21]),
            "brief": brief,
        });
        Ok(Step {
            id: id_of(&take(&mut row, 0), "pipeline_steps.id")?.unwrap_or_default(),
            pipeline_id: id_of(&take(&mut row, 1), "pipeline_steps.pipeline_id")?
                .unwrap_or_default(),
            name: js(&row[3]),
            kind: js(&row[4]),
            agent_id: id_of(&row[5], "pipeline_steps.agent_id")?,
            entry_action: id_of(&row[6], "pipeline_steps.entry_action")?,
            workspace_id: id_of(&row[11], "pipeline_steps.workspace_id")?,
            off_board: flag(&row[12]),
            owner_person_id: id_of(&row[13], "pipeline_steps.owner_person_id")?,
            owner_group_id: id_of(&row[14], "pipeline_steps.owner_group_id")?,
            view,
        })
    }

    /// `StepInputsSchema.safeParse(value).data`.
    fn inputs_of(value: &Value) -> Option<Value> {
        value
            .as_object()?
            .iter()
            .map(|(key, value)| match value {
                Value::String(_) | Value::Bool(_) => Some((key.clone(), value.clone())),
                Value::Number(_) => Some((key.clone(), normalized(value))),
                _ => None,
            })
            .collect::<Option<Map<String, Value>>>()
            .map(Value::Object)
    }

    /// `StepBriefSchema.safeParse(value).data`.
    fn brief_of(value: &Value) -> Option<Vec<Value>> {
        let filled = |value: Option<&Value>| {
            value
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(|text| Value::String(text.to_owned()))
        };
        value
            .as_array()?
            .iter()
            .map(|part| {
                let part = part.as_object()?;
                let show = part.get("show")?.as_str()?;
                let mut out = Map::new();
                out.insert("show".into(), json!(show));
                match show {
                    "output" => {
                        out.insert("step".into(), filled(part.get("step"))?);
                    }
                    "comment" => {
                        for key in ["kind", "role"] {
                            if let Some(value) = part.get(key) {
                                out.insert(key.into(), filled(Some(value))?);
                            }
                        }
                    }
                    "field" => {
                        out.insert("field".into(), filled(part.get("field"))?);
                    }
                    _ => return None,
                }
                Some(Value::Object(out))
            })
            .collect()
    }

    /// `listStepsForPipeline`: the current version's steps, by position.
    fn live_steps(connection: &Connection, pipeline_id: &str) -> Read<Vec<Step>> {
        all(
            connection,
            &format!(
                "SELECT {STEP_COLUMNS} FROM pipeline_steps WHERE (pipeline_id = ?1 AND retired_version IS NULL) ORDER BY position ASC"
            ),
            &[Sql::Text(pipeline_id.into())],
        )?
        .into_iter()
        .map(to_step)
        .collect()
    }

    /// `listRetiredStepsForPipeline`: each removed step and the version it was last part of.
    fn retired_steps(connection: &Connection, pipeline_id: &str) -> Read<Vec<(Step, Value)>> {
        all(
            connection,
            &format!(
                "SELECT {STEP_COLUMNS} FROM pipeline_steps WHERE (pipeline_id = ?1 AND retired_version IS NOT NULL) ORDER BY position ASC"
            ),
            &[Sql::Text(pipeline_id.into())],
        )?
        .into_iter()
        .map(|row| {
            let retired = js(&row[23]);
            to_step(row).map(|step| (step, retired))
        })
        .collect()
    }

    /// One `pipelines` row, as `toPipeline` reads it.
    struct Pipeline {
        project_id: Option<String>,
        name: Value,
        entry_step_id: Value,
        entry_rules: Vec<Value>,
        webhook_unattended: bool,
    }

    /// `getPipeline`.
    fn get_pipeline(connection: &Connection, id: &str) -> Read<Option<Pipeline>> {
        let Some(row) = all(
            connection,
            &format!(
                "SELECT project_id, name, entry_step_id, webhook_unattended, {} FROM pipelines WHERE id = ?1",
                PIPELINE_JSON.join(", ")
            ),
            &[Sql::Text(id.into())],
        )?
        .into_iter()
        .next() else {
            return Ok(None);
        };
        let mut entry_rules = Value::Null;
        for (index, column) in PIPELINE_JSON.iter().enumerate() {
            let parsed = json_column(&row[4 + index], &format!("pipelines.{column}"))?;
            if *column == "entry_rules" {
                entry_rules = parsed;
            }
        }
        Ok(Some(Pipeline {
            project_id: id_of(&row[0], "pipelines.project_id")?,
            name: js(&row[1]),
            entry_step_id: js(&row[2]),
            entry_rules: entry_rules_of(&entry_rules).unwrap_or_default(),
            webhook_unattended: items::js_bool(&row[3]),
        }))
    }

    /// `EntryRulesSchema.safeParse(value).data`, each rule as the schema leaves it.
    fn entry_rules_of(value: &Value) -> Option<Vec<Value>> {
        let filled = |value: &Value| {
            value
                .as_str()
                .filter(|text| !text.is_empty())
                .map(|text| Value::String(text.to_owned()))
        };
        let positive_integer = |value: &Value| {
            let number = value.as_f64()?;
            (number.fract() == 0.0 && number > 0.0 && number <= MAX_SAFE)
                .then(|| super::js_number(number))
        };
        value
            .as_array()?
            .iter()
            .map(|rule| {
                let rule = rule.as_object()?;
                let mut out = Map::new();
                out.insert("kind".into(), filled(rule.get("kind")?)?);
                for key in ["field", "module"] {
                    if let Some(value) = rule.get(key) {
                        out.insert(key.into(), filled(value)?);
                    }
                }
                for key in ["moduleVersion", "timeoutMs"] {
                    if let Some(value) = rule.get(key) {
                        out.insert(key.into(), positive_integer(value)?);
                    }
                }
                if let Some(types) = rule.get("types") {
                    let types = types.as_array().filter(|types| !types.is_empty())?;
                    let types = types.iter().map(filled).collect::<Option<Vec<_>>>()?;
                    out.insert("types".into(), Value::Array(types));
                }
                if let Some(message) = rule.get("message") {
                    out.insert("message".into(), filled(message)?);
                }
                Some(Value::Object(out))
            })
            .collect()
    }

    /// One module as `listModules(db, true)` reads it, by slug.
    struct Module {
        id: Value,
        name: Value,
        manifest: Value,
    }

    fn modules(connection: &Connection) -> Read<Vec<Module>> {
        all(
            connection,
            "SELECT id, name, manifest FROM modules ORDER BY slug ASC",
            &[],
        )?
        .into_iter()
        .map(|row| {
            Ok(Module {
                id: js(&row[0]),
                name: js(&row[1]),
                manifest: json_column(&row[2], "modules.manifest")?,
            })
        })
        .collect()
    }

    /// One agent as `listAgents` reads it.
    struct Agent {
        id: Value,
        name: Value,
        role: Value,
        provider: Value,
        model: Value,
        config: Value,
        enabled: bool,
        archived_at: Value,
        deleted_at: Value,
        project_id: Value,
    }

    fn agents(connection: &Connection) -> Read<Vec<Agent>> {
        all(
            connection,
            "SELECT id, name, role, provider, model, config, enabled, archived_at, deleted_at, project_id FROM agents",
            &[],
        )?
        .into_iter()
        .map(|row| {
            Ok(Agent {
                id: js(&row[0]),
                name: js(&row[1]),
                role: js(&row[2]),
                provider: js(&row[3]),
                model: js(&row[4]),
                config: json_column(&row[5], "agents.config")?,
                enabled: items::js_bool(&row[6]),
                archived_at: js(&row[7]),
                deleted_at: js(&row[8]),
                project_id: js(&row[9]),
            })
        })
        .collect()
    }

    /// `stepAgentOf`: the agent an agent step names.
    fn step_agent<'a>(agents: &'a [Agent], step: &Step) -> Option<&'a Agent> {
        if !step.is("agent") {
            return None;
        }
        let named = step.agent_id.as_deref()?;
        agents.iter().find(|agent| agent.id.as_str() == Some(named))
    }

    /// `${value}` in a template literal.
    fn template(value: &Value) -> String {
        match value {
            Value::String(text) => text.clone(),
            Value::Null => "null".into(),
            Value::Number(number) => number
                .as_f64()
                .map_or_else(|| number.to_string(), |it| super::js_number(it).to_string()),
            other => other.to_string(),
        }
    }

    /// `stepAgentProblem`.
    fn step_agent_problem(
        agents: &[Agent],
        step: &Step,
        pipeline_project_id: Option<&str>,
    ) -> Option<String> {
        if !step.is("agent") {
            return None;
        }
        if step.agent_id.is_none() {
            return Some(
                "No agent is chosen for this step, so nothing runs here until one is.".into(),
            );
        }
        let Some(agent) = step_agent(agents, step) else {
            return Some("This step names an agent EO no longer has, so nothing runs here until it names another.".into());
        };
        let name = template(&agent.name);
        if !agent.deleted_at.is_null() {
            return Some(format!(
                "{name} has been deleted, so nothing runs here until the step names another agent."
            ));
        }
        if !agent.archived_at.is_null() {
            return Some(format!(
                "{name} is archived, so nothing runs here until the step names another agent."
            ));
        }
        if !agent.enabled {
            return Some(format!(
                "{name} is disabled, so nothing runs here until it is enabled or the step names another agent."
            ));
        }
        if !agent.project_id.is_null() && agent.project_id.as_str() != pipeline_project_id {
            return Some(match pipeline_project_id {
                None => format!(
                    "{name} works for one project only, and this pipeline belongs to none, so the step must name a global agent before it runs anything."
                ),
                Some(_) => format!(
                    "{name} works for another project, so nothing runs here until the step names another agent."
                ),
            });
        }
        if agent.provider.as_str() == Some("") {
            return Some(format!(
                "{name} has no backend on this machine, so nothing runs here until one is chosen for it on the Agents screen."
            ));
        }
        None
    }

    // ── Entry rules in words ────────────────────────────────────────

    /// `moduleNames?.get(rule.module ?? "") ?? rule.module ?? "a module"`.
    fn module_named(rule: &Value, names: &[(Value, Value)]) -> String {
        let module = rule.get("module").and_then(Value::as_str);
        let key = module.unwrap_or("");
        names
            .iter()
            .rev()
            .find(|(id, _)| id.as_str() == Some(key))
            .map(|(_, name)| template(name))
            .or_else(|| module.map(str::to_owned))
            .unwrap_or_else(|| "a module".into())
    }

    /// `entryRuleWords(rule, registry.entryRuleKinds, moduleNames)`.
    fn entry_rule_words(rule: &Value, names: &[(Value, Value)]) -> String {
        if let Some(message) = rule.get("message").and_then(Value::as_str) {
            let message = super::super::js_trim(message);
            if !message.is_empty() {
                return message.to_owned();
            }
        }
        match rule["kind"].as_str().unwrap_or_default() {
            "field" => jobs::with_article(&jobs::field_label(
                rule.get("field").and_then(Value::as_str).unwrap_or("field"),
            )),
            "description" => "a description".into(),
            "workspace" => "a workspace".into(),
            MODULE_ENTRY_RULE_KIND => format!("a pass from \"{}\"", module_named(rule, names)),
            kind => registry::entry_rule_kind(kind)
                .map_or_else(|| format!("\"{kind}\""), |found| found.noun.to_owned()),
        }
    }

    /// `describeDuration`, of a whole number of milliseconds.
    fn describe_duration(ms: f64) -> String {
        let number = |value: f64| super::js_number(value).to_string();
        if ms % 60_000.0 == 0.0 {
            let minutes = ms / 60_000.0;
            return format!(
                "{} minute{}",
                number(minutes),
                if minutes == 1.0 { "" } else { "s" }
            );
        }
        if ms % 1000.0 == 0.0 {
            let seconds = ms / 1000.0;
            return format!(
                "{} second{}",
                number(seconds),
                if seconds == 1.0 { "" } else { "s" }
            );
        }
        format!("{}ms", number(ms))
    }

    /// `shownEntryRule(rule, moduleNames, registry.entryRuleKinds)`.
    fn shown_entry_rule(rule: &Value, names: &[(Value, Value)]) -> String {
        let module_rule = rule["kind"].as_str() == Some(MODULE_ENTRY_RULE_KIND);
        let pinned = match rule.get("moduleVersion") {
            Some(version) if module_rule => format!(" v{}", template(version)),
            _ => String::new(),
        };
        let words = match rule.get("message").and_then(Value::as_str) {
            Some(message) if module_rule => format!(
                "{message} (a pass from \"{}\"{pinned})",
                module_named(rule, names)
            ),
            _ => format!("{}{pinned}", entry_rule_words(rule, names)),
        };
        let limit = match rule.get("timeoutMs").and_then(Value::as_f64) {
            Some(ms) if module_rule => format!(", within {}", describe_duration(ms)),
            _ => String::new(),
        };
        let types = match rule.get("types").and_then(Value::as_array) {
            None => String::new(),
            Some(types) => {
                let types: Vec<String> = types.iter().map(template).collect();
                format!(" ({})", types.join(", "))
            }
        };
        format!("{words}{limit}{types}")
    }

    // ── Pipelines elsewhere ─────────────────────────────────────────

    /// `listPipelines(db)`: every live pipeline's id, name and entry step.
    fn live_pipelines(connection: &Connection) -> Read<Vec<(String, Value, bool)>> {
        super::live_pipelines(connection, PipelineScope::Every, false)?
            .into_iter()
            .map(|pipeline| {
                Ok((
                    id_of(&pipeline.id, "pipelines.id")?.unwrap_or_default(),
                    js(&pipeline.name),
                    pipeline.entry_step_id != Sql::Null,
                ))
            })
            .collect()
    }

    /// `handOffTargets`: the other pipelines' steps a route may hand work to, by pipeline.
    fn hand_off_targets(
        connection: &Connection,
        pipeline_id: &str,
        pipeline: Option<&Pipeline>,
        active: Option<&str>,
        live: &[(String, Value, bool)],
    ) -> Read<Value> {
        let Some(pipeline) = pipeline else {
            return Ok(json!([]));
        };
        let entered: HashSet<&str> = live
            .iter()
            .filter(|(_, _, entered)| *entered)
            .map(|(id, _, _)| id.as_str())
            .collect();
        let scope = pipeline.project_id.as_deref().or(active);
        let mut grouped: Vec<(String, Vec<Value>)> = Vec::new();
        for other in super::listed_pipeline_ids(connection, PipelineScope::Project(scope))? {
            if other == pipeline_id {
                continue;
            }
            for step in live_steps(connection, &other)? {
                if !entered.contains(step.pipeline_id.as_str()) || step.off_board {
                    continue;
                }
                match grouped.iter_mut().find(|(id, _)| *id == step.pipeline_id) {
                    Some((_, steps)) => steps.push(step.view),
                    None => grouped.push((step.pipeline_id.clone(), vec![step.view])),
                }
            }
        }
        Ok(Value::Array(
            grouped
                .into_iter()
                .map(|(id, steps)| {
                    let name = live
                        .iter()
                        .rev()
                        .find(|(live_id, _, _)| *live_id == id)
                        .map_or_else(|| json!(id), |(_, name, _)| name.clone());
                    json!({ "pipelineId": id, "pipelineName": name, "steps": steps })
                })
                .collect(),
        ))
    }

    /// The items joined to their type (`selectItems`), each hydrated: its `spec` and its
    /// extensions parsed. `live` keeps only the ones not archived (`listItems`).
    fn item_rows(connection: &Connection, live: bool) -> Read<Vec<(Value, Value, Value)>> {
        let filter = if live {
            " WHERE items.archived_at IS NULL"
        } else {
            ""
        };
        let rows = all(
            connection,
            &format!(
                "SELECT items.id, items.step_id, items.archived_at, items.spec FROM items INNER JOIN item_types ON items.type_id = item_types.id{filter}"
            ),
            &[],
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            json_column(&row[3], "items.spec")?;
            out.push((js(&row[0]), js(&row[1]), js(&row[2])));
        }
        if !out.is_empty() {
            for row in all(
                connection,
                &format!(
                    "SELECT item_extensions.data FROM item_extensions WHERE item_extensions.item_id IN (SELECT items.id FROM items INNER JOIN item_types ON items.type_id = item_types.id{filter})"
                ),
                &[],
            )? {
                json_column(&row[0], "item_extensions.data")?;
            }
        }
        Ok(out)
    }

    /// `listActiveRuns(db).map((run) => run.itemId)`, each run read whole.
    fn active_item_ids(connection: &Connection) -> Read<Vec<Value>> {
        let mut ids = Vec::new();
        for row in all(
            connection,
            "SELECT item_id, result, verification, checks, dispatched_in FROM runs WHERE status IN ('queued', 'running')",
            &[],
        )? {
            for (index, column) in [
                (1, "runs.result"),
                (2, "runs.verification"),
                (3, "runs.checks"),
                (4, "runs.dispatched_in"),
            ] {
                json_column(&row[index], column)?;
            }
            ids.push(js(&row[0]));
        }
        Ok(ids)
    }

    /// `stepOccupancy`: what each step of this pipeline holds, and the routes into it.
    fn step_occupancy(
        connection: &Connection,
        pipeline_id: &str,
        mine: &[String],
        live: &[(String, Value, bool)],
    ) -> Read<Value> {
        let active = active_item_ids(connection)?;
        let mut held: Vec<(String, i64, i64, i64, Vec<Value>)> = Vec::new();
        let entry = |held: &mut Vec<(String, i64, i64, i64, Vec<Value>)>, step: &str| -> usize {
            match held.iter().position(|(id, ..)| id == step) {
                Some(at) => at,
                None => {
                    held.push((step.to_owned(), 0, 0, 0, Vec::new()));
                    held.len() - 1
                }
            }
        };
        for (id, step_id, archived_at) in item_rows(connection, false)? {
            let Some(step) = step_id
                .as_str()
                .filter(|step| mine.iter().any(|it| it == step))
            else {
                continue;
            };
            let at = entry(&mut held, step);
            held[at].1 += 1;
            if active.contains(&id) {
                held[at].2 += 1;
            }
            if !archived_at.is_null() {
                held[at].3 += 1;
            }
        }
        // `listIncomingHandOffs`.
        for row in all(
            connection,
            "SELECT pipeline_id, label, target FROM step_routes WHERE step_routes.pipeline_id <> ?1",
            &[Sql::Text(pipeline_id.into())],
        )? {
            let Some(target) =
                row_text(&row[2]).filter(|target| mine.iter().any(|it| it == target))
            else {
                continue;
            };
            let Some(pipeline_name) = live
                .iter()
                .rev()
                .find(|(id, _, _)| Some(id.as_str()) == row_text(&row[0]))
                .map(|(_, name, _)| name.clone())
            else {
                continue;
            };
            let at = entry(&mut held, target);
            held[at]
                .4
                .push(json!({ "pipelineName": pipeline_name, "label": js(&row[1]) }));
        }
        Ok(Value::Array(
            held.into_iter()
                .map(|(step, items, running, archived, routes_in)| {
                    json!({
                        "stepId": step,
                        "items": items,
                        "running": running,
                        "archived": archived,
                        "routesIn": routes_in,
                    })
                })
                .collect(),
        ))
    }

    fn row_text(value: &Sql) -> Option<&str> {
        match value {
            Sql::Text(text) => Some(text),
            _ => None,
        }
    }

    // ── Workspaces and who waits ────────────────────────────────────

    /// A workspace's kind as JavaScript holds it.
    fn kind_of(workspace: &workspaces::Workspace) -> Value {
        js(&workspace.kind)
    }

    fn fault(fault: workspaces::Fault) -> String {
        fault.0
    }

    /// `projectWorkspaceKind`.
    fn project_workspace_kind(connection: &Connection, project_id: Option<&str>) -> Read<Value> {
        let Some(project_id) = project_id else {
            return Ok(json!(NONE_KIND));
        };
        let list = workspaces::project_workspace_list(connection, project_id).map_err(fault)?;
        Ok(list.first().map_or_else(|| json!(NONE_KIND), kind_of))
    }

    /// `stepWorkspaceKind`.
    fn step_workspace_kind(connection: &Connection, step: &Step, inherited: &Value) -> Read<Value> {
        match step.workspace_id.as_deref() {
            None => Ok(inherited.clone()),
            Some(NONE_KIND) => Ok(json!(NONE_KIND)),
            Some(id) => Ok(workspaces::read_workspace(connection, id)
                .map_err(fault)?
                .map_or_else(|| json!(NONE_KIND), |workspace| kind_of(&workspace))),
        }
    }

    /// `stepVerifications`.
    fn step_verifications(
        connection: &Connection,
        steps: &[&Step],
        inherited: &Value,
    ) -> Read<Value> {
        let people = all(connection, "SELECT id FROM people", &[])?.len();
        let solo = people <= 1;
        let mut out = Vec::with_capacity(steps.len());
        for step in steps {
            let owner = match &step.owner_person_id {
                Some(person) if !solo => all(
                    connection,
                    "SELECT id, name FROM people WHERE id = ?1",
                    &[Sql::Text(person.clone())],
                )?
                .into_iter()
                .next()
                .map(|row| (js(&row[0]), js(&row[1]))),
                _ => None,
            };
            let group = match &step.owner_group_id {
                Some(group) => all(
                    connection,
                    "SELECT id, name FROM groups WHERE id = ?1",
                    &[Sql::Text(group.clone())],
                )?
                .into_iter()
                .next()
                .map(|row| (js(&row[0]), js(&row[1]))),
                None => None,
            };
            let slug = step_workspace_kind(connection, step, inherited)?;
            let kind = match slug.as_str() {
                Some(slug) => registry::verification_of_kind(slug, step.entry_action.as_deref())?,
                None => registry::KindVerification {
                    checks: Vec::new(),
                    verifies_action: false,
                    kind_verifies: false,
                },
            };
            let user = step.is("user");
            let waits_on = group
                .as_ref()
                .or(owner.as_ref())
                .map_or(Value::Null, |(_, name)| name.clone());
            let waits_on_id = group
                .as_ref()
                .or(owner.as_ref())
                .map_or(Value::Null, |(id, _)| id.clone());
            let mut entry = json!({
                "stepId": step.id,
                "checks": if user { Vec::new() } else { kind.checks.clone() },
                "verifiesAction": !user && kind.verifies_action,
                "kindVerifies": !user && kind.kind_verifies,
                "waitsOn": waits_on,
                "waitsOnId": waits_on_id,
            });
            if group.is_some()
                && let Value::Object(fields) = &mut entry
            {
                fields.insert("waitsOnKind".into(), json!("group"));
            }
            out.push(entry);
        }
        Ok(Value::Array(out))
    }

    // ── Versions ────────────────────────────────────────────────────

    /// `pipelines.current_version_id`, read on its own.
    fn current_version_id(connection: &Connection, pipeline_id: &str) -> Read<Value> {
        Ok(all(
            connection,
            "SELECT current_version_id FROM pipelines WHERE id = ?1",
            &[Sql::Text(pipeline_id.into())],
        )?
        .into_iter()
        .next()
        .map_or(Value::Null, |row| js(&row[0])))
    }

    const VERSION_COLUMNS: &str = "id, pipeline_id, number, created_at, created_by, release_notes, steps, routes, entry_rules";

    /// A `pipeline_versions` row as `toVersion` reads it: every JSON column parsed on the way.
    fn version_row(row: &[Sql]) -> Read<[Value; 6]> {
        for (index, column) in [(6, "steps"), (7, "routes"), (8, "entry_rules")] {
            json_column(&row[index], &format!("pipeline_versions.{column}"))?;
        }
        Ok([
            js(&row[0]),
            js(&row[1]),
            js(&row[2]),
            js(&row[3]),
            js(&row[4]),
            js(&row[5]),
        ])
    }

    /// `versionView`: the current version, with its author's name.
    fn version_view(connection: &Connection, current: &Value) -> Read<Value> {
        // `if (!pipeline?.currentVersionId)`: null and the empty string alike.
        let id = match current {
            Value::Null => return Ok(Value::Null),
            Value::String(id) if id.is_empty() => return Ok(Value::Null),
            Value::Number(number) if number.as_f64() == Some(0.0) => return Ok(Value::Null),
            other => other,
        };
        let bound = match id {
            Value::String(text) => Sql::Text(text.clone()),
            Value::Number(number) => number.as_i64().map_or_else(
                || Sql::Real(number.as_f64().unwrap_or(f64::NAN)),
                Sql::Integer,
            ),
            _ => return Ok(Value::Null),
        };
        let Some(row) = all(
            connection,
            &format!("SELECT {VERSION_COLUMNS} FROM pipeline_versions WHERE id = ?1"),
            &[bound],
        )?
        .into_iter()
        .next() else {
            return Ok(Value::Null);
        };
        let [
            id,
            pipeline_id,
            number,
            created_at,
            created_by,
            release_notes,
        ] = version_row(&row)?;
        let created_by_name = match &created_by {
            Value::String(author) => version_author_name(connection, author)?,
            _ => Value::Null,
        };
        Ok(json!({
            "id": id,
            "pipelineId": pipeline_id,
            "number": number,
            "createdAt": created_at,
            "createdBy": created_by,
            "createdByName": created_by_name,
            "releaseNotes": release_notes,
        }))
    }

    /// `projectStaffing(db, { projectId })` (`projects:staffing`, W8 C4a): every agent step of the
    /// project's pipelines, the agent it names and why that agent does not run its work, if it
    /// does not.
    pub(crate) fn project_staffing(connection: &Connection, project_id: &str) -> Read<Value> {
        let agents = agents(connection)?;
        let pipelines = crate::core::repo::pipelines::list_pipelines(
            connection,
            Some(&json!(project_id)),
            false,
        )
        .map_err(|error| error.to_string())?;
        let mut rows = Vec::new();
        for pipeline in &pipelines {
            let pipeline_id = pipeline["id"].as_str().unwrap_or_default();
            for step in live_steps(connection, pipeline_id)? {
                if !step.is("agent") {
                    continue;
                }
                let agent = step_agent(&agents, &step);
                let problem = step_agent_problem(&agents, &step, pipeline["projectId"].as_str())
                    .or_else(|| {
                        let agent = agent?;
                        let elsewhere = !agent.project_id.is_null()
                            && agent.project_id.as_str() != Some(project_id);
                        elsewhere.then(|| {
                            format!(
                                "{} works for another project, so it does not run this project's work.",
                                template(&agent.name)
                            )
                        })
                    });
                rows.push(json!({
                    "stepId": step.id,
                    "stepName": step.name,
                    "pipelineId": pipeline["id"],
                    "pipelineName": pipeline["name"],
                    "version": null,
                    "agent": agent.map(|agent| json!({
                        "id": agent.id,
                        "name": agent.name,
                        "role": agent.role,
                        "provider": agent.provider,
                        "model": agent.model,
                        "projectId": agent.project_id,
                    })),
                    "problem": problem,
                }));
            }
        }
        Ok(json!({ "steps": rows }))
    }

    /// `versionAuthorName`.
    pub(crate) fn version_author_name(connection: &Connection, author: &str) -> Read<Value> {
        if let Some(named) = author.strip_prefix(MODULE_AUTHOR_PREFIX) {
            let (slug, version) = match named.rfind('@') {
                None | Some(0) => (named, None),
                Some(at) => {
                    let number = items::js_text_number(&named[at + 1..]);
                    let whole = number.is_finite() && number.fract() == 0.0 && number > 0.0;
                    (&named[..at], whole.then_some(number))
                }
            };
            let name = all(
                connection,
                "SELECT name, manifest FROM modules WHERE slug = ?1 LIMIT 1",
                &[Sql::Text(slug.into())],
            )?
            .into_iter()
            .next()
            .map(|row| {
                json_column(&row[1], "modules.manifest")?;
                Ok::<_, String>(js(&row[0]))
            })
            .transpose()?
            .filter(|name| !name.is_null())
            .map_or_else(|| slug.to_owned(), |name| template(&name));
            return Ok(json!(match version {
                None => format!("a {name} update"),
                Some(number) => format!("the {name} v{} update", super::js_number(number)),
            }));
        }
        if let Some(named) = author.strip_prefix(TEMPLATE_AUTHOR_PREFIX) {
            return Ok(json!(match named.rfind('@') {
                None | Some(0) => "a template update".to_owned(),
                Some(at) => format!("the {} {} template update", &named[..at], &named[at + 1..]),
            }));
        }
        Ok(all(
            connection,
            "SELECT name FROM people WHERE id = ?1",
            &[Sql::Text(author.into())],
        )?
        .into_iter()
        .next()
        .map_or(Value::Null, |row| js(&row[0])))
    }

    /// `itemsOnOlderVersions`: each older version still holding live items, newest first.
    fn finishing_on(connection: &Connection, pipeline_id: &str, current: &Value) -> Read<Value> {
        let counts = all(
            connection,
            "SELECT pipeline_version_id, count(*) FROM items WHERE (pipeline_id = ?1 AND archived_at IS NULL) GROUP BY pipeline_version_id",
            &[Sql::Text(pipeline_id.into())],
        )?;
        let mut numbers: Vec<(Value, Value)> = Vec::new();
        for row in all(
            connection,
            &format!(
                "SELECT {VERSION_COLUMNS} FROM pipeline_versions WHERE pipeline_id = ?1 ORDER BY number ASC"
            ),
            &[Sql::Text(pipeline_id.into())],
        )? {
            let [id, _, number, ..] = version_row(&row)?;
            match numbers.iter_mut().find(|(known, _)| *known == id) {
                Some(entry) => entry.1 = number,
                None => numbers.push((id, number)),
            }
        }
        let mut older: Vec<(f64, Value, Value)> = Vec::new();
        for row in counts {
            let version = js(&row[0]);
            if version.is_null() || version == *current {
                continue;
            }
            let Some((_, number)) = numbers.iter().find(|(id, _)| *id == version) else {
                continue;
            };
            older.push((
                number.as_f64().unwrap_or(f64::NAN),
                number.clone(),
                js(&row[1]),
            ));
        }
        older.sort_by(|a, b| {
            let difference = b.0 - a.0;
            if difference > 0.0 {
                std::cmp::Ordering::Greater
            } else if difference < 0.0 {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        });
        Ok(Value::Array(
            older
                .into_iter()
                .map(|(_, number, items)| json!({ "number": number, "items": items }))
                .collect(),
        ))
    }

    /// `ghostColumns`.
    fn ghost_columns(connection: &Connection, pipeline_id: &str) -> Read<Value> {
        let live: Vec<Value> = item_rows(connection, true)?
            .into_iter()
            .map(|(_, step_id, _)| step_id)
            .filter(|step_id| !step_id.is_null())
            .collect();
        let mut ghosts = Vec::new();
        for (step, version) in retired_steps(connection, pipeline_id)? {
            let holding = live
                .iter()
                .filter(|step_id| step_id.as_str() == Some(step.id.as_str()))
                .count();
            if holding > 0 {
                ghosts.push(json!({
                    "stepId": step.id,
                    "name": step.name,
                    "version": version,
                    "holding": holding,
                }));
            }
        }
        Ok(Value::Array(ghosts))
    }

    /// `pipelineHasWebhookEntry`: the pipeline's live jobs, each read as `toJob` reads it.
    fn webhook_entry(connection: &Connection, pipeline_id: &str) -> Read<bool> {
        let mut entry = false;
        for row in all(
            connection,
            "SELECT trigger, template FROM jobs WHERE (jobs.pipeline_id = ?1 AND jobs.deleted_at IS NULL)",
            &[Sql::Text(pipeline_id.into())],
        )? {
            let trigger = jobs::parse_trigger(&json_column(&row[0], "jobs.trigger")?)
                .ok_or("ZodError: a job trigger JobTriggerSchema refuses")?;
            let template = json_column(&row[1], "jobs.template")?;
            if !template.is_null() && jobs::parse_template(&template).is_none() {
                return Err("ZodError: a job template JobTemplateSchema refuses".into());
            }
            entry |= trigger["kind"] == "webhook";
        }
        Ok(entry)
    }

    // ── What reaches outside EO ─────────────────────────────────────

    /// `isDeliverableMcpServer`'s `reservedMcpServerName(name) === null`: EO's own names, and
    /// what `Object.prototype` answers for a lower-cased one.
    fn reserved_server_name(name: &str) -> bool {
        let key = super::super::js_trim(name).to_lowercase();
        ["eo", "repo", "eo_admin", "constructor", "__proto__"].contains(&key.as_str())
    }

    /// `ConnectorSetupSchema.safeParse(value)`, and whether what it reads says `sideEffects`.
    fn connector_side_effects(value: &Value) -> bool {
        let Some(setup) = value.as_object() else {
            return false;
        };
        let strings = |value: Option<&Value>, default: bool| match value {
            None => default,
            Some(Value::Array(items)) => items.iter().all(Value::is_string),
            Some(_) => false,
        };
        let string = |value: Option<&Value>| matches!(value, Some(Value::String(_)));
        let oauth = match setup.get("oauth") {
            None | Some(Value::Null) => true,
            Some(Value::Object(oauth)) => {
                ["authorizeUrl", "tokenUrl", "clientId", "tokenSecretName"]
                    .iter()
                    .all(|key| string(oauth.get(*key)))
                    && strings(oauth.get("scopes"), true)
            }
            Some(_) => false,
        };
        let side_effects = match setup.get("sideEffects") {
            None => Some(false),
            Some(Value::Bool(flag)) => Some(*flag),
            Some(_) => None,
        };
        string(setup.get("label"))
            && setup
                .get("kind")
                .and_then(Value::as_str)
                .is_some_and(|kind| ["token", "oauth", "none"].contains(&kind))
            && strings(setup.get("secretNames"), true)
            && oauth
            && side_effects == Some(true)
    }

    /// `sideEffectingServersByStep`: the servers an agent step's agent can reach that change
    /// something outside EO, by step.
    fn side_effecting_servers(
        connection: &Connection,
        steps: &[&Step],
        agents: &[Agent],
    ) -> Read<HashMap<String, Vec<String>>> {
        // `listMcpServers(db)`, each read as `toServer` reads it.
        let servers = all(
            connection,
            "SELECT id, name, enabled, archived_at, args, headers, env_names, connector FROM mcp_servers ORDER BY name ASC",
            &[],
        )?;
        let mut sending: Vec<(String, String)> = Vec::new();
        for row in &servers {
            for (index, column) in [
                (4, "mcp_servers.args"),
                (5, "mcp_servers.headers"),
                (6, "mcp_servers.env_names"),
            ] {
                json_column(&row[index], column)?;
            }
            let connector = json_column(&row[7], "mcp_servers.connector")?;
            let (Sql::Text(id), Sql::Text(name)) = (&row[0], &row[1]) else {
                continue;
            };
            if !items::js_bool(&row[2]) || row[3] != Sql::Null || reserved_server_name(name) {
                continue;
            }
            let side_effects = match registry::pack_connector(name) {
                Some(pack) => pack.side_effects == Some(true),
                None => connector_side_effects(&connector),
            };
            if side_effects {
                sending.push((id.clone(), name.clone()));
            }
        }
        if sending.is_empty() {
            return Ok(HashMap::new());
        }
        // `listAgentAttachments(db)`: every server and skill read, and each agent's servers.
        for row in all(
            connection,
            "SELECT files FROM skills ORDER BY slug ASC",
            &[],
        )? {
            json_column(&row[0], "skills.files")?;
        }
        let attached = all(
            connection,
            "SELECT agent_id, server_id FROM agent_mcp_servers",
            &[],
        )?;
        let mut by_step = HashMap::new();
        for step in steps {
            let Some(agent) = step_agent(agents, step) else {
                continue;
            };
            if !agent.enabled || !agent.archived_at.is_null() {
                continue;
            }
            match &agent.config {
                Value::Null => return Err("TypeError: the agent's config is null".into()),
                Value::Object(config)
                    if config.get(PREVIEW_AGENT_KEY) == Some(&Value::Bool(true)) =>
                {
                    continue;
                }
                _ => {}
            }
            let mut names: Vec<String> = Vec::new();
            for row in &attached {
                if js(&row[0]) != agent.id {
                    continue;
                }
                let server = js(&row[1]);
                if let Some((_, name)) = sending.iter().find(|(id, _)| server.as_str() == Some(id))
                    && !names.contains(name)
                {
                    names.push(name.clone());
                }
            }
            if names.is_empty() {
                continue;
            }
            names.sort_by(|a, b| super::super::js::utf16_cmp(a, b));
            by_step.insert(step.id.clone(), names);
        }
        Ok(by_step)
    }

    /// `outsideReachByStep` (`webhookReach` for each step).
    fn outside_reach(
        steps: &[&Step],
        modules: &[Module],
        servers: &HashMap<String, Vec<String>>,
    ) -> Value {
        let mut reach = Map::new();
        for step in steps {
            let found = if servers.get(&step.id).is_some_and(|names| !names.is_empty()) {
                Some("sends")
            } else if step.is("builtin") {
                registry::builtin_has_side_effects(step.entry_action.as_deref()).then_some("sends")
            } else if step.is("module")
                && let Some(action) = step.entry_action.as_deref()
            {
                let manifest = modules
                    .iter()
                    .rev()
                    .find(|module| module.id.as_str() == Some(action))
                    .map(|module| &module.manifest);
                match manifest {
                    Some(manifest) if manifest.get("sideEffects") == Some(&Value::Bool(true)) => {
                        Some("sends")
                    }
                    Some(manifest)
                        if manifest.get("needs").and_then(|needs| needs.get("create"))
                            == Some(&Value::Bool(true)) =>
                    {
                        Some("creates")
                    }
                    _ => None,
                }
            } else {
                None
            };
            if let Some(found) = found {
                reach.insert(step.id.clone(), json!(found));
            }
        }
        Value::Object(reach)
    }

    // ── The answer ──────────────────────────────────────────────────

    /// `listPipelineStepViews`, before its answer is held to the response schema.
    pub(super) fn list(connection: &Connection, pipeline_id: &str) -> Read<Value> {
        let steps = live_steps(connection, pipeline_id)?;
        let on_board: Vec<&Step> = steps.iter().filter(|step| !step.off_board).collect();
        let pipeline = get_pipeline(connection, pipeline_id)?;
        let active = items::active_project_id(connection)?;
        let own_project = pipeline
            .as_ref()
            .and_then(|pipeline| pipeline.project_id.clone());
        let project_id = own_project.clone().or_else(|| active.clone());
        let inherited = project_workspace_kind(connection, project_id.as_deref())?;
        let modules = modules(connection)?;
        let module_names: Vec<(Value, Value)> = modules
            .iter()
            .map(|module| (module.id.clone(), module.name.clone()))
            .collect();
        let agents = agents(connection)?;

        let mut step_agents = Map::new();
        for step in &on_board {
            if !step.is("agent") {
                continue;
            }
            let agent = step_agent(&agents, step);
            let field =
                |pick: fn(&Agent) -> &Value| agent.map_or(Value::Null, |agent| pick(agent).clone());
            step_agents.insert(
                step.id.clone(),
                json!({
                    "name": field(|agent| &agent.name),
                    "kind": field(|agent| &agent.role),
                    "provider": field(|agent| &agent.provider),
                    "model": field(|agent| &agent.model),
                    "problem": step_agent_problem(&agents, step, own_project.as_deref()),
                }),
            );
        }

        let (pipeline_name, entry_rules) = match &pipeline {
            Some(pipeline) => (template(&pipeline.name), pipeline.entry_rules.clone()),
            None => (String::new(), Vec::new()),
        };
        let entry_sentence = if entry_rules.is_empty() {
            Value::Null
        } else {
            let words: Vec<String> = entry_rules
                .iter()
                .map(|rule| entry_rule_words(rule, &module_names))
                .collect();
            json!(format!(
                "\"{pipeline_name}\" needs these before work can enter it: {}.",
                words.join(", ")
            ))
        };
        let entry_rule_lines: Vec<String> = entry_rules
            .iter()
            .map(|rule| shown_entry_rule(rule, &module_names))
            .collect();

        let routes: Vec<Value> = all(
            connection,
            "SELECT id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit FROM step_routes WHERE step_routes.pipeline_id = ?1 ORDER BY step_routes.position ASC",
            &[Sql::Text(pipeline_id.into())],
        )?
        .iter()
        .map(|row| {
            json!({
                "id": js(&row[0]),
                "pipelineId": js(&row[1]),
                "fromStepId": js(&row[2]),
                "resultKey": js(&row[3]),
                "label": js(&row[4]),
                "tone": js(&row[5]),
                "target": js(&row[6]),
                "position": js(&row[7]),
                "traversalLimit": js(&row[8]),
            })
        })
        .collect();

        let workspace_views = match project_id.as_deref() {
            None => Vec::new(),
            Some(project_id) => {
                let list =
                    workspaces::project_workspace_list(connection, project_id).map_err(fault)?;
                list.iter()
                    .map(|workspace| workspaces::workspace_view(connection, workspace))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(fault)?
            }
        };
        let verification = step_verifications(connection, &on_board, &inherited)?;
        let live = live_pipelines(connection)?;
        let elsewhere = hand_off_targets(
            connection,
            pipeline_id,
            pipeline.as_ref(),
            active.as_deref(),
            &live,
        )?;
        let mine: Vec<String> = steps.iter().map(|step| step.id.clone()).collect();
        let holds = step_occupancy(connection, pipeline_id, &mine, &live)?;
        let current = current_version_id(connection, pipeline_id)?;
        let version = version_view(connection, &current)?;
        let finishing = finishing_on(connection, pipeline_id, &current)?;
        let ghosts = ghost_columns(connection, pipeline_id)?;
        let entry = webhook_entry(connection, pipeline_id)?;

        // `registryForProject(db, projectId)`: the rows it reads, read as it reads them.
        knowledge::defined_actions(connection)?;
        knowledge::item_types_for(connection, project_id.as_deref())?;
        knowledge::action_settings(connection)?;
        let servers = side_effecting_servers(connection, &on_board, &agents)?;
        let reach = outside_reach(&on_board, &modules, &servers);

        Ok(json!({
            "steps": on_board.iter().map(|step| step.view.clone()).collect::<Vec<_>>(),
            "stepAgents": step_agents,
            "pipelineProjectId": own_project,
            "entryStepId": pipeline.as_ref().map_or(Value::Null, |pipeline| pipeline.entry_step_id.clone()),
            "entryRules": entry_rules,
            "entrySentence": entry_sentence,
            "entryRuleLines": entry_rule_lines,
            "routes": routes,
            "workspaceKind": inherited,
            "workspaces": workspace_views,
            "verification": verification,
            "elsewhere": elsewhere,
            "holds": holds,
            "version": version,
            "finishingOn": finishing,
            "ghosts": ghosts,
            "webhook": {
                "entry": entry,
                "unattended": pipeline.as_ref().is_some_and(|pipeline| pipeline.webhook_unattended),
            },
            "outsideReach": reach,
        }))
    }

    // ── The response schema ─────────────────────────────────────────

    fn string(value: &Value) -> bool {
        value.is_string()
    }

    fn string_or_null(value: &Value) -> bool {
        value.is_string() || value.is_null()
    }

    /// `z.number()`: finite.
    fn number(value: &Value) -> bool {
        value.as_f64().is_some_and(f64::is_finite)
    }

    /// `z.number().int()`: a safe integer.
    fn int(value: &Value) -> bool {
        value
            .as_f64()
            .is_some_and(|number| number.fract() == 0.0 && number.abs() <= MAX_SAFE)
    }

    fn positive_int(value: &Value) -> bool {
        int(value) && value.as_f64().is_some_and(|number| number > 0.0)
    }

    fn all_of(value: &Value, check: impl Fn(&Value) -> bool) -> bool {
        value
            .as_array()
            .is_some_and(|items| items.iter().all(check))
    }

    /// `PipelineStepViewSchema`: what can be out of shape is what `toStep` takes off the row
    /// unparsed.
    fn step_view(view: &Value) -> bool {
        let watch = &view["watch"];
        let watch_ok = watch.is_null()
            || (number(&watch["everyMinutes"]) && number(&watch["giveUpAfterHours"]));
        string(&view["id"])
            && string(&view["pipelineId"])
            && number(&view["position"])
            && string(&view["name"])
            && view["type"]
                .as_str()
                .is_some_and(|kind| ["agent", "user", "builtin", "module"].contains(&kind))
            && string_or_null(&view["agentId"])
            && string_or_null(&view["entryAction"])
            && string_or_null(&view["instructionsSummary"])
            && string_or_null(&view["workspaceId"])
            && (view["timeoutMs"].is_null() || positive_int(&view["timeoutMs"]))
            && watch_ok
            && (view["moduleVersion"].is_null() || positive_int(&view["moduleVersion"]))
    }

    /// `StepRouteViewSchema`.
    fn route_view(route: &Value) -> bool {
        [
            "id",
            "pipelineId",
            "fromStepId",
            "resultKey",
            "label",
            "target",
        ]
        .iter()
        .all(|key| string(&route[*key]))
            && route["tone"]
                .as_str()
                .is_some_and(|tone| ["success", "warning", "info", "danger"].contains(&tone))
            && number(&route["position"])
            && (route["traversalLimit"].is_null()
                || (int(&route["traversalLimit"])
                    && route["traversalLimit"].as_f64().is_some_and(|it| it >= 1.0)))
    }

    /// The contract's response schema for `pipelineSteps:list`, over what the handler built.
    fn holds_to_schema(answer: &Value) -> bool {
        let agents_ok = answer["stepAgents"].as_object().is_some_and(|agents| {
            agents.values().all(|agent| {
                ["name", "kind", "provider", "model", "problem"]
                    .iter()
                    .all(|key| string_or_null(&agent[*key]))
            })
        });
        let elsewhere_ok = all_of(&answer["elsewhere"], |target| {
            string(&target["pipelineId"])
                && string(&target["pipelineName"])
                && all_of(&target["steps"], step_view)
        });
        let holds_ok = all_of(&answer["holds"], |hold| {
            all_of(&hold["routesIn"], |route| {
                string(&route["pipelineName"]) && string(&route["label"])
            })
        });
        let verification_ok = all_of(&answer["verification"], |entry| {
            string_or_null(&entry["waitsOn"]) && string_or_null(&entry["waitsOnId"])
        });
        let version = &answer["version"];
        let version_ok = version.is_null()
            || (string(&version["id"])
                && string(&version["pipelineId"])
                && positive_int(&version["number"])
                && number(&version["createdAt"])
                && string_or_null(&version["createdBy"])
                && string_or_null(&version["createdByName"])
                && string_or_null(&version["releaseNotes"]));
        let finishing_ok = all_of(&answer["finishingOn"], |older| {
            positive_int(&older["number"]) && positive_int(&older["items"])
        });
        let ghosts_ok = all_of(&answer["ghosts"], |ghost| {
            string(&ghost["name"]) && positive_int(&ghost["version"])
        });
        all_of(&answer["steps"], step_view)
            && agents_ok
            && all_of(&answer["routes"], route_view)
            && string_or_null(&answer["entryStepId"])
            && string(&answer["workspaceKind"])
            && elsewhere_ok
            && holds_ok
            && verification_ok
            && version_ok
            && finishing_ok
            && ghosts_ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_string_as_javascript_numbers_it() {
        for (text, number) in [
            ("1", Some(1.0)),
            (" 1 ", Some(1.0)),
            ("", Some(0.0)),
            ("0x1", Some(1.0)),
            ("1e0", Some(1.0)),
            ("+1.", Some(1.0)),
            (".5", Some(0.5)),
            ("yes", None),
            ("1x", None),
            ("inf", None),
            ("-Infinity", Some(f64::NEG_INFINITY)),
        ] {
            assert_eq!(string_to_number(text), number, "{text:?}");
        }
    }

    #[test]
    fn writes_numbers_as_json_stringify_does() {
        assert_eq!(js_number(2.0), json!(2));
        assert_eq!(js_number(-0.0), json!(0));
        assert_eq!(js_number(1.5), json!(1.5));
        assert_eq!(js_number(-3.0), json!(-3));
        assert_eq!(js_number(1e21), json!(1e21));
    }

    #[test]
    fn holds_names_to_the_manifest_pattern() {
        assert!(env_name("FLY_API_TOKEN"));
        assert!(env_name("_x1"));
        assert!(!env_name("1X"));
        assert!(!env_name("FLY-API"));
        assert!(!env_name(""));
    }

    #[test]
    fn orders_names_as_locale_compare_does() {
        let mut names = vec![
            "beta",
            "Beta",
            "alpha",
            "_under",
            "10 things",
            "2 things",
            "Zeta",
        ];
        names.sort_by(|a, b| collate(a, b));
        assert_eq!(
            names,
            [
                "_under",
                "10 things",
                "2 things",
                "alpha",
                "beta",
                "Beta",
                "Zeta"
            ]
        );
    }
}
