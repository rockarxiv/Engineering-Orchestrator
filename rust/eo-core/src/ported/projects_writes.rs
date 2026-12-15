//! The writes of one route group made in Rust (`src/ported/PORTING.md`, "Writes"): the
//! channels whose handlers only write the database and emit pushes. The candidates are every
//! write channel of projects:*, workspaces:*, repositories:*, itemTypes:*, sections:*, people:*,
//! devices:*, policy:*, groups:*.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]. A candidate that
//! reaches the engine, the supervisor, the outbox, the file system, the keychain or the network
//! stays with the backend; the reasons are recorded here.
//!
//! Ported (`ipc/handlers.ts` for the pushes, then the command):
//!
//! - `projects:update` — `updateProjectCommand` (`ipc/projectCommands.ts`): the name and
//!   `updated_at` (`updateProject`), then the project's view (`toView`); `config:changed` when
//!   it answers ok (`announce`).
//! - `projects:setActive` — `setActiveProjectCommand`: the `ui.activeProjectId` setting, unless
//!   the project is missing or archived; `config:changed` either way.
//! - `projects:addProject` — `addRepositoryToProjectCommand`: the move refusals (`moveRefusal`),
//!   then `addWorkspaceToProject`, which moves the workspace and its memories and skills
//!   (`updateWorkspaceProject`); `config:changed` when ok.
//! - `projects:removeProject` — `removeRepositoryFromProjectCommand`: `removeWorkspaceFromProject`;
//!   `config:changed` when ok.
//! - `projects:keepLocal` — `keepProjectLocalCommand`: `keepProjectLocal` (`kept_local_at`);
//!   `config:changed` whatever it answers.
//! - `itemTypes:create` — `createItemTypeCommand` (`ipc/itemTypeCommands.ts`): the draft judged
//!   (`createItemTypeProblem`, `itemTypeDraftProblem`), then one `item_types` row whose spec
//!   shape is `specShapeFromFields`. No push.
//! - `itemTypes:delete` — `deleteItemTypeCommand`: the row, unless items are filed under it or a
//!   pack ships it. No push.
//! - `repositories:remove` — `removeRepositoryCommand` (`ipc/repositoryCommands.ts`):
//!   `deleteWorkspace`, which lets go of the steps that named it; `config:changed` when ok.
//! - `workspaces:remove` — `removeWorkspaceCommand` (`ipc/workspaceCommands.ts`): the same, any
//!   kind; `config:changed` when ok.
//!
//! The TypeScript writes these as separate autocommitted statements, so a statement that throws
//! leaves the ones before it written (`deleteWorkspace`'s step update, when the delete then fails
//! a foreign key on an archived item or an outbox row). Here they run in one transaction that is
//! committed whether or not the body then throws, which leaves the same rows.
//!
//! Left with the backend, and why:
//!
//! - `projects:create` — `createProjectCommand` hands the new project to the organisation's
//!   record at once when signed in (`moveProjectToRecordCommand`, `record:adopt` over the
//!   network); whether it is signed in is `resources.managed`, in memory.
//! - `projects:moveToRecord` — the adoption protocol, over the network.
//! - `projects:delete` — `deleteProjectCommand`: the engine (`engine` cancels the active runs),
//!   worktrees removed from disk, and the attachment files (`AttachmentStorage`).
//! - `projects:archive` and `projects:restore` — `engine?.cancelRun` and
//!   `engine?.notifyStateChange()`; an archive also posts a comment on each stopped item.
//! - `itemTypes:update` — answered by whichever record holds the type's project
//!   (`resources.record ?? recordFor(db)`, `deviceRecord.ts`): the organisation's, over the
//!   network, for a project moved to it, which the database cannot rule out.
//! - `repositories:create`, `repositories:update`, `workspaces:create` and `workspaces:update`
//!   have moved to `workspaces.rs`.
//! - `people:invite`, `people:setAdmin`, `devices:revoke`, `groups:save` and `groups:delete` —
//!   forwarded to the organisation's server when signed in (`onTheRecord`, `identity.managed`).
//! - `policy:save`, `policy:setSecret` and `policy:clearSecret` — forwarded to the organisation's
//!   server when signed in; otherwise the secret names come from, and the secrets go to, the
//!   organisation secret store (`context.secrets`, keychain-encrypted files).
//! - `sections:publish` and `sections:publishPreflight` — `isReplica(db)`, a predicate the device
//!   record registers in the backend's memory (`markReplica`).
//!
//! The group's other channels are reads (`projects:list`, `projects:undecided`,
//! `projects:staffing`, `itemTypes:list`, `repositories:list`, `workspaces:list`, `people:list`,
//! `people:me`, `devices:list`, `policy:get`, `sections:list`).

use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use super::js;
use super::store::Store;
use super::write::Writer;
use super::{expected, js_trim, object, received};
use crate::router::{Answer, Request, Router};

/// `ipc/repositoryCommands.ts`: the project the window shows.
const ACTIVE_PROJECT_KEY: &str = "ui.activeProjectId";
/// `gallery/commands.ts`: the project a template preview made.
const PREVIEW_PROJECT_KEY: &str = "gallery.previewProjectId";
/// `GIT_WORKTREE_KIND` and `FOLDER_KIND`.
const GIT_WORKTREE_KIND: &str = "git-worktree";
const FOLDER_KIND: &str = "folder";
/// `NO_WORKSPACE`, the `none` kind's slug, which `deleteWorkspace` never unnames on a step.
const NO_WORKSPACE: &str = "none";
/// `LOCAL_PACK`: the pack slug of a type somebody made here.
const LOCAL_PACK: &str = "local";
/// `CHECK_TIMEOUT_MIN_MINUTES` and `CHECK_TIMEOUT_MAX_MINUTES`.
const CHECK_TIMEOUT_MINUTES: std::ops::RangeInclusive<f64> = 1.0..=120.0;
/// `@eo/core`'s `MOVE_IS_ONE_WAY_LINE`.
const MOVE_IS_ONE_WAY_LINE: &str = "Moving a project to the record cannot be undone in this version. \
     Its items, threads and history become your organisation's, and this machine keeps a copy that follows the record.";
const NO_PROJECT: &str = "That project no longer exists.";
const TYPE_GONE: &str = "That item type is not here any more.";
const TOO_SMALL: &str = "Too small: expected string to have >=1 characters";
/// What `Object.prototype` answers to (`name in Object.prototype`).
const OBJECT_PROTOTYPE: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

pub const CHANNELS: [&str; 9] = [
    "projects:update",
    "projects:setActive",
    "projects:addProject",
    "projects:removeProject",
    "projects:keepLocal",
    "itemTypes:create",
    "itemTypes:delete",
    "repositories:remove",
    "workspaces:remove",
];

type Out<T> = Result<T, String>;

/// What a write answers, and whether its handler then pushes `config:changed`.
type Written = (Value, bool);

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    // Every read is made inside the write's own transaction, as the TypeScript reads what it
    // has just written.
    let _ = store;
    let router = route(
        &router,
        &writer,
        "projects:update",
        check_update,
        update_project,
    );
    let router = route(
        &router,
        &writer,
        "projects:setActive",
        check_set_active,
        set_active,
    );
    let router = route(
        &router,
        &writer,
        "projects:addProject",
        check_membership,
        add_to_project,
    );
    let router = route(
        &router,
        &writer,
        "projects:removeProject",
        check_membership,
        remove_from_project,
    );
    let router = route(
        &router,
        &writer,
        "projects:keepLocal",
        check_keep_local,
        keep_local,
    );
    let router = route_minting(
        &router,
        &writer,
        "itemTypes:create",
        check_create_type,
        create_item_type,
    );
    let router = route(
        &router,
        &writer,
        "itemTypes:delete",
        check_id,
        delete_item_type,
    );
    let router = route(
        &router,
        &writer,
        "repositories:remove",
        check_id,
        remove_repository,
    );
    route(
        &router,
        &writer,
        "workspaces:remove",
        check_id,
        remove_workspace,
    )
}

/// One channel: the payload checked, the write made in one transaction, and `config:changed`
/// pushed where the TypeScript's handler pushes it.
fn route<P: 'static>(
    router: &Router,
    writer: &Arc<Writer>,
    channel: &'static str,
    check: fn(Option<&Value>) -> Result<P, Vec<String>>,
    body: fn(&Connection, i64, P) -> Out<Written>,
) -> Router {
    let writer = Arc::clone(writer);
    router
        .clone()
        .with(channel, move |request: Request| -> Answer {
            super::answer(&request, check, |payload| {
                let now = writer.now();
                // Committed whether the body answers or throws: what it wrote before throwing stays
                // written, as each autocommitted statement of the TypeScript's does.
                let (answer, push) =
                    writer.write(|transaction| Ok(body(transaction, now, payload)))??;
                if push {
                    writer.push("config:changed", json!({}));
                }
                Ok(answer)
            })
        })
}

/// [`route`] for a body that mints ids, which it takes from the writer's (rust/W8.md LB-1).
fn route_minting<P: 'static>(
    router: &Router,
    writer: &Arc<Writer>,
    channel: &'static str,
    check: fn(Option<&Value>) -> Result<P, Vec<String>>,
    body: fn(&Connection, i64, &Writer, P) -> Out<Written>,
) -> Router {
    let writer = Arc::clone(writer);
    router
        .clone()
        .with(channel, move |request: Request| -> Answer {
            super::answer(&request, check, |payload| {
                let now = writer.now();
                let (answer, push) =
                    writer.write(|transaction| Ok(body(transaction, now, &writer, payload)))??;
                if push {
                    writer.push("config:changed", json!({}));
                }
                Ok(answer)
            })
        })
}

fn sql<T>(result: rusqlite::Result<T>) -> Out<T> {
    result.map_err(|error| error.to_string())
}

// ---------------------------------------------------------------------------------------------
// Payloads.

/// A required `z.string()`.
fn string_field(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// A required `z.string().min(1)`. Zod still measures a value that is not a string where it has
/// a length: an array as one, anything else with a `length` key as an `unknown`.
fn nonempty_field(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<String> {
    let Some(text) = string_field(fields, key, issues) else {
        match fields.get(key) {
            Some(Value::Array(items)) if items.is_empty() => {
                issues.push("Too small: expected array to have >=1 items".into());
            }
            Some(Value::Object(object)) => {
                // `length >= 1`, which a length that is not a number fails.
                if let Some(length) = object.get("length") {
                    let long_enough = js::to_number(length) >= 1.0;
                    if !long_enough {
                        issues.push("Too small: expected unknown to be >=1".into());
                    }
                }
            }
            _ => {}
        }
        return None;
    };
    if text.is_empty() {
        issues.push(TOO_SMALL.into());
        return None;
    }
    Some(text)
}

/// The issues, or what was checked once there are none.
fn done<T>(issues: Vec<String>, value: Option<T>) -> Result<T, Vec<String>> {
    match value {
        Some(value) if issues.is_empty() => Ok(value),
        _ => Err(issues),
    }
}

/// `z.object({ id: z.string() })`.
fn check_id(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = string_field(fields, "id", &mut issues);
    done(issues, id)
}

/// `z.object({ id: z.string(), name: z.string().min(1).optional() })`.
fn check_update(payload: Option<&Value>) -> Result<(String, Option<String>), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = string_field(fields, "id", &mut issues);
    let name = match fields.get("name") {
        None => Some(None),
        Some(_) => nonempty_field(fields, "name", &mut issues).map(Some),
    };
    done(issues, id.zip(name))
}

/// `z.object({ id: z.string() })`.
fn check_set_active(payload: Option<&Value>) -> Result<String, Vec<String>> {
    check_id(payload)
}

/// `z.object({ projectId: z.string(), repositoryId: z.string() })`.
fn check_membership(payload: Option<&Value>) -> Result<(String, String), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let project = string_field(fields, "projectId", &mut issues);
    let repository = string_field(fields, "repositoryId", &mut issues);
    done(issues, project.zip(repository))
}

/// `z.object({ projectId: z.string() })`.
fn check_keep_local(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let project = string_field(fields, "projectId", &mut issues);
    done(issues, project)
}

/// Which scope a type is made in: omitted is the active project's, `null` the installation's.
enum Scope {
    Active,
    Of(Option<String>),
}

/// One `SpecFieldDraftSchema`.
struct FieldDraft {
    name: String,
    kind: FieldKind,
    required: bool,
}

#[derive(Clone, Copy)]
enum FieldKind {
    Text,
    Number,
    Boolean,
    TextList,
}

struct NewType {
    scope: Scope,
    label: String,
    plural: String,
    container: bool,
    fields: Vec<FieldDraft>,
}

/// `itemTypes:create`'s request: `projectId`, `label`, `plural`, `container` (default false) and
/// `fields` (default `[]`), in that order.
fn check_create_type(payload: Option<&Value>) -> Result<NewType, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let scope = match fields.get("projectId") {
        None => Some(Scope::Active),
        Some(Value::Null) => Some(Scope::Of(None)),
        Some(Value::String(id)) => Some(Scope::Of(Some(id.clone()))),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let label = nonempty_field(fields, "label", &mut issues);
    let plural = nonempty_field(fields, "plural", &mut issues);
    let container = match fields.get("container") {
        None => Some(false),
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    };
    let drafts = match fields.get("fields") {
        None => Some(Vec::new()),
        Some(Value::Array(elements)) => {
            let mut drafts = Some(Vec::with_capacity(elements.len()));
            for element in elements {
                let draft = check_field_draft(element, &mut issues);
                drafts = drafts.zip(draft).map(|(mut all, draft)| {
                    all.push(draft);
                    all
                });
            }
            drafts
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    match (scope, label, plural, container, drafts) {
        (Some(scope), Some(label), Some(plural), Some(container), Some(fields))
            if issues.is_empty() =>
        {
            Ok(NewType {
                scope,
                label,
                plural,
                container,
                fields,
            })
        }
        _ => Err(issues),
    }
}

/// `SpecFieldDraftSchema`: `name` (min 1), `kind` and `required`.
fn check_field_draft(element: &Value, issues: &mut Vec<String>) -> Option<FieldDraft> {
    let Value::Object(fields) = element else {
        issues.push(expected("object", Some(element)));
        return None;
    };
    let name = nonempty_field(fields, "name", issues);
    let kind = match fields.get("kind").and_then(Value::as_str) {
        Some("string") => Some(FieldKind::Text),
        Some("number") => Some(FieldKind::Number),
        Some("boolean") => Some(FieldKind::Boolean),
        Some("string list") => Some(FieldKind::TextList),
        _ => {
            issues.push(
                "Invalid option: expected one of \"string\"|\"number\"|\"boolean\"|\"string list\""
                    .into(),
            );
            None
        }
    };
    let required = match fields.get("required") {
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    };
    Some(FieldDraft {
        name: name?,
        kind: kind?,
        required: required?,
    })
}

// ---------------------------------------------------------------------------------------------
// projects:*

/// `updateProjectCommand`.
fn update_project(
    connection: &Connection,
    now: i64,
    (id, name): (String, Option<String>),
) -> Out<Written> {
    if project_row(connection, &id)?.is_none() {
        return Ok(refused_project(NO_PROJECT));
    }
    // `updateProject`: the name when one was sent, and `updated_at` always.
    match &name {
        Some(name) => sql(connection.execute(
            "UPDATE projects SET name = ?1, updated_at = ?2 WHERE id = ?3",
            (name, now, &id),
        ))?,
        None => sql(connection.execute(
            "UPDATE projects SET updated_at = ?1 WHERE id = ?2",
            (now, &id),
        ))?,
    };
    let project = match project_row(connection, &id)? {
        Some(project) => Some(project_view(connection, &project)?),
        None => None,
    };
    let mut answer = json!({ "ok": true, "problem": null });
    if let Some(project) = project {
        answer["project"] = project;
    }
    Ok((answer, true))
}

/// `setActiveProjectCommand`: not to a project EO does not have, nor to an archived one.
fn set_active(connection: &Connection, now: i64, id: String) -> Out<Written> {
    let live = project_row(connection, &id)?.is_some_and(|project| project.live());
    if !live {
        let active = active_project_id(connection)?;
        return Ok((json!({ "activeProjectId": active }), true));
    }
    sql(connection.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        (
            ACTIVE_PROJECT_KEY,
            Value::String(id.clone()).to_string(),
            now,
        ),
    ))?;
    Ok((json!({ "activeProjectId": id }), true))
}

/// `addRepositoryToProjectCommand`.
fn add_to_project(
    connection: &Connection,
    now: i64,
    (project_id, repository_id): (String, String),
) -> Out<Written> {
    let Some(project) = project_row(connection, &project_id)? else {
        return Ok(refused_project(NO_PROJECT));
    };
    if !matches!(project.adopting_at, Sql::Null) {
        return Ok(refused_project(&moving_project_refusal(&project)?));
    }
    if preview_project_id(connection)?.as_deref() == Some(project.id.as_str()) {
        return Ok(refused_project(
            "Preview is EO's rehearsal, and a repository belongs on a real project. Add it to another project, or make one for it.",
        ));
    }
    if workspace(connection, &repository_id)?.is_none() {
        return Ok(refused_project(&format!(
            "EO has no repository with id \"{repository_id}\". Call repositories:list for the ones it has, or \
             attach it first. The project is unchanged."
        )));
    }
    if let Some(refusal) = move_refusal(connection, &repository_id, &project.id)? {
        return Ok(refused_project(&refusal));
    }

    // `addWorkspaceToProject`: a move, appended one past the highest position.
    if let Some(moving) = workspace(connection, &repository_id)?
        && moving.project_id.as_deref() != Some(project.id.as_str())
    {
        let mut statement = sql(
            connection.prepare_cached("SELECT position FROM workspaces WHERE project_id = ?1")
        )?;
        let positions = sql(statement.query_map([&project.id], |row| row.get::<_, i64>(0)))?;
        let mut position = 0;
        for row in positions {
            position = position.max(sql(row)? + 1);
        }
        update_workspace_project(connection, now, &moving.id, Some(&project.id), position)?;
    }
    Ok((
        json!({ "ok": true, "project": project_view(connection, &project)?, "problem": null }),
        true,
    ))
}

/// `removeRepositoryFromProjectCommand`.
fn remove_from_project(
    connection: &Connection,
    now: i64,
    (project_id, repository_id): (String, String),
) -> Out<Written> {
    let Some(project) = project_row(connection, &project_id)? else {
        return Ok(refused_project(NO_PROJECT));
    };
    if !matches!(project.adopting_at, Sql::Null) {
        return Ok(refused_project(&moving_project_refusal(&project)?));
    }
    let stranded = live_item_workspaces(connection, ItemsOf::Project(&project.id))?
        .iter()
        .filter(|workspace| workspace.as_deref() == Some(repository_id.as_str()))
        .count();
    if stranded > 0 {
        return Ok(refused_project(&format!(
            "{stranded} ticket(s) on this project belong to that repository. Move or close them first — leaving them \
             here would point them at a repository the project no longer covers."
        )));
    }
    // `removeWorkspaceFromProject`: detached, not deleted.
    if let Some(detached) = workspace(connection, &repository_id)?
        && detached.project_id.as_deref() == Some(project.id.as_str())
    {
        update_workspace_project(connection, now, &detached.id, None, 0)?;
    }
    Ok((
        json!({ "ok": true, "project": project_view(connection, &project)?, "problem": null }),
        true,
    ))
}

/// `keepProjectLocalCommand`, and its handler's push, which is made whatever it answers.
fn keep_local(connection: &Connection, now: i64, project_id: String) -> Out<Written> {
    let Some(project) = project_row(connection, &project_id)? else {
        return Ok((
            json!({ "project": null, "problem": "EO has no project with that id." }),
            true,
        ));
    };
    if !matches!(project.managed_at, Sql::Null) {
        let name = text(&project.name, "projects.name")?;
        return Ok((
            json!({
                "project": project_view(connection, &project)?,
                "problem": format!("\"{name}\" is already on the record. {MOVE_IS_ONE_WAY_LINE}"),
            }),
            true,
        ));
    }
    // `keepProjectLocal`.
    sql(connection.execute(
        "UPDATE projects SET kept_local_at = ?1, updated_at = ?1 WHERE id = ?2",
        (now, &project.id),
    ))?;
    let kept = match project_row(connection, &project.id)? {
        Some(kept) => project_view(connection, &kept)?,
        None => Value::Null,
    };
    Ok((json!({ "project": kept, "problem": null }), true))
}

/// `{ ok: false, problem }`, which `announce` does not push.
fn refused_project(problem: &str) -> Written {
    (json!({ "ok": false, "problem": problem }), false)
}

/// `movingProjectRefusal(project.name)`.
fn moving_project_refusal(project: &ProjectRow) -> Out<String> {
    let name = text(&project.name, "projects.name")?;
    Ok(format!(
        "\"{name}\" is being moved to your organisation's record. Wait for the move to finish, then change its repositories."
    ))
}

/// `moveRefusal`: why the workspace cannot be moved to `project_id`, or `None`.
pub(crate) fn move_refusal(
    connection: &Connection,
    workspace_id: &str,
    project_id: &str,
) -> Out<Option<String>> {
    let Some(moving) = workspace(connection, workspace_id)? else {
        return Ok(None);
    };
    let Some(from_id) = moving.project_id.filter(|from| from != project_id) else {
        return Ok(None);
    };
    let from = project_row(connection, &from_id)?;
    if let Some(from) = &from
        && !matches!(from.adopting_at, Sql::Null)
    {
        return moving_project_refusal(from).map(Some);
    }
    let stranded = live_item_workspaces(connection, ItemsOf::Project(&from_id))?
        .iter()
        .filter(|workspace| workspace.as_deref() == Some(workspace_id))
        .count();
    if stranded == 0 {
        return Ok(None);
    }
    let from = match &from {
        Some(from) => format!("\"{}\"", text(&from.name, "projects.name")?),
        None => "another project".to_owned(),
    };
    Ok(Some(format!(
        "{stranded} ticket(s) on {from} belong to that repository. Move or close them first — taking it away would \
         leave them pointing at a repository their project no longer covers."
    )))
}

/// `updateWorkspaceProject`: the workspace, and its memories and skills with it.
pub(crate) fn update_workspace_project(
    connection: &Connection,
    now: i64,
    workspace_id: &str,
    project_id: Option<&str>,
    position: i64,
) -> Out<()> {
    sql(connection.execute(
        "UPDATE workspaces SET project_id = ?1, position = ?2, updated_at = ?3 WHERE id = ?4",
        (project_id, position, now, workspace_id),
    ))?;
    sql(connection.execute(
        "UPDATE memories SET project_id = ?1 WHERE scope_kind = 'workspace' AND scope_id = ?2",
        (project_id, workspace_id),
    ))?;
    sql(connection.execute(
        "UPDATE skills SET project_id = ?1 WHERE scope = 'workspace' AND scope_id = ?2",
        (project_id, workspace_id),
    ))?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// itemTypes:*

/// `createItemTypeCommand`.
fn create_item_type(
    connection: &Connection,
    now: i64,
    writer: &Writer,
    input: NewType,
) -> Out<Written> {
    let scope = match &input.scope {
        Scope::Of(scope) => scope.clone(),
        Scope::Active => active_project_id(connection)?,
    };
    if let Some(problem) = create_item_type_problem(connection, scope.as_deref(), &input)? {
        return Ok((json!({ "type": null, "problem": problem }), false));
    }
    let label = js_trim(&input.label).to_owned();
    let plural = js_trim(&input.plural).to_owned();
    let id = writer.new_id();
    sql(connection.execute(
        "INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, \
         action_overrides, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            id,
            scope,
            LOCAL_PACK,
            to_slug(&label),
            label,
            plural,
            i64::from(input.container),
            spec_shape_from_fields(&input.fields).to_string(),
            "{}",
            now,
        ],
    ))?;
    // `getItemType(db, id)!`, then `toView`.
    let row = item_type_row(connection, &id)?
        .ok_or_else(|| "item_types: the new row is gone".to_owned())?;
    let item_count = items_of_type(connection, &id)?;
    let project_id = match &row.project_id {
        Sql::Null => Value::Null,
        other => Value::String(text(other, "item_types.project_id")?),
    };
    let view = json!({
        "id": id,
        "projectId": project_id,
        "packSlug": nonempty_text(&row.pack_slug, "item_types.pack_slug")?,
        "slug": nonempty_text(&row.slug, "item_types.slug")?,
        "label": nonempty_text(&row.label, "item_types.label")?,
        "plural": nonempty_text(&row.plural, "item_types.plural")?,
        "container": js::drizzle_bool((&row.container).into()),
        "specShape": parse_spec_shape(&row.spec_shape).unwrap_or_else(empty_spec_shape),
        "itemCount": item_count,
    });
    Ok((json!({ "type": view, "problem": null }), false))
}

/// `createItemTypeProblem`: the draft's own sense, then the word against the whole scope.
fn create_item_type_problem(
    connection: &Connection,
    scope: Option<&str>,
    input: &NewType,
) -> Out<Option<String>> {
    let label = js_trim(&input.label);
    let plural = js_trim(&input.plural);
    if let Some(problem) = item_type_draft_problem(label, plural, &input.fields) {
        return Ok(Some(problem));
    }
    let slug = to_slug(label);
    for taken in item_types_in(connection, scope)? {
        if text(&taken.slug, "item_types.slug")? == slug {
            let taken = text(&taken.label, "item_types.label")?;
            return Ok(Some(format!(
                "This project already has a “{taken}” filed under the word “{slug}”. Pick another name."
            )));
        }
    }
    Ok(None)
}

/// `itemTypeDraftProblem`, with no pack's own field names.
fn item_type_draft_problem(label: &str, plural: &str, fields: &[FieldDraft]) -> Option<String> {
    if js_trim(label).is_empty() {
        return Some("A type needs a name — “Case”, say.".into());
    }
    if js_trim(plural).is_empty() {
        return Some("A type needs a plural name — “Cases”, say.".into());
    }
    if to_slug(label).is_empty() {
        return Some(format!(
            "“{}” has no letters or digits in it, so there is no word to file items under.",
            js_trim(label)
        ));
    }
    let mut seen: Vec<String> = Vec::new();
    for field in fields {
        if js_trim(&field.name).is_empty() {
            return Some("Every field needs a name.".into());
        }
        let name = to_slug(&field.name);
        if name.is_empty() {
            return Some(format!(
                "“{}” has no letters or digits in it, so it cannot be a field name.",
                js_trim(&field.name)
            ));
        }
        if OBJECT_PROTOTYPE.contains(&name.as_str()) {
            return Some(format!(
                "“{name}” is a name every object already has, so EO could not tell a value for it from none. Give the \
                 field another name."
            ));
        }
        if seen.contains(&name) {
            return Some(format!(
                "Two fields are called “{name}”. Each field needs its own name."
            ));
        }
        seen.push(name);
    }
    None
}

/// `toSlug`: trimmed, lowercased, every run of anything but `a-z0-9` one underscore, and no
/// underscore at either end.
fn to_slug(raw: &str) -> String {
    let lower = js_trim(raw).to_lowercase();
    let mut slug = String::with_capacity(lower.len());
    let mut in_run = false;
    for character in lower.chars() {
        if character.is_ascii_lowercase() || character.is_ascii_digit() {
            slug.push(character);
            in_run = false;
        } else if !in_run {
            slug.push('_');
            in_run = true;
        }
    }
    slug.trim_matches('_').to_owned()
}

/// `specShapeFromFields(normalised(fields))`, in the key order `JSON.stringify` writes it: the
/// properties whose names are array indices first, ascending, then the rest as declared.
fn spec_shape_from_fields(fields: &[FieldDraft]) -> Value {
    let mut named: Vec<(String, Value)> = Vec::new();
    let mut required = Vec::new();
    for field in fields {
        let name = to_slug(&field.name);
        let property = match (field.kind, field.required) {
            (FieldKind::Number, _) => json!({ "type": "number" }),
            (FieldKind::Boolean, _) => json!({ "type": "boolean" }),
            (FieldKind::TextList, true) => {
                json!({ "type": "array", "items": { "type": "string", "minLength": 1 }, "minItems": 1 })
            }
            (FieldKind::TextList, false) => {
                json!({ "type": "array", "items": { "type": "string" } })
            }
            (FieldKind::Text, true) => json!({ "type": "string", "minLength": 1 }),
            (FieldKind::Text, false) => json!({ "type": "string" }),
        };
        if field.required {
            required.push(Value::String(name.clone()));
        }
        named.push((name, property));
    }
    let mut indexed: Vec<(u32, &(String, Value))> = named
        .iter()
        .filter_map(|entry| array_index(&entry.0).map(|index| (index, entry)))
        .collect();
    indexed.sort_by_key(|(index, _)| *index);
    let mut properties = Map::new();
    for (_, (name, property)) in &indexed {
        properties.insert(name.clone(), property.clone());
    }
    for (name, property) in &named {
        if array_index(name).is_none() {
            properties.insert(name.clone(), property.clone());
        }
    }
    json!({ "type": "object", "properties": properties, "required": required })
}

/// A property name JavaScript orders before the others: an array index, written canonically.
fn array_index(name: &str) -> Option<u32> {
    let canonical = !name.is_empty()
        && name.bytes().all(|byte| byte.is_ascii_digit())
        && (name == "0" || !name.starts_with('0'));
    if !canonical {
        return None;
    }
    name.parse::<u32>().ok().filter(|index| *index < u32::MAX)
}

/// `deleteItemTypeCommand`.
fn delete_item_type(connection: &Connection, _now: i64, id: String) -> Out<Written> {
    let Some(existing) = item_type_row(connection, &id)? else {
        return Ok((
            json!({ "deleted": false, "itemCount": 0, "problem": TYPE_GONE }),
            false,
        ));
    };
    // `deleteItemTypeProblem`: items of it (archived ones included), then a pack's.
    let item_count = items_of_type(connection, &id)?;
    let label = text(&existing.label, "item_types.label")?;
    let problem = if item_count == 1 {
        Some(format!(
            "“{label}” has 1 item of it. Change its type or delete it before removing the type."
        ))
    } else if item_count > 1 {
        let plural = text(&existing.plural, "item_types.plural")?.to_lowercase();
        Some(format!(
            "“{label}” has {item_count} {plural}. Change their type or delete them before removing the type."
        ))
    } else {
        let pack = text(&existing.pack_slug, "item_types.pack_slug")?;
        (pack != LOCAL_PACK).then(|| {
            format!(
                "The {pack} pack ships “{label}”, so EO would create it again at the next start. Uninstall the pack \
                 to be rid of it."
            )
        })
    };
    if let Some(problem) = problem {
        return Ok((
            json!({ "deleted": false, "itemCount": item_count, "problem": problem }),
            false,
        ));
    }
    sql(connection.execute("DELETE FROM item_types WHERE id = ?1", [&id]))?;
    Ok((
        json!({ "deleted": true, "itemCount": 0, "problem": null }),
        false,
    ))
}

/// One `item_types` row, as `getItemType` reads it: both JSON columns parsed.
struct ItemTypeRow {
    project_id: Sql,
    pack_slug: Sql,
    slug: Sql,
    label: Sql,
    plural: Sql,
    container: Sql,
    spec_shape: Value,
}

const ITEM_TYPE_COLUMNS: &str =
    "project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides";

fn item_type_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<(ItemTypeRow, Sql, Sql)> {
    Ok((
        ItemTypeRow {
            project_id: row.get(0)?,
            pack_slug: row.get(1)?,
            slug: row.get(2)?,
            label: row.get(3)?,
            plural: row.get(4)?,
            container: row.get(5)?,
            spec_shape: Value::Null,
        },
        row.get(6)?,
        row.get(7)?,
    ))
}

/// Drizzle parses both JSON columns of every row it reads, and throws on one that is not JSON.
fn parsed_type(
    (mut row, spec_shape, action_overrides): (ItemTypeRow, Sql, Sql),
) -> Out<ItemTypeRow> {
    row.spec_shape = json_column(&spec_shape, "item_types.spec_shape")?;
    json_column(&action_overrides, "item_types.action_overrides")?;
    Ok(row)
}

/// `getItemType`.
fn item_type_row(connection: &Connection, id: &str) -> Out<Option<ItemTypeRow>> {
    let row = sql(connection
        .query_row(
            &format!("SELECT {ITEM_TYPE_COLUMNS} FROM item_types WHERE id = ?1"),
            [id],
            item_type_from,
        )
        .optional())?;
    row.map(parsed_type).transpose()
}

/// `listItemTypes(db, scope)`: oldest first, then by slug.
fn item_types_in(connection: &Connection, scope: Option<&str>) -> Out<Vec<ItemTypeRow>> {
    let filter = match scope {
        None => "project_id IS NULL",
        Some(_) => "project_id = ?1",
    };
    let mut statement = sql(connection.prepare(&format!(
        "SELECT {ITEM_TYPE_COLUMNS} FROM item_types WHERE {filter} ORDER BY created_at ASC, slug ASC"
    )))?;
    let rows = match scope {
        None => sql(statement.query_map([], item_type_from))?.collect::<Vec<_>>(),
        Some(scope) => sql(statement.query_map([scope], item_type_from))?.collect::<Vec<_>>(),
    };
    rows.into_iter().map(|row| parsed_type(sql(row)?)).collect()
}

/// `countItemsOfType`: archived ones included.
fn items_of_type(connection: &Connection, id: &str) -> Out<i64> {
    sql(connection.query_row(
        "SELECT count(*) FROM items WHERE type_id = ?1",
        [id],
        |row| row.get(0),
    ))
}

/// `EMPTY_SPEC_SHAPE`.
pub(crate) fn empty_spec_shape() -> Value {
    json!({ "type": "object", "properties": {}, "required": [] })
}

/// `SpecShapeSchema.safeParse`: loose at both levels, defaults filled in. `None` where it fails.
pub(crate) fn parse_spec_shape(raw: &Value) -> Option<Value> {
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
        Some(Value::Array(values)) => !values.is_empty() && values.iter().all(Value::is_string),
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

fn nonempty_string(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.is_empty())
}

// ---------------------------------------------------------------------------------------------
// repositories:remove and workspaces:remove

/// `removeRepositoryCommand`.
fn remove_repository(connection: &Connection, _now: i64, id: String) -> Out<Written> {
    match workspace(connection, &id)? {
        Some(repository) if repository.kind.as_deref() == Some(GIT_WORKTREE_KIND) => {
            remove_git_workspace(connection, repository)
        }
        _ => Ok(refused_removal("That repository no longer exists.")),
    }
}

/// `removeWorkspaceCommand`: the git kind is a repository's removal.
fn remove_workspace(connection: &Connection, _now: i64, id: String) -> Out<Written> {
    let Some(removed) = workspace(connection, &id)? else {
        return Ok(refused_removal("That workspace no longer exists."));
    };
    if removed.kind.as_deref() == Some(GIT_WORKTREE_KIND) {
        return remove_git_workspace(connection, removed);
    }
    let items = live_item_workspaces(connection, ItemsOf::Workspace(&removed.id))?.len();
    if items > 0 {
        return Ok(refused_removal(&format!(
            "{} still has {items} ticket(s), so it can't be removed — their run history is append-only and EO won't \
             delete it. Nothing on disk is touched by this either way.",
            removed.label
        )));
    }
    delete_workspace(connection, &removed.id)?;
    Ok((json!({ "ok": true, "problem": null }), true))
}

/// `removeRepositoryCommand` once the repository is found.
fn remove_git_workspace(connection: &Connection, repository: WorkspaceRow) -> Out<Written> {
    if let Some(project_id) = repository.project_id.as_deref().filter(|id| !id.is_empty())
        && let Some(project) = project_row(connection, project_id)?
        && !matches!(project.adopting_at, Sql::Null)
    {
        return Ok(refused_removal(&moving_project_refusal(&project)?));
    }
    let items = live_item_workspaces(connection, ItemsOf::Workspace(&repository.id))?.len();
    if items > 0 {
        return Ok(refused_removal(&format!(
            "{} still has {items} ticket(s), so it can't be removed — their run history is append-only and EO won't \
             delete it. The repository itself is never touched by this either way.",
            repository.label
        )));
    }
    delete_workspace(connection, &repository.id)?;
    Ok((json!({ "ok": true, "problem": null }), true))
}

fn refused_removal(problem: &str) -> Written {
    (json!({ "ok": false, "problem": problem }), false)
}

/// `deleteWorkspace`: every step that named it lets go, then the row.
fn delete_workspace(connection: &Connection, id: &str) -> Out<()> {
    if id != NO_WORKSPACE {
        sql(connection.execute(
            "UPDATE pipeline_steps SET workspace_id = NULL WHERE workspace_id = ?1",
            [id],
        ))?;
    }
    sql(connection.execute("DELETE FROM workspaces WHERE id = ?1", [id]))?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Projects and workspaces, as the repositories read them.

/// One `projects` row, as `getProject` reads it.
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

const PROJECT_COLUMNS: &str =
    "id, name, key_prefix, managed_at, kept_local_at, adopting_at, archived_at";

fn project_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<(Sql, ProjectRow)> {
    Ok((
        row.get(0)?,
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
}

fn with_id((id, project): (Sql, ProjectRow)) -> Out<ProjectRow> {
    Ok(ProjectRow {
        id: text(&id, "projects.id")?,
        ..project
    })
}

/// `getProject`.
fn project_row(connection: &Connection, id: &str) -> Out<Option<ProjectRow>> {
    let row = sql(connection
        .query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
            [id],
            project_from,
        )
        .optional())?;
    row.map(with_id).transpose()
}

/// `activeProjectId`: the stored project when it is live, else the oldest live one.
fn active_project_id(connection: &Connection) -> Out<Option<String>> {
    let mut statement = sql(connection.prepare_cached(&format!(
        "SELECT {PROJECT_COLUMNS} FROM projects ORDER BY created_at ASC"
    )))?;
    let rows = sql(statement.query_map([], project_from))?;
    let mut live = Vec::new();
    for row in rows {
        let project = with_id(sql(row)?)?;
        if project.live() {
            live.push(project.id);
        }
    }
    let Some(first) = live.first().cloned() else {
        return Ok(None);
    };
    let stored = setting(connection, ACTIVE_PROJECT_KEY)?;
    Ok(Some(
        live.into_iter()
            .find(|id| matches!(&stored, Some(Value::String(stored)) if stored == id))
            .unwrap_or(first),
    ))
}

/// `previewProjectId`: the remembered project, while it exists. A number is bound as a double;
/// a value better-sqlite3 cannot bind throws.
fn preview_project_id(connection: &Connection) -> Out<Option<String>> {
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

/// `toView` in `ipc/projectCommands.ts`, held to `ProjectViewSchema`: no cost, which only the
/// list adds.
fn project_view(connection: &Connection, project: &ProjectRow) -> Out<Value> {
    let mut statement = sql(connection.prepare_cached(
        "SELECT id FROM workspaces WHERE project_id = ?1 ORDER BY position ASC, id ASC",
    ))?;
    let ids = sql(statement.query_map([&project.id], |row| row.get::<_, Sql>(0)))?;
    let mut repository_ids = Vec::new();
    for id in ids {
        let id = text(&sql(id)?, "workspaces.id")?;
        // `projectWorkspaceList` reads each with `getWorkspace`, which throws on a configuration
        // its kind refuses.
        if let Some(member) = workspace(connection, &id)? {
            repository_ids.push(Value::String(member.id));
        }
    }
    let item_count = live_item_workspaces(connection, ItemsOf::Project(&project.id))?.len();
    let preview = preview_project_id(connection)?;
    Ok(json!({
        "id": project.id,
        "name": text(&project.name, "projects.name")?,
        "keyPrefix": text(&project.key_prefix, "projects.key_prefix")?,
        "repositoryIds": repository_ids,
        "itemCount": item_count,
        "managedAt": nullable_number(&project.managed_at, "projects.managed_at")?,
        "keptLocalAt": nullable_number(&project.kept_local_at, "projects.kept_local_at")?,
        "adoptingAt": nullable_number(&project.adopting_at, "projects.adopting_at")?,
        "archivedAt": nullable_number(&project.archived_at, "projects.archived_at")?,
        "preview": preview.as_deref() == Some(project.id.as_str()),
        "costCents": 0,
    }))
}

/// `toView(db, getProject(db, id))` (rust/W8.md LB-1, `projects:create` and the move): the
/// project as the contract shows it, `None` for one that is not here.
pub(crate) fn project_view_of(connection: &Connection, id: &str) -> Out<Option<Value>> {
    match project_row(connection, id)? {
        Some(project) => project_view(connection, &project).map(Some),
        None => Ok(None),
    }
}

/// One `workspaces` row, as `getWorkspace` reads it.
pub(crate) struct WorkspaceRow {
    id: String,
    project_id: Option<String>,
    kind: Option<String>,
    /// `workspaceLabel`.
    label: String,
}

/// `getWorkspace`: the row, its configuration parsed by its kind (which throws where the kind's
/// schema refuses it).
pub(crate) fn workspace(connection: &Connection, id: &str) -> Out<Option<WorkspaceRow>> {
    let row: Option<(Sql, Sql, Sql, Sql)> = sql(connection
        .query_row(
            "SELECT id, project_id, kind, config FROM workspaces WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional())?;
    let Some((id, project_id, kind, config)) = row else {
        return Ok(None);
    };
    let config = json_column(&config, "workspaces.config")?;
    let kind = match kind {
        Sql::Text(kind) => Some(kind),
        _ => None,
    };
    let label = match kind.as_deref() {
        Some(GIT_WORKTREE_KIND) if git_config_parses(&config) => {
            config["name"].as_str().unwrap_or("").to_owned()
        }
        Some(FOLDER_KIND) if folder_config_parses(&config) => {
            config["path"].as_str().unwrap_or("").to_owned()
        }
        Some(GIT_WORKTREE_KIND | FOLDER_KIND) => {
            return Err("workspaces.config: refused by its kind's schema".into());
        }
        Some(other) => other.to_owned(),
        None => return Err("workspaces.kind: not text".into()),
    };
    let project_id = match project_id {
        Sql::Null => None,
        other => Some(text(&other, "workspaces.project_id")?),
    };
    Ok(Some(WorkspaceRow {
        id: text(&id, "workspaces.id")?,
        project_id,
        kind,
        label,
    }))
}

/// Which live items `listItemsForProject` or `listItems` reads.
enum ItemsOf<'a> {
    Project(&'a str),
    Workspace(&'a str),
}

/// The live items of a project or a workspace whose type exists, as their workspace ids. Each is
/// hydrated as the TypeScript hydrates it, so a `spec` or an extension that is not JSON throws.
fn live_item_workspaces(connection: &Connection, of: ItemsOf<'_>) -> Out<Vec<Option<String>>> {
    let (column, id) = match of {
        ItemsOf::Project(id) => ("project_id", id),
        ItemsOf::Workspace(id) => ("workspace_id", id),
    };
    let live = format!(
        "FROM items INNER JOIN item_types ON items.type_id = item_types.id \
         WHERE items.archived_at IS NULL AND items.{column} = ?1"
    );
    let mut statement =
        sql(connection.prepare(&format!("SELECT items.workspace_id, items.spec {live}")))?;
    let rows = sql(statement.query_map([id], |row| {
        Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?))
    }))?;
    let mut workspaces = Vec::new();
    for row in rows {
        let (workspace_id, spec) = sql(row)?;
        json_column(&spec, "items.spec")?;
        workspaces.push(match workspace_id {
            Sql::Text(id) => Some(id),
            _ => None,
        });
    }
    if !workspaces.is_empty() {
        let mut statement = sql(connection.prepare(&format!(
            "SELECT data FROM item_extensions WHERE item_id IN (SELECT items.id {live})"
        )))?;
        let rows = sql(statement.query_map([id], |row| row.get::<_, Sql>(0)))?;
        for row in rows {
            json_column(&sql(row)?, "item_extensions.data")?;
        }
    }
    Ok(workspaces)
}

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
    let path = js_trim(path);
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

// ---------------------------------------------------------------------------------------------
// Columns, as drizzle reads them.

/// `getSetting(db, key, …)` before the fallback: the stored JSON, or `None` without a row.
fn setting(connection: &Connection, key: &str) -> Out<Option<Value>> {
    let value: Option<Sql> = sql(connection
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional())?;
    value.map(|value| json_column(&value, key)).transpose()
}

/// A `{ mode: "json" }` column: `JSON.parse` of what is stored, its numbers JavaScript's.
fn json_column(value: &Sql, what: &str) -> Out<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        #[allow(clippy::cast_precision_loss)]
        Sql::Integer(value) => Ok(js::number(*value as f64)),
        Sql::Real(value) => Ok(js::number(*value)),
        Sql::Text(text) => serde_json::from_str::<Value>(text)
            .map(js_numbers)
            .map_err(|error| format!("{what}: {error}")),
        Sql::Blob(_) => Err(format!("{what}: a blob is not JSON")),
    }
}

/// A parsed document whose numbers are JavaScript's (`JSON.parse` reads every one as a double).
fn js_numbers(value: Value) -> Value {
    match value {
        Value::Number(value) => value.as_f64().map_or(Value::Null, js::number),
        Value::Array(values) => Value::Array(values.into_iter().map(js_numbers).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, js_numbers(value)))
                .collect(),
        ),
        other => other,
    }
}

/// A text column `z.string()` accepts.
fn text(value: &Sql, what: &str) -> Out<String> {
    match value {
        Sql::Text(text) => Ok(text.clone()),
        _ => Err(format!("{what}: not text")),
    }
}

/// A text column `z.string().min(1)` accepts.
fn nonempty_text(value: &Sql, what: &str) -> Out<String> {
    match text(value, what)? {
        text if text.is_empty() => Err(format!("{what}: empty")),
        text => Ok(text),
    }
}

/// An integer column `z.number().nullable()` accepts.
fn nullable_number(value: &Sql, what: &str) -> Out<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        #[allow(clippy::cast_precision_loss)]
        Sql::Integer(value) => Ok(js::number(*value as f64)),
        Sql::Real(value) if value.is_finite() => Ok(js::number(*value)),
        _ => Err(format!("{what}: not a number")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_as_to_slug_does() {
        assert_eq!(to_slug("  Customer name "), "customer_name");
        assert_eq!(to_slug("__A--b__"), "a_b");
        assert_eq!(to_slug("Ünïcode Ök"), "n_code_k");
        assert_eq!(to_slug("!!!"), "");
    }

    #[test]
    fn orders_index_keys_first_as_json_stringify_does() {
        let field = |name: &str| FieldDraft {
            name: name.into(),
            kind: FieldKind::Number,
            required: false,
        };
        let shape = spec_shape_from_fields(&[field("b"), field("10"), field("2"), field("007")]);
        assert_eq!(
            shape.to_string(),
            r#"{"type":"object","properties":{"2":{"type":"number"},"10":{"type":"number"},"b":{"type":"number"},"007":{"type":"number"}},"required":[]}"#
        );
    }
}
