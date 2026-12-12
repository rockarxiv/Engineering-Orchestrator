//! The pure reads of one route group, answered in Rust from the backend's database
//! (`src/ported/PORTING.md`): projects and the item types filed on them.
//!
//! Ported:
//!
//! - `projects:list` (`ipc/projectCommands.ts`, `listProjectsCommand`): who is asking
//!   (`identity/acting.ts`, `actingCaller` and `visibleProjectIds`), what each project has cost
//!   (`costCentsByProject` and `sideCallCentsByProject`), each visible project's workspaces and
//!   live items, whether it is the gallery's preview (`previewProjectId`) and which project the
//!   window shows (`activeProjectId`). Every one of them is a `SELECT`.
//! - `itemTypes:list` (`ipc/itemTypeCommands.ts`, `listItemTypesCommand`): the types in one
//!   scope (`listItemTypes`), each with its spec shape read as `specShapeOf` reads it and the
//!   items filed under it (`countItemsOfType`).
//!
//! Left with the backend, and why:
//!
//! - `workspaces:list` and `repositories:list` have moved to `workspaces.rs`, with the file-system
//!   and git checks and the Jira token's presence made from Rust.
//! - `people:list`: signed in to an organisation it asks the organisation's server, and keeps
//!   what it answers (`rememberOrganisationPeople` writes). Whether this machine is signed in is
//!   the managed session's, with its token in the OS keychain, not the database.
//! - `devices:list`: asks the organisation's server when signed in (`onTheRecord`), for the same
//!   session.
//! - `policy:get`: asks the organisation's server when signed in, for the same session.
//! - `sections:list`: `lockedSections` asks `isReplica`, a predicate the device record registers
//!   in the backend's memory (`markReplica`, from whether it is linked to a record).
//!
//! What the TypeScript's own reads would throw on (a JSON column that is not JSON, a workspace
//! whose configuration its kind's schema refuses, a view the response schema refuses, no local
//! person) is an error here too, answered as `super::answer` answers one.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde_json::{Map, Value, json};

use super::received;
use super::store::Store;
use crate::router::{Answer, Request, Router};

/// `ipc/repositoryCommands.ts`: the project the window shows.
const ACTIVE_PROJECT_KEY: &str = "ui.activeProjectId";
/// `gallery/commands.ts`: the project a template preview made.
const PREVIEW_PROJECT_KEY: &str = "gallery.previewProjectId";
/// `@eo/core`'s `LOCAL_PERSON_ID`: "you", the row migration 0077 makes.
const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";
/// `ACTING_DEVICE`: `z.string().max(100)`, which zod measures in code points.
const DEVICE_ID_MAX: usize = 100;
/// `MICROCENTS_PER_CENT`.
const MICROCENTS_PER_CENT: f64 = 1_000_000.0;
/// `GIT_WORKTREE_KIND` and `FOLDER_KIND`, the two kinds whose configuration has a schema.
const GIT_WORKTREE_KIND: &str = "git-worktree";
const FOLDER_KIND: &str = "folder";
/// `CHECK_TIMEOUT_MIN_MINUTES` and `CHECK_TIMEOUT_MAX_MINUTES`.
const CHECK_TIMEOUT_MINUTES: std::ops::RangeInclusive<f64> = 1.0..=120.0;

pub const CHANNELS: [&str; 2] = ["projects:list", "itemTypes:list"];

pub fn register(router: Router, store: Arc<Store>) -> Router {
    let projects = Arc::clone(&store);
    router
        .with("projects:list", move |request: Request| -> Answer {
            super::answer(&request, check_projects_list, |acting| {
                read(&projects, |connection| list_projects(connection, &acting))
            })
        })
        .with("itemTypes:list", move |request: Request| -> Answer {
            super::answer(&request, check_item_types_list, |scope| {
                read(&store, |connection| list_item_types(connection, scope))
            })
        })
}

type Read<T> = Result<T, String>;

/// One read on the store's connection, with this file's own errors beside SQLite's.
fn read(store: &Store, body: impl FnOnce(&Connection) -> Read<Value>) -> Read<Value> {
    store.read(|connection| Ok(body(connection)))?
}

fn sql<T>(result: rusqlite::Result<T>) -> Read<T> {
    result.map_err(|error| error.to_string())
}

// ---------------------------------------------------------------------------------------------
// Payloads.

/// Who a request is acting as (`actingCaller`'s three shapes of `actingDeviceId`).
enum Acting {
    /// Absent: a desktop. The local person, who sees everything.
    Desktop,
    /// `null`: the operator's key. Nobody, and an admin.
    Operator,
    /// A signed-in device.
    Device(String),
}

/// `z.object({ actingDeviceId: z.string().max(100).nullable().optional() }).default({})`.
fn check_projects_list(payload: Option<&Value>) -> Result<Acting, Vec<String>> {
    let Some(payload) = payload else {
        return Ok(Acting::Desktop);
    };
    let Value::Object(fields) = payload else {
        return Err(vec![expected("object", Some(payload))]);
    };
    match fields.get("actingDeviceId") {
        None => Ok(Acting::Desktop),
        Some(Value::Null) => Ok(Acting::Operator),
        Some(Value::String(id)) if id.chars().count() <= DEVICE_ID_MAX => {
            Ok(Acting::Device(id.clone()))
        }
        Some(Value::String(_)) => Err(vec![format!(
            "Too big: expected string to have <={DEVICE_ID_MAX} characters"
        )]),
        Some(other) => Err(vec![expected("string", Some(other))]),
    }
}

/// Which scope `itemTypes:list` asks for: omitted is the active project's, `null` the
/// installation's.
enum Scope {
    Active,
    Of(Option<String>),
}

/// `z.object({ projectId: z.string().nullable().optional() })`.
fn check_item_types_list(payload: Option<&Value>) -> Result<Scope, Vec<String>> {
    let Some(Value::Object(fields)) = payload else {
        return Err(vec![expected("object", payload)]);
    };
    match fields.get("projectId") {
        None => Ok(Scope::Active),
        Some(Value::Null) => Ok(Scope::Of(None)),
        Some(Value::String(id)) => Ok(Scope::Of(Some(id.clone()))),
        Some(other) => Err(vec![expected("string", Some(other))]),
    }
}

fn expected(kind: &str, payload: Option<&Value>) -> String {
    format!(
        "Invalid input: expected {kind}, received {}",
        received(payload)
    )
}

// ---------------------------------------------------------------------------------------------
// projects:list

/// One `projects` row, as `listProjects` reads it.
struct ProjectRow {
    id: String,
    name: Sql,
    key_prefix: Sql,
    managed_at: Sql,
    kept_local_at: Sql,
    adopting_at: Sql,
    archived_at: Sql,
}

impl ProjectRow {
    fn live(&self) -> bool {
        matches!(self.archived_at, Sql::Null)
    }
}

/// `listProjectsCommand`.
fn list_projects(connection: &Connection, acting: &Acting) -> Read<Value> {
    let allowed = visible_project_ids(connection, acting)?;
    let costs = cost_cents_by_project(connection)?;
    let every = list_project_rows(connection)?;

    let shown: Vec<&ProjectRow> = every
        .iter()
        .filter(|project| allowed.as_ref().is_none_or(|ids| ids.contains(&project.id)))
        .collect();
    // `previewProjectId`, which `toView` asks of every project it draws.
    let preview = match shown.is_empty() {
        true => None,
        false => preview_project_id(connection)?,
    };
    let mut projects = Vec::with_capacity(shown.len());
    for project in &shown {
        projects.push(project_view(
            connection,
            project,
            preview.as_deref(),
            costs.get(&project.id).copied().unwrap_or(0.0),
        )?);
    }

    let active = active_project_id(connection, &every)?;
    // Archived projects are listed and never the fallback.
    let live: Vec<&&ProjectRow> = shown.iter().filter(|project| project.live()).collect();
    let visible = live
        .iter()
        .any(|project| Some(project.id.as_str()) == active.as_deref());
    let active = match visible {
        true => active,
        false => live.first().map(|project| project.id.clone()),
    };
    Ok(json!({ "projects": projects, "activeProjectId": active }))
}

/// `toView`, held to `ProjectViewSchema`.
fn project_view(
    connection: &Connection,
    project: &ProjectRow,
    preview: Option<&str>,
    cost_cents: f64,
) -> Read<Value> {
    Ok(json!({
        "id": project.id,
        "name": text(&project.name, "projects.name")?,
        "keyPrefix": text(&project.key_prefix, "projects.key_prefix")?,
        "repositoryIds": project_workspace_ids(connection, &project.id)?,
        "itemCount": live_item_count(connection, &project.id)?,
        "managedAt": nullable_number(&project.managed_at, "projects.managed_at")?,
        "keptLocalAt": nullable_number(&project.kept_local_at, "projects.kept_local_at")?,
        "adoptingAt": nullable_number(&project.adopting_at, "projects.adopting_at")?,
        "archivedAt": nullable_number(&project.archived_at, "projects.archived_at")?,
        "preview": preview == Some(project.id.as_str()),
        "costCents": number(cost_cents),
    }))
}

/// `listProjects`: every project, oldest first.
fn list_project_rows(connection: &Connection) -> Read<Vec<ProjectRow>> {
    let mut statement = sql(connection.prepare_cached(
        "SELECT id, name, key_prefix, managed_at, kept_local_at, adopting_at, archived_at \
         FROM projects ORDER BY created_at ASC",
    ))?;
    let rows = sql(statement.query_map([], |row| {
        Ok((
            row.get::<_, Sql>(0)?,
            ProjectRow {
                id: String::new(),
                name: row.get(1)?,
                key_prefix: row.get(2)?,
                managed_at: row.get(3)?,
                kept_local_at: row.get(4)?,
                adopting_at: row.get(5)?,
                archived_at: row.get(6)?,
            },
        ))
    }))?;
    let mut projects = Vec::new();
    for row in rows {
        let (id, project) = sql(row)?;
        projects.push(ProjectRow {
            id: text(&id, "projects.id")?,
            ..project
        });
    }
    Ok(projects)
}

/// `activeProjectId`: the stored project when it is live, else the oldest live one.
fn active_project_id(connection: &Connection, every: &[ProjectRow]) -> Read<Option<String>> {
    let live: Vec<&ProjectRow> = every.iter().filter(|project| project.live()).collect();
    if live.is_empty() {
        return Ok(None);
    }
    let stored = setting(connection, ACTIVE_PROJECT_KEY)?;
    let chosen = live
        .iter()
        .find(|project| matches!(&stored, Some(Value::String(id)) if *id == project.id))
        .unwrap_or(&live[0]);
    Ok(Some(chosen.id.clone()))
}

/// `previewProjectId`: the remembered project, while it exists. The remembered value is bound
/// as better-sqlite3 binds it: a number as a double, which the text column compares as `7.0`
/// rather than `7`. One it cannot bind (a boolean, an object) throws there.
fn preview_project_id(connection: &Connection) -> Read<Option<String>> {
    let bound = match setting(connection, PREVIEW_PROJECT_KEY)? {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(id)) => Sql::Text(id),
        Some(Value::Number(value)) => match value.as_f64() {
            Some(value) => Sql::Real(value),
            None => return Err("gallery.previewProjectId: not a number".into()),
        },
        Some(other) => {
            return Err(format!(
                "gallery.previewProjectId: SQLite3 cannot bind {}",
                received(Some(&other))
            ));
        }
    };
    let id: Option<Sql> = sql(connection
        .query_row("SELECT id FROM projects WHERE id = ?1", [bound], |row| {
            row.get(0)
        })
        .optional())?;
    id.map(|id| text(&id, "projects.id")).transpose()
}

/// `visibleProjectIds(db, actingCaller(db, actingDeviceId))`: `None` is every project.
fn visible_project_ids(connection: &Connection, acting: &Acting) -> Read<Option<HashSet<String>>> {
    let device_id = match acting {
        Acting::Desktop => {
            // `localPerson`, which throws where the row is missing.
            let local: Option<Sql> = sql(connection
                .query_row(
                    "SELECT id FROM people WHERE id = ?1",
                    [LOCAL_PERSON_ID],
                    |row| row.get(0),
                )
                .optional())?;
            return match local {
                Some(_) => Ok(None),
                None => Err("no local person row".into()),
            };
        }
        Acting::Operator => return Ok(None),
        Acting::Device(id) => id,
    };
    // `getDevice` joins the person; a device whose person is gone is nobody.
    let person: Option<(Sql, Sql)> = sql(connection
        .query_row(
            "SELECT people.id, people.is_admin FROM devices \
             INNER JOIN people ON people.id = devices.person_id WHERE devices.id = ?1",
            [device_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional())?;
    let Some((person_id, is_admin)) = person else {
        return Ok(Some(HashSet::new()));
    };
    if drizzle_boolean(&is_admin) {
        return Ok(None);
    }
    // `isSoloMode`: one person, nobody to narrow to.
    let people: i64 =
        sql(connection.query_row("SELECT count(*) FROM people", [], |row| row.get(0)))?;
    if people <= 1 {
        return Ok(None);
    }
    project_ids_for_person(connection, &person_id).map(Some)
}

/// `projectIdsForPerson`, with the person's groups (`groupsForPeople`).
fn project_ids_for_person(connection: &Connection, person_id: &Sql) -> Read<HashSet<String>> {
    let mut groups: Vec<Sql> = Vec::new();
    {
        let mut statement =
            sql(connection
                .prepare_cached("SELECT group_id FROM group_members WHERE person_id = ?1"))?;
        let rows = sql(statement.query_map([person_id], |row| row.get::<_, Sql>(0)))?;
        for row in rows {
            groups.push(sql(row)?);
        }
    }

    let mut visible = HashSet::new();
    let mut collect = |query: &str, parameters: Vec<Sql>| -> Read<()> {
        let mut statement = sql(connection.prepare(query))?;
        let rows =
            sql(statement.query_map(params_from_iter(parameters), |row| row.get::<_, Sql>(0)))?;
        for row in rows {
            if let Sql::Text(id) = sql(row)? {
                visible.insert(id);
            }
        }
        Ok(())
    };
    collect(
        "SELECT DISTINCT project_id FROM items \
         WHERE project_id IS NOT NULL AND (created_by = ?1 OR assignee_id = ?1)",
        vec![person_id.clone()],
    )?;
    let owners = match groups.len() {
        0 => "pipeline_steps.owner_person_id = ?1".to_owned(),
        count => format!(
            "(pipeline_steps.owner_person_id = ?1 OR pipeline_steps.owner_group_id IN ({}))",
            (2..count + 2)
                .map(|index| format!("?{index}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let mut parameters = vec![person_id.clone()];
    parameters.extend(groups);
    collect(
        &format!(
            "SELECT DISTINCT pipelines.project_id FROM pipeline_steps \
             INNER JOIN pipelines ON pipelines.id = pipeline_steps.pipeline_id \
             WHERE pipelines.project_id IS NOT NULL AND {owners}"
        ),
        parameters,
    )?;
    Ok(visible)
}

/// `costCentsByProject`: runs by their item's project, previews left out, then side calls by
/// the project they were made for (`sideCallCentsByProject`), rounded to cents once summed.
fn cost_cents_by_project(connection: &Connection) -> Read<HashMap<String, f64>> {
    let mut costs = HashMap::new();
    let runs = sums(
        connection,
        "SELECT items.project_id, sum(runs.cost_cents) FROM runs \
         INNER JOIN items ON items.id = runs.item_id \
         WHERE items.preview_at IS NULL GROUP BY items.project_id",
    )?;
    for (project_id, total) in runs {
        if let Some(project_id) = project_id {
            costs.insert(project_id, total.unwrap_or(0.0));
        }
    }
    let side_calls = sums(
        connection,
        "SELECT side_calls.project_id, sum(side_calls.cost_microcents) FROM side_calls \
         LEFT JOIN items ON items.id = side_calls.item_id \
         WHERE (side_calls.item_id IS NULL OR items.preview_at IS NULL) \
         GROUP BY side_calls.project_id",
    )?;
    for (project_id, total) in side_calls {
        if let Some(project_id) = project_id {
            let cents = js_round(total.unwrap_or(0.0) / MICROCENTS_PER_CENT);
            let sum = costs.get(&project_id).copied().unwrap_or(0.0) + cents;
            costs.insert(project_id, sum);
        }
    }
    Ok(costs)
}

/// `(project id, sum)` rows. A project id that is not text names no project.
fn sums(connection: &Connection, query: &str) -> Read<Vec<(Option<String>, Option<f64>)>> {
    let mut statement = sql(connection.prepare_cached(query))?;
    let rows =
        sql(statement.query_map([], |row| Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?))))?;
    let mut sums = Vec::new();
    for row in rows {
        let (project_id, total) = sql(row)?;
        let project_id = match project_id {
            Sql::Text(id) => Some(id),
            _ => None,
        };
        let total = match total {
            Sql::Integer(value) => Some(value as f64),
            Sql::Real(value) => Some(value),
            _ => None,
        };
        sums.push((project_id, total));
    }
    Ok(sums)
}

/// `projectWorkspaceList(db, id).map(w => w.id)`: by position, then id. Each is read as
/// `getWorkspace` reads it, which parses its configuration by its kind and throws on one the
/// kind's schema refuses.
fn project_workspace_ids(connection: &Connection, project_id: &str) -> Read<Vec<Value>> {
    let mut statement = sql(connection.prepare_cached(
        "SELECT id, kind, config FROM workspaces WHERE project_id = ?1 \
         ORDER BY position ASC, id ASC",
    ))?;
    let rows = sql(statement.query_map([project_id], |row| {
        Ok((
            row.get::<_, Sql>(0)?,
            row.get::<_, Sql>(1)?,
            row.get::<_, Sql>(2)?,
        ))
    }))?;
    let mut ids = Vec::new();
    for row in rows {
        let (id, kind, config) = sql(row)?;
        let config = json_column(&config, "workspaces.config")?;
        let valid = match &kind {
            Sql::Text(kind) if kind == GIT_WORKTREE_KIND => git_config_parses(&config),
            Sql::Text(kind) if kind == FOLDER_KIND => folder_config_parses(&config),
            _ => true,
        };
        if !valid {
            return Err("workspaces.config: refused by its kind's schema".into());
        }
        ids.push(Value::String(text(&id, "workspaces.id")?));
    }
    Ok(ids)
}

/// `listItemsForProject(db, id).length`: live items whose type exists. Each is hydrated, so a
/// `spec` or an extension that is not JSON throws.
fn live_item_count(connection: &Connection, project_id: &str) -> Read<i64> {
    const LIVE: &str = "SELECT items.id, items.spec FROM items \
         INNER JOIN item_types ON items.type_id = item_types.id \
         WHERE items.archived_at IS NULL AND items.project_id = ?1";
    let mut statement = sql(connection.prepare_cached(LIVE))?;
    let rows = sql(statement.query_map([project_id], |row| row.get::<_, Sql>(1)))?;
    let mut count = 0;
    for row in rows {
        json_column(&sql(row)?, "items.spec")?;
        count += 1;
    }
    if count > 0 {
        let mut statement = sql(connection.prepare_cached(
            "SELECT data FROM item_extensions WHERE item_id IN (\
             SELECT items.id FROM items INNER JOIN item_types ON items.type_id = item_types.id \
             WHERE items.archived_at IS NULL AND items.project_id = ?1)",
        ))?;
        let rows = sql(statement.query_map([project_id], |row| row.get::<_, Sql>(0)))?;
        for row in rows {
            json_column(&sql(row)?, "item_extensions.data")?;
        }
    }
    Ok(count)
}

// ---------------------------------------------------------------------------------------------
// itemTypes:list

/// `listItemTypesCommand`.
fn list_item_types(connection: &Connection, scope: Scope) -> Read<Value> {
    let scope = match scope {
        Scope::Of(scope) => scope,
        Scope::Active => active_project_id(connection, &list_project_rows(connection)?)?,
    };
    let (query, parameters): (&str, Vec<String>) = match scope {
        None => (
            "SELECT id, project_id, pack_slug, slug, label, plural, container, spec_shape, \
             action_overrides FROM item_types WHERE project_id IS NULL \
             ORDER BY created_at ASC, slug ASC",
            vec![],
        ),
        Some(project_id) => (
            "SELECT id, project_id, pack_slug, slug, label, plural, container, spec_shape, \
             action_overrides FROM item_types WHERE project_id = ?1 \
             ORDER BY created_at ASC, slug ASC",
            vec![project_id],
        ),
    };
    let mut statement = sql(connection.prepare_cached(query))?;
    let rows = sql(statement.query_map(params_from_iter(parameters), |row| {
        (0..9)
            .map(|index| row.get::<_, Sql>(index))
            .collect::<rusqlite::Result<Vec<Sql>>>()
    }))?;
    let mut types = Vec::new();
    for row in rows {
        types.push(item_type_view(connection, &sql(row)?)?);
    }
    Ok(json!({ "types": types }))
}

/// `itemTypeViewOf(db, id)`: one type as the `itemTypes:*` channels answer with it, or null
/// when it is not here. The record's answer when it hands back a type it changed (W8 LA-3).
pub(crate) fn item_type_view_of(connection: &Connection, id: &str) -> Read<Value> {
    let row = sql(connection
        .query_row(
            "SELECT id, project_id, pack_slug, slug, label, plural, container, spec_shape, \
             action_overrides FROM item_types WHERE id = ?1",
            [id],
            |row| {
                (0..9)
                    .map(|index| row.get::<_, Sql>(index))
                    .collect::<rusqlite::Result<Vec<Sql>>>()
            },
        )
        .optional())?;
    match row {
        None => Ok(Value::Null),
        Some(row) => item_type_view(connection, &row),
    }
}

/// `toView`, held to `ItemTypeViewSchema`.
fn item_type_view(connection: &Connection, row: &[Sql]) -> Read<Value> {
    let [
        id,
        project_id,
        pack_slug,
        slug,
        label,
        plural,
        container,
        spec_shape,
        action_overrides,
    ] = row
    else {
        return Err("item_types: a row of the wrong width".into());
    };
    let id = text(id, "item_types.id")?;
    let project_id = match project_id {
        Sql::Null => Value::Null,
        other => Value::String(text(other, "item_types.project_id")?),
    };
    // Parsed on the way out of drizzle whatever is done with them after.
    let spec_shape = json_column(spec_shape, "item_types.spec_shape")?;
    json_column(action_overrides, "item_types.action_overrides")?;
    let item_count: i64 = sql(connection.query_row(
        "SELECT count(*) FROM items WHERE type_id = ?1",
        [&id],
        |row| row.get(0),
    ))?;
    Ok(json!({
        "id": id,
        "projectId": project_id,
        "packSlug": nonempty_text(pack_slug, "item_types.pack_slug")?,
        "slug": nonempty_text(slug, "item_types.slug")?,
        "label": nonempty_text(label, "item_types.label")?,
        "plural": nonempty_text(plural, "item_types.plural")?,
        "container": drizzle_boolean(container),
        "specShape": parse_spec_shape(&spec_shape).unwrap_or_else(empty_spec_shape),
        "itemCount": item_count,
    }))
}

/// `EMPTY_SPEC_SHAPE`, what a shape that does not parse is read as.
fn empty_spec_shape() -> Value {
    json!({ "type": "object", "properties": {}, "required": [] })
}

/// `SpecShapeSchema.safeParse`: loose at both levels, defaults filled in. `None` where it fails.
fn parse_spec_shape(raw: &Value) -> Option<Value> {
    let shape = raw.as_object()?;
    let mut parsed = shape.clone();
    match shape.get("type") {
        None => {
            parsed.insert("type".into(), json!("object"));
        }
        Some(Value::String(kind)) if kind == "object" => {}
        Some(_) => return None,
    }
    match shape.get("properties") {
        None => {
            parsed.insert("properties".into(), json!({}));
        }
        Some(Value::Object(properties)) => {
            let fine = properties
                .iter()
                .all(|(name, property)| !name.is_empty() && spec_property_parses(property));
            if !fine {
                return None;
            }
        }
        Some(_) => return None,
    }
    match shape.get("required") {
        None => {
            parsed.insert("required".into(), json!([]));
        }
        Some(Value::Array(names)) if names.iter().all(nonempty_string) => {}
        Some(_) => return None,
    }
    Some(Value::Object(parsed))
}

/// `SpecPropertySchema`.
fn spec_property_parses(property: &Value) -> bool {
    let Some(property) = property.as_object() else {
        return false;
    };
    let kind = matches!(
        property.get("type"),
        Some(Value::String(kind)) if ["string", "number", "boolean", "array"].contains(&kind.as_str())
    );
    let items = match property.get("items") {
        None => true,
        Some(Value::Object(items)) => matches!(items.get("type"), Some(Value::String(_))),
        Some(_) => false,
    };
    let values = match property.get("enum") {
        None => true,
        Some(Value::Array(values)) => {
            !values.is_empty() && values.iter().all(|value| value.is_string())
        }
        Some(_) => false,
    };
    let words = ["title", "description"]
        .iter()
        .all(|key| property.get(*key).is_none_or(nonempty_string));
    let flags = ["x-eo-criteria", "x-eo-criteria-offer", "x-eo-added"]
        .iter()
        .all(|key| property.get(*key).is_none_or(Value::is_boolean));
    kind && items && values && words && flags
}

// ---------------------------------------------------------------------------------------------
// Workspace configurations (`parseWorkspaceConfig`, `@eo/core`'s schemas/workspaces.ts).

/// `GitWorkspaceConfigSchema.parse` succeeds.
fn git_config_parses(config: &Value) -> bool {
    let Some(config) = config.as_object() else {
        return false;
    };
    let field = |key: &str| config.get(key);
    let string = |key: &str| matches!(field(key), Some(Value::String(_)));
    let optional = |key: &str, accept: fn(&Value) -> bool| field(key).is_none_or(accept);
    let nullable_string = |value: &Value| value.is_null() || value.is_string();
    string("name")
        && string("repoPath")
        && optional("description", nullable_string)
        && optional("baseBranch", Value::is_string)
        && optional("testCommand", nullable_string)
        && optional("lintCommand", nullable_string)
        && optional("buildCommand", nullable_string)
        && optional("checkTimeoutMinutes", check_timeout_parses)
        && optional("forgeOpenPr", Value::is_boolean)
        && optional("forgeKind", |value| {
            matches!(value, Value::Null)
                || matches!(value, Value::String(kind) if kind == "github" || kind == "gitlab")
        })
        && optional("forgeRemote", Value::is_string)
        && optional("forgeDraft", Value::is_boolean)
        && optional("forgeTemplatePath", nullable_string)
        && optional("forgeReviewers", |value| {
            value
                .as_array()
                .is_some_and(|reviewers| reviewers.iter().all(Value::is_string))
        })
        && optional("extraWritablePaths", |value| {
            value
                .as_array()
                .is_some_and(|paths| paths.iter().all(extra_writable_path_parses))
        })
}

/// `CheckTimeoutMinutesSchema`: a whole number of minutes from 1 to 120.
fn check_timeout_parses(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|minutes| minutes.fract() == 0.0 && CHECK_TIMEOUT_MINUTES.contains(&minutes))
}

/// `ExtraWritablePathSchema`: trimmed, not empty, and absolute (`isAbsoluteHostPath`).
fn extra_writable_path_parses(value: &Value) -> bool {
    let Some(path) = value.as_str() else {
        return false;
    };
    let path = path.trim_matches(js_whitespace);
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    !path.is_empty() && (path.starts_with('/') || drive || path.starts_with("\\\\"))
}

/// `FolderWorkspaceConfigSchema.parse` succeeds.
fn folder_config_parses(config: &Value) -> bool {
    let Some(config) = config.as_object() else {
        return false;
    };
    matches!(config.get("path"), Some(Value::String(_)))
        && config.get("perItemSubfolder").is_none_or(Value::is_boolean)
}

/// What `String.prototype.trim` removes: ECMAScript's WhiteSpace and LineTerminator.
fn js_whitespace(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

// ---------------------------------------------------------------------------------------------
// Columns and numbers, as drizzle and JavaScript read them.

/// `getSetting(db, key, …)` before the fallback: the stored JSON, or `None` without a row.
fn setting(connection: &Connection, key: &str) -> Read<Option<Value>> {
    let value: Option<Sql> = sql(connection
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional())?;
    value.map(|value| json_column(&value, key)).transpose()
}

/// A `{ mode: "json" }` column: `JSON.parse` of what is stored, and SQL NULL as `null`.
fn json_column(value: &Sql, what: &str) -> Read<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        Sql::Integer(value) => Ok(number(*value as f64)),
        Sql::Real(value) => Ok(number(*value)),
        Sql::Text(text) => serde_json::from_str::<Value>(text)
            .map(normalised)
            .map_err(|error| format!("{what}: {error}")),
        Sql::Blob(_) => Err(format!("{what}: a blob is not JSON")),
    }
}

/// A text column `z.string()` accepts.
fn text(value: &Sql, what: &str) -> Read<String> {
    match value {
        Sql::Text(text) => Ok(text.clone()),
        _ => Err(format!("{what}: not text")),
    }
}

/// A text column `z.string().min(1)` accepts.
fn nonempty_text(value: &Sql, what: &str) -> Read<String> {
    match text(value, what)? {
        text if text.is_empty() => Err(format!("{what}: empty")),
        text => Ok(text),
    }
}

/// An integer column `z.number().nullable()` accepts.
fn nullable_number(value: &Sql, what: &str) -> Read<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        Sql::Integer(value) => Ok(number(*value as f64)),
        Sql::Real(value) if value.is_finite() => Ok(number(*value)),
        _ => Err(format!("{what}: not a number")),
    }
}

/// `{ mode: "boolean" }`: `Number(value) === 1`.
fn drizzle_boolean(value: &Sql) -> bool {
    match value {
        Sql::Integer(value) => *value == 1,
        Sql::Real(value) => *value == 1.0,
        Sql::Text(text) => js_number(text) == Some(1.0),
        Sql::Null | Sql::Blob(_) => false,
    }
}

/// `Number(text)` where it is a number at all.
fn js_number(text: &str) -> Option<f64> {
    let text = text.trim_matches(js_whitespace);
    if text.is_empty() {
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
        if let Some(digits) = text.strip_prefix(prefix) {
            return u64::from_str_radix(digits, radix)
                .ok()
                .map(|value| value as f64);
        }
    }
    let finite = text
        .trim_start_matches(['+', '-'])
        .starts_with(|character: char| character.is_ascii_digit() || character == '.');
    finite.then(|| text.parse::<f64>().ok()).flatten()
}

/// `Math.round`: halves toward positive infinity.
fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// A JavaScript number as `JSON.stringify` writes it and a reader of that text parses it: the
/// shortest digits that are the double, a whole number without a fraction (and so read back as
/// an integer where it fits one), `-0` as `0`, and anything not finite as `null`.
fn number(value: f64) -> Value {
    if !value.is_finite() {
        return Value::Null;
    }
    if value == 0.0 {
        return json!(0);
    }
    // Rust writes a double's shortest round-trip digits without an exponent; the value parsed
    // from them is the one parsed from JavaScript's spelling of the same double.
    serde_json::from_str(&value.to_string()).unwrap_or(Value::Null)
}

/// A parsed document whose numbers are JavaScript's (`JSON.parse` reads every one as a double).
fn normalised(value: Value) -> Value {
    match value {
        Value::Number(value) => value.as_f64().map(number).unwrap_or(Value::Null),
        Value::Array(values) => Value::Array(values.into_iter().map(normalised).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, normalised(value)))
                .collect::<Map<String, Value>>(),
        ),
        other => other,
    }
}

fn nonempty_string(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_and_writes_numbers_as_javascript_does() {
        assert_eq!(js_round(1.5), 2.0);
        assert_eq!(js_round(-1.5), -1.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(0.499_999), 0.0);
        assert_eq!(number(5.0), json!(5));
        assert_eq!(number(-0.0), json!(0));
        assert_eq!(number(2.5), json!(2.5));
        let big: Value = serde_json::from_str("12345678901234567000").expect("json");
        assert_eq!(number(12_345_678_901_234_567_000.0), big);
        assert_eq!(number(f64::NAN), Value::Null);
        assert_eq!(
            normalised(json!({ "a": [1.0, 1e2] })),
            json!({ "a": [1, 100] })
        );
    }

    #[test]
    fn reads_a_boolean_column_as_drizzle_does() {
        assert!(drizzle_boolean(&Sql::Integer(1)));
        assert!(!drizzle_boolean(&Sql::Integer(2)));
        assert!(drizzle_boolean(&Sql::Real(1.0)));
        assert!(drizzle_boolean(&Sql::Text(" 0x1 ".into())));
        assert!(!drizzle_boolean(&Sql::Text("yes".into())));
        assert!(!drizzle_boolean(&Sql::Null));
    }

    #[test]
    fn refuses_a_workspace_configuration_its_kind_refuses() {
        assert!(git_config_parses(&json!({ "name": "a", "repoPath": "/a" })));
        assert!(!git_config_parses(&json!({ "name": "a" })));
        assert!(!git_config_parses(
            &json!({ "name": "a", "repoPath": "/a", "checkTimeoutMinutes": 121 })
        ));
        assert!(!git_config_parses(
            &json!({ "name": "a", "repoPath": "/a", "extraWritablePaths": ["  "] })
        ));
        assert!(git_config_parses(
            &json!({ "name": "a", "repoPath": "/a", "extraWritablePaths": [" C:\\x", "\\\\s\\x"] })
        ));
        assert!(!git_config_parses(
            &json!({ "name": "a", "repoPath": "/a", "forgeKind": "bitbucket" })
        ));
        assert!(folder_config_parses(&json!({ "path": "/a" })));
        assert!(!folder_config_parses(
            &json!({ "path": "/a", "perItemSubfolder": 1 })
        ));
        assert!(!folder_config_parses(&json!([])));
    }
}
