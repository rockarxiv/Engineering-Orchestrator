//! The pipeline writes a template update makes (`pipelineStepsRepo.ts`, `pipelineVersionsRepo.ts`):
//! `replacePipelineGraph` as a template update calls it — every step field the update carries,
//! a version filed with its author and release notes, and the versions beyond what is kept
//! pruned — `createPipeline`, and `bindRestingItemsToCurrentVersion`.
//!
//! Each runs on the connection of the write it is part of, as the TypeScript's run inside the
//! caller's `db.transaction`; ids come from the writer's [`Ids`], `Date.now()` from its clock.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::ids::Ids;
use crate::core::jobs::versions::{
    Version, create_pipeline_version, ensure_current_version, live_snapshot, stored_snapshot,
};
use crate::core::repo::pipelines::list_steps_for_pipeline;
use crate::core::store::sql::{all, bind, bound, first, js, json_column, json_text};
use crate::ported::write::Writer;

type R<T> = rusqlite::Result<T>;

/// `DEFAULT_WORKSPACE_MODE`.
const DEFAULT_WORKSPACE_MODE: &str = "isolated";
/// `MODULE_ENTRY_RULE_KIND`.
const MODULE_ENTRY_RULE_KIND: &str = "module";
/// `PIPELINE_VERSIONS_TO_KEEP_KEY`.
const PIPELINE_VERSIONS_TO_KEEP_KEY: &str = "pipelines.versionsToKeep";
/// `DEFAULT_PIPELINE_VERSIONS_TO_KEEP`.
const DEFAULT_PIPELINE_VERSIONS_TO_KEEP: i64 = 20;

/// The writer's ids, as the version functions take them.
pub(super) struct Minted<'a>(pub &'a Writer);

impl Ids for Minted<'_> {
    fn new_id(&self) -> String {
        self.0.new_id()
    }
}

/// A throw inside a write.
pub(super) fn broken(message: impl Into<String>) -> rusqlite::Error {
    crate::core::store::refuse(message)
}

/// `value ?? fallback` for a field of a JavaScript object: missing and `null` both fall back.
fn or<'v>(fields: &'v Map<String, Value>, key: &str, fallback: &'v Value) -> &'v Value {
    match fields.get(key) {
        None | Some(Value::Null) => fallback,
        Some(value) => value,
    }
}

/// A step holding items, which a replacement would remove (`StepHoldingItems`).
#[derive(Debug, Clone)]
pub struct Holding {
    pub step_id: String,
    pub step_name: String,
    pub count: i64,
    /// How many of them are archived (`count(items.archivedAt)`).
    pub archived: i64,
}

impl Holding {
    /// `stepHoldsItemsMessage(hold)`.
    pub fn message(&self) -> String {
        let lead = if self.count == 1 {
            format!(
                "{} has 1 item on it. Move it before removing the step.",
                self.step_name
            )
        } else {
            format!(
                "{} has {} items on it. Move them before removing the step.",
                self.step_name, self.count
            )
        };
        if self.archived == 0 {
            return lead;
        }
        if self.archived == self.count {
            return if self.count == 1 {
                format!("{lead} It is archived — restore it first.")
            } else {
                format!("{lead} All of them are archived — restore them first.")
            };
        }
        if self.archived == 1 {
            format!("{lead} 1 of them is archived — restore it first.")
        } else {
            format!(
                "{lead} {} of them are archived — restore them first.",
                self.archived
            )
        }
    }

    /// The problem a save is refused with (`{ severity, stateId, message, holdsItems }`).
    pub fn problem(&self) -> Value {
        json!({
            "severity": "error",
            "stateId": self.step_id,
            "message": self.message(),
            "holdsItems": {
                "stepId": self.step_id,
                "stepName": self.step_name,
                "count": self.count,
                "archived": self.archived,
            },
        })
    }
}

/// `ReplacePipelineGraphOptions` as a template update passes them. `None` is `undefined`.
#[derive(Default)]
pub struct GraphOptions {
    pub entry_step_id: Option<Value>,
    pub entry_rules: Option<Vec<Value>>,
    pub created_by: Option<String>,
    pub release_notes: Option<String>,
}

/// `defaultModuleVersion`: the module's newest approved version, else its newest, else null.
fn default_module_version(connection: &Connection, module_id: &str) -> R<Value> {
    let rows = all(
        connection,
        "SELECT number, approved_at FROM module_versions WHERE module_id = ?1 ORDER BY number ASC",
        &[bound(module_id)],
    )?;
    let chosen = rows
        .iter()
        .rev()
        .find(|row| row[1] != Sql::Null)
        .or_else(|| rows.last());
    Ok(chosen.map_or(Value::Null, |row| js(&row[0])))
}

/// `stepModuleVersion(db, step)`.
pub(crate) fn step_module_version(connection: &Connection, step: &Map<String, Value>) -> R<Value> {
    let kind = step.get("type").and_then(Value::as_str).unwrap_or("agent");
    let Some(Value::String(module)) = step.get("entryAction") else {
        return Ok(Value::Null);
    };
    if kind != "module" {
        return Ok(Value::Null);
    }
    match step.get("moduleVersion") {
        None | Some(Value::Null) => default_module_version(connection, module),
        Some(pinned) => Ok(pinned.clone()),
    }
}

/// `pinEntryRules`: each module rule that names no version pinned to `defaultModuleVersion`.
pub(crate) fn pin_entry_rules(connection: &Connection, rules: &[Value]) -> R<Vec<Value>> {
    let mut pinned = Vec::with_capacity(rules.len());
    for rule in rules {
        let mut rule = rule.clone();
        if let Value::Object(fields) = &mut rule
            && fields.get("kind").and_then(Value::as_str) == Some(MODULE_ENTRY_RULE_KIND)
            && !fields.contains_key("moduleVersion")
            && let Some(Value::String(module)) = fields.get("module").cloned()
        {
            let version = default_module_version(connection, &module)?;
            if version != Value::Null {
                fields.insert("moduleVersion".to_owned(), version);
            }
        }
        pinned.push(rule);
    }
    Ok(pinned)
}

/// `watchColumns(watch)`.
fn watch_columns(watch: &Value) -> [Sql; 3] {
    let field = |key: &str| watch.get(key).map_or(Sql::Null, bind);
    [
        field("everyMinutes"),
        field("giveUpAfterHours"),
        Sql::Integer(i64::from(
            watch.get("neverGivesUp") == Some(&Value::Bool(true)),
        )),
    ]
}

/// `createPipelineVersion(db, pipelineId, createdBy, releaseNotes)`.
pub(super) fn create_version(
    connection: &Connection,
    writer: &Writer,
    pipeline_id: &str,
    created_by: Option<&str>,
    release_notes: Option<&str>,
) -> R<Version> {
    let version = create_pipeline_version(connection, &Minted(writer), writer.now(), pipeline_id)?;
    let text = |value: Option<&str>| value.map_or(Sql::Null, bound);
    connection.execute(
        "UPDATE pipeline_versions SET created_by = ?2, release_notes = ?3 WHERE id = ?1",
        rusqlite::params![version.id, text(created_by), text(release_notes)],
    )?;
    Ok(version)
}

/// `catchUpCurrentVersion(db, pipelineId)`.
fn catch_up_current_version(
    connection: &Connection,
    writer: &Writer,
    pipeline_id: &str,
) -> R<Option<Version>> {
    let Some(current) =
        ensure_current_version(connection, &Minted(writer), writer.now(), pipeline_id)?
    else {
        return Ok(None);
    };
    let Some(stored) = stored_snapshot(connection, &current.id)? else {
        return Ok(Some(current));
    };
    let live = live_snapshot(connection, pipeline_id)?;
    if crate::ported::pipelines_writes::same_graph(&stored, &live) {
        return Ok(Some(current));
    }
    let caught_up = create_version(connection, writer, pipeline_id, None, None)?;
    connection.execute(
        "UPDATE items SET pipeline_version_id = ?1, updated_at = ?2 WHERE pipeline_id = ?3 AND pipeline_version_id = ?4",
        rusqlite::params![caught_up.id, writer.now(), pipeline_id, current.id],
    )?;
    Ok(Some(caught_up))
}

/// `replacePipelineGraph(db, pipelineId, steps, routes, options)`: the version it filed, or the
/// steps that hold items and would be removed.
pub fn replace_pipeline_graph(
    connection: &Connection,
    writer: &Writer,
    pipeline_id: &str,
    steps: &[Map<String, Value>],
    routes: &[Map<String, Value>],
    options: &GraphOptions,
) -> R<Result<Value, Vec<Holding>>> {
    replace_pipeline_graph_filing(
        connection,
        writer,
        pipeline_id,
        steps,
        routes,
        options,
        true,
    )
}

/// [`replace_pipeline_graph`] with `fileVersion` said (W8 C4a): `false` is a diverged copy's
/// save, which files no version (EO-331) and answers with the one the pipeline is on.
pub fn replace_pipeline_graph_filing(
    connection: &Connection,
    writer: &Writer,
    pipeline_id: &str,
    steps: &[Map<String, Value>],
    routes: &[Map<String, Value>],
    options: &GraphOptions,
    file_version: bool,
) -> R<Result<Value, Vec<Holding>>> {
    let mut outgoing =
        ensure_current_version(connection, &Minted(writer), writer.now(), pipeline_id)?;
    let existing: Vec<(String, Sql, Sql)> = all(
        connection,
        "SELECT id, name, retired_version FROM pipeline_steps WHERE pipeline_steps.pipeline_id = ?1",
        &[bound(pipeline_id)],
    )?
    .into_iter()
    .map(|row| {
        let mut row = row.into_iter();
        let id = match row.next() {
            Some(Sql::Text(id)) => id,
            _ => String::new(),
        };
        (id, row.next().unwrap_or(Sql::Null), row.next().unwrap_or(Sql::Null))
    })
    .collect();

    // `new Map(steps.map((step) => [step.id ?? uuidv7(), step]))`: first position, last value.
    let mut incoming: Vec<(String, &Map<String, Value>)> = Vec::new();
    for step in steps {
        let id = match step.get("id") {
            Some(Value::String(id)) => id.clone(),
            _ => writer.new_id(),
        };
        match incoming.iter_mut().find(|(known, _)| *known == id) {
            Some(entry) => entry.1 = step,
            None => incoming.push((id, step)),
        }
    }
    let removed: Vec<String> = existing
        .iter()
        .filter(|(id, _, retired)| {
            *retired == Sql::Null && !incoming.iter().any(|(known, _)| known == id)
        })
        .map(|(id, _, _)| id.clone())
        .collect();

    if !removed.is_empty() {
        let params: Vec<Sql> = removed.iter().map(|id| bound(id)).collect();
        let holding: Vec<Holding> = all(
            connection,
            &format!(
                "SELECT step_id, count(*), count(archived_at) FROM items WHERE items.step_id IN {} GROUP BY items.step_id",
                crate::core::store::sql::marks(1, removed.len())
            ),
            &params,
        )?
        .into_iter()
        .filter_map(|row| {
            let Sql::Text(step_id) = &row[0] else {
                return None;
            };
            let count = match row[1] {
                Sql::Integer(count) => count,
                _ => 0,
            };
            let archived = match row[2] {
                Sql::Integer(archived) => archived,
                _ => 0,
            };
            if count == 0 {
                return None;
            }
            let step_name = existing
                .iter()
                .find(|(id, _, _)| id == step_id)
                .and_then(|(_, name, _)| crate::core::store::sql::text(name))
                .unwrap_or_else(|| step_id.clone());
            Some(Holding {
                step_id: step_id.clone(),
                step_name,
                count,
                archived,
            })
        })
        .collect();
        if !holding.is_empty() {
            return Ok(Err(holding));
        }
    }

    if file_version
        && let Some(caught_up) = catch_up_current_version(connection, writer, pipeline_id)?
    {
        outgoing = Some(caught_up);
    }

    let limits: Vec<(Sql, Sql, Sql)> = all(
        connection,
        "SELECT from_step_id, result_key, traversal_limit FROM step_routes WHERE step_routes.pipeline_id = ?1",
        &[bound(pipeline_id)],
    )?
    .into_iter()
    .map(|row| (row[0].clone(), row[1].clone(), row[2].clone()))
    .collect();
    connection.execute(
        "DELETE FROM step_routes WHERE step_routes.pipeline_id = ?1",
        [pipeline_id],
    )?;

    if !removed.is_empty() {
        let retired = outgoing
            .as_ref()
            .map_or(Sql::Integer(1), |version| version.number.clone());
        let mut params = vec![retired];
        params.extend(removed.iter().map(|id| bound(id)));
        connection.execute(
            &format!(
                "UPDATE pipeline_steps SET retired_version = ?1 WHERE pipeline_steps.id IN {}",
                crate::core::store::sql::marks(2, removed.len())
            ),
            rusqlite::params_from_iter(params),
        )?;
    }

    let null = Value::Null;
    let falsy = Value::Bool(false);
    let agent = Value::from("agent");
    for (id, step) in &incoming {
        let module_version = step_module_version(connection, step)?;
        let mut columns: Vec<(&str, Sql)> = vec![
            ("pipeline_id", bound(pipeline_id)),
            ("position", bind(step.get("position").unwrap_or(&null))),
            ("name", bind(step.get("name").unwrap_or(&null))),
            ("type", bind(or(step, "type", &agent))),
            ("agent_id", bind(or(step, "agentId", &null))),
            ("entry_action", bind(or(step, "entryAction", &null))),
            (
                "instructions_summary",
                bind(or(step, "instructionsSummary", &null)),
            ),
            ("is_terminal", bind(or(step, "isTerminal", &falsy))),
            ("plan_mode", bind(or(step, "planMode", &falsy))),
            ("off_board", bind(or(step, "offBoard", &falsy))),
            ("retired_version", Sql::Null),
            ("module_version", bind(&module_version)),
        ];
        let known = existing.iter().any(|(known, _, _)| known == id);
        if known {
            if let Some(inputs) = step.get("inputs") {
                columns.push(("inputs", json_text(inputs)));
            }
            if let Some(limit) = step.get("timeoutMs") {
                columns.push(("timeout_ms", bind(limit)));
            }
            if let Some(mode) = step.get("workspaceMode") {
                columns.push(("workspace_mode", bind(mode)));
            }
            if let Some(workspace) = step.get("workspaceId") {
                columns.push(("workspace_id", bind(workspace)));
            }
            if let Some(owner) = step.get("ownerPersonId") {
                columns.push(("owner_person_id", bind(owner)));
            }
            if let Some(group) = step.get("ownerGroupId") {
                columns.push(("owner_group_id", bind(group)));
            }
            if let Some(results) = step.get("results") {
                columns.push(("results", json_text(results)));
            }
            if let Some(watch) = step.get("watch") {
                let [every, give_up, never] = watch_columns(watch);
                columns.push(("watch_every_minutes", every));
                columns.push(("watch_give_up_hours", give_up));
                columns.push(("watch_never_gives_up", never));
            }
            if let Some(brief) = step.get("brief") {
                columns.push(("brief", json_text(brief)));
            }
            let sets: Vec<String> = columns
                .iter()
                .enumerate()
                .map(|(index, (column, _))| format!("{column} = ?{}", index + 2))
                .collect();
            let mut params = vec![bound(id)];
            params.extend(columns.into_iter().map(|(_, value)| value));
            connection.execute(
                &format!(
                    "UPDATE pipeline_steps SET {} WHERE pipeline_steps.id = ?1",
                    sets.join(", ")
                ),
                rusqlite::params_from_iter(params),
            )?;
        } else {
            let empty = json!({});
            let empty_list = json!([]);
            let mode = Value::from(DEFAULT_WORKSPACE_MODE);
            let [every, give_up, never] = watch_columns(or(step, "watch", &null));
            columns.push(("id", bound(id)));
            columns.push(("inputs", json_text(or(step, "inputs", &empty))));
            columns.push(("timeout_ms", bind(or(step, "timeoutMs", &null))));
            columns.push(("watch_every_minutes", every));
            columns.push(("watch_give_up_hours", give_up));
            columns.push(("watch_never_gives_up", never));
            columns.push(("workspace_mode", bind(or(step, "workspaceMode", &mode))));
            columns.push(("workspace_id", bind(or(step, "workspaceId", &null))));
            columns.push(("owner_person_id", bind(or(step, "ownerPersonId", &null))));
            columns.push(("owner_group_id", bind(or(step, "ownerGroupId", &null))));
            columns.push(("results", json_text(or(step, "results", &empty_list))));
            columns.push(("brief", json_text(or(step, "brief", &null))));
            let names: Vec<&str> = columns.iter().map(|(column, _)| *column).collect();
            connection.execute(
                &format!(
                    "INSERT INTO pipeline_steps ({}) VALUES {}",
                    names.join(", "),
                    crate::core::store::sql::marks(1, names.len())
                ),
                rusqlite::params_from_iter(columns.into_iter().map(|(_, value)| value)),
            )?;
        }
    }

    let info = Value::from("info");
    let zero = Value::from(0);
    for route in routes {
        let from = route.get("fromStepId").unwrap_or(&null);
        let key = route.get("resultKey").unwrap_or(&null);
        let limit = match route.get("traversalLimit") {
            Some(limit) => bind(limit),
            None => limits
                .iter()
                .find(|(held_from, held_key, _)| *held_from == bind(from) && *held_key == bind(key))
                .map_or(Sql::Null, |(_, _, limit)| limit.clone()),
        };
        connection.execute(
            "INSERT INTO step_routes (id, pipeline_id, from_step_id, result_key, label, tone, target, position, traversal_limit) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params_from_iter([
                Sql::Text(writer.new_id()),
                bound(pipeline_id),
                bind(from),
                bind(key),
                bind(route.get("label").unwrap_or(&null)),
                bind(or(route, "tone", &info)),
                bind(route.get("target").unwrap_or(&null)),
                bind(or(route, "position", &zero)),
                limit,
            ]),
        )?;
    }

    if let Some(entry) = &options.entry_step_id {
        connection.execute(
            "UPDATE pipelines SET entry_step_id = ?2, updated_at = ?3 WHERE pipelines.id = ?1",
            rusqlite::params![pipeline_id, bind(entry), writer.now()],
        )?;
    }
    if let Some(rules) = &options.entry_rules {
        let pinned = pin_entry_rules(connection, rules)?;
        connection.execute(
            "UPDATE pipelines SET entry_rules = ?2 WHERE pipelines.id = ?1",
            rusqlite::params![pipeline_id, json_text(&Value::Array(pinned))],
        )?;
    }
    connection.execute(
        "UPDATE pipelines SET updated_at = ?2 WHERE pipelines.id = ?1",
        rusqlite::params![pipeline_id, writer.now()],
    )?;

    if !file_version && let Some(outgoing) = &outgoing {
        return Ok(Ok(js(&outgoing.number)));
    }
    let filed = create_version(
        connection,
        writer,
        pipeline_id,
        options.created_by.as_deref(),
        options.release_notes.as_deref(),
    )?;
    let keep = versions_to_keep(connection)?;
    prune_pipeline_versions(connection, pipeline_id, keep)?;
    Ok(Ok(js(&filed.number)))
}

/// `pipelineVersionsToKeep(db)`.
fn versions_to_keep(connection: &Connection) -> R<i64> {
    let stored = crate::core::repo::settings::get_setting(
        connection,
        PIPELINE_VERSIONS_TO_KEEP_KEY,
        &json!({ "count": DEFAULT_PIPELINE_VERSIONS_TO_KEEP }),
    )?;
    Ok(stored
        .get("count")
        .and_then(Value::as_f64)
        .filter(|count| count.fract() == 0.0 && *count >= 1.0 && *count <= 9_007_199_254_740_991.0)
        .map_or(DEFAULT_PIPELINE_VERSIONS_TO_KEEP, |count| count as i64))
}

/// `unreachableRetiredSteps(db, pipelineId)`, over the pipeline's retired steps.
pub(crate) fn unreachable_retired_steps(
    connection: &Connection,
    retired: &[String],
) -> R<Vec<String>> {
    if retired.is_empty() {
        return Ok(Vec::new());
    }
    let rows = all(
        connection,
        "SELECT step_id, pipeline_version_id FROM items",
        &[],
    )?;
    let occupied: Vec<&Sql> = rows.iter().map(|row| &row[0]).collect();
    let mut versions: Vec<Sql> = Vec::new();
    for row in &rows {
        if row[1] != Sql::Null && !versions.contains(&row[1]) {
            versions.push(row[1].clone());
        }
    }
    let mut reachable: Vec<Value> = Vec::new();
    for version in &versions {
        let Some(snapshot) = stored_snapshot(connection, version)? else {
            continue;
        };
        for step in &snapshot.steps {
            reachable.push(step.get("id").cloned().unwrap_or(Value::Null));
        }
        for route in &snapshot.routes {
            reachable.push(route.get("target").cloned().unwrap_or(Value::Null));
        }
    }
    Ok(retired
        .iter()
        .filter(|id| {
            !occupied
                .iter()
                .any(|held| matches!(held, Sql::Text(held) if held == *id))
                && !reachable
                    .iter()
                    .any(|held| held.as_str() == Some(id.as_str()))
        })
        .cloned()
        .collect())
}

/// `prunePipelineVersions(db, pipelineId, keep)`.
fn prune_pipeline_versions(connection: &Connection, pipeline_id: &str, keep: i64) -> R<()> {
    let limit = keep.max(1) as usize;
    let versions: Vec<(String, Sql)> = all(
        connection,
        "SELECT id, number FROM pipeline_versions WHERE pipeline_versions.pipeline_id = ?1 ORDER BY pipeline_versions.number ASC",
        &[bound(pipeline_id)],
    )?
    .into_iter()
    .filter_map(|row| match &row[0] {
        Sql::Text(id) => Some((id.clone(), row[1].clone())),
        _ => None,
    })
    .collect();
    if versions.len() <= limit {
        return Ok(());
    }
    let older = &versions[..versions.len() - limit];
    let mut kept: Vec<String> = versions
        .last()
        .map(|(id, _)| vec![id.clone()])
        .unwrap_or_default();
    if let Some(row) = first(
        connection,
        "SELECT current_version_id, diverged_from_version_id FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )? {
        for column in row {
            if let Sql::Text(id) = column {
                kept.push(id);
            }
        }
    }
    for row in all(
        connection,
        "SELECT version_id FROM published_sections WHERE published_sections.subject_id = ?1 AND published_sections.version_id IS NOT NULL",
        &[bound(pipeline_id)],
    )? {
        if let Sql::Text(id) = &row[0] {
            kept.push(id.clone());
        }
    }
    let candidates: Vec<&(String, Sql)> =
        older.iter().filter(|(id, _)| !kept.contains(id)).collect();
    if candidates.is_empty() {
        return Ok(());
    }
    let params: Vec<Sql> = candidates.iter().map(|(id, _)| bound(id)).collect();
    let marks = crate::core::store::sql::marks(1, params.len());
    for row in all(
        connection,
        &format!(
            "SELECT DISTINCT pipeline_version_id FROM items WHERE items.pipeline_version_id IN {marks}"
        ),
        &params,
    )? {
        if let Sql::Text(id) = &row[0] {
            kept.push(id.clone());
        }
    }
    for row in all(
        connection,
        &format!(
            "SELECT DISTINCT t.from_pipeline_version_id FROM items i JOIN transitions t ON t.id = (\
             SELECT t2.id FROM transitions t2 WHERE t2.item_id = i.id ORDER BY t2.ts DESC, t2.id DESC LIMIT 1) \
             WHERE t.result_key IS NOT NULL AND t.from_pipeline_version_id IN {marks}"
        ),
        &params,
    )? {
        if let Sql::Text(id) = &row[0] {
            kept.push(id.clone());
        }
    }
    let retired: Vec<String> = all(
        connection,
        "SELECT id FROM pipeline_steps WHERE pipeline_steps.pipeline_id = ?1 AND pipeline_steps.retired_version IS NOT NULL \
         ORDER BY pipeline_steps.position ASC",
        &[bound(pipeline_id)],
    )?
    .into_iter()
    .filter_map(|row| crate::core::store::sql::text(&row[0]))
    .collect();
    let unreachable = unreachable_retired_steps(connection, &retired)?;
    let reachable: Vec<&String> = retired
        .iter()
        .filter(|id| !unreachable.contains(id))
        .collect();
    if !reachable.is_empty() {
        let mut snapshots: Vec<(String, Vec<String>)> = Vec::new();
        for (id, _) in &versions {
            let steps = stored_snapshot(connection, &bound(id))?
                .map(|snapshot| {
                    snapshot
                        .steps
                        .iter()
                        .filter_map(|step| {
                            step.get("id").and_then(Value::as_str).map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default();
            snapshots.push((id.clone(), steps));
        }
        for step_id in reachable {
            if let Some((holder, _)) = snapshots
                .iter()
                .rev()
                .find(|(_, steps)| steps.contains(step_id))
            {
                kept.push(holder.clone());
            }
        }
    }
    let doomed: Vec<Sql> = candidates
        .iter()
        .filter(|(id, _)| !kept.contains(id))
        .map(|(id, _)| bound(id))
        .collect();
    if doomed.is_empty() {
        return Ok(());
    }
    connection.execute(
        &format!(
            "DELETE FROM pipeline_versions WHERE pipeline_versions.id IN {}",
            crate::core::store::sql::marks(1, doomed.len())
        ),
        rusqlite::params_from_iter(doomed),
    )?;
    Ok(())
}

/// `createPipeline(db, { projectId, name, icon, position })`: the new pipeline's id.
pub fn create_pipeline(
    connection: &Connection,
    writer: &Writer,
    project_id: &Value,
    name: &Value,
    icon: &Value,
    position: i64,
) -> R<String> {
    let id = writer.new_id();
    let now = writer.now();
    connection.execute(
        "INSERT INTO pipelines (id, project_id, name, icon, position, preview_item, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7)",
        rusqlite::params![id, bind(project_id), bind(name), bind(icon), position, now, now],
    )?;
    Ok(id)
}

/// `bindRestingItemsToCurrentVersion(db, pipelineId)`.
pub fn bind_resting_items_to_current_version(
    connection: &Connection,
    writer: &Writer,
    pipeline_id: &str,
) -> R<usize> {
    let current = first(
        connection,
        "SELECT current_version_id FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?
    .map_or(Sql::Null, |row| row[0].clone());
    if current == Sql::Null {
        return Ok(0);
    }
    let terminal: Vec<String> = list_steps_for_pipeline(connection, pipeline_id)?
        .iter()
        .filter(|step| step.get("isTerminal") == Some(&Value::Bool(true)))
        .filter_map(|step| step.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    if terminal.is_empty() {
        return Ok(0);
    }
    let mut params = vec![bound(pipeline_id), current.clone()];
    params.extend(terminal.iter().map(|id| bound(id)));
    let older = all(
        connection,
        &format!(
            "SELECT id, pipeline_id, step_id, pipeline_version_id FROM items WHERE (items.pipeline_id = ?1 AND items.step_id IN {} \
             AND items.pipeline_version_id IS NOT NULL AND items.pipeline_version_id <> ?2)",
            crate::core::store::sql::marks(3, terminal.len())
        ),
        &params,
    )?;
    let mut bound_count = 0;
    for row in older {
        let item = json!({
            "id": js(&row[0]), "pipelineId": js(&row[1]), "stepId": js(&row[2]), "pipelineVersionId": js(&row[3]),
        });
        let step = crate::core::repo::versions::step_for_item(connection, &item)?;
        if step.and_then(|step| step.get("isTerminal").cloned()) != Some(Value::Bool(true)) {
            continue;
        }
        connection.execute(
            "UPDATE items SET pipeline_version_id = ?2, updated_at = ?3 WHERE items.id = ?1",
            rusqlite::params![row[0], current, writer.now()],
        )?;
        bound_count += 1;
    }
    Ok(bound_count)
}

/// A `{ mode: "json" }` column, parsed.
pub(super) fn parsed(value: &Sql, what: &str) -> R<Value> {
    json_column(value, what)
}
