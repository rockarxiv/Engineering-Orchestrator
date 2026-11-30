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
//!
//! Left with the backend:
//!
//! - `pipelineSteps:list` — the second fold it read is built in Rust now beside the registry
//!   (`super::registry::verification_of_kind`: the workspace kinds the packs install, held to
//!   `verificationOfKind` by `ported-registry-kinds.json`), but three parts of its answer are
//!   still not the database's. `workspaces` is each pickable workspace through `workspaceView`,
//!   whose `problem` stats the file system for every git and folder workspace
//!   (`repositoryReadProblem`, `folderPathProblem`: `statSync`) — nearly every pipeline a
//!   project configures, so a `with_partial` port would answer almost nothing. `outsideReach`
//!   asks a third fold held in the backend's memory, the connectors the packs install
//!   (`packConnectors()` in `sideEffectingServersByStep`), beside each step agent's MCP servers
//!   and every module's manifest at its pinned version (`outsideReachByStep`, `moduleAtPin`).
//!   And `webhook.entry` reads the pipeline's jobs through `JobTriggerSchema`, which `jobs.rs`
//!   holds and this group does not. The rest (`stepAgentProblem`, the entry rules' words, the
//!   hand-offs, holds, version, ghosts) is pure but waits on those.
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

pub fn register(router: Router, store: Arc<Store>) -> Router {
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
fn check_module_version(payload: Option<&Value>) -> Result<(String, f64), Vec<String>> {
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
