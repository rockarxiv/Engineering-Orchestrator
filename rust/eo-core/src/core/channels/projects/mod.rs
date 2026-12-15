//! W8 LB-1 (rust/W8.md): a project made, and a project moved to the organisation's record
//! (`ipc/projectCommands.ts`, `record/adopt.ts`, `db/repos/projectMoveRepo.ts`' reading half).
//!
//! - `projects:create` — `createProjectCommand`: the name and prefix held to their rules, the
//!   repositories it takes checked, the row with its item types (`createProject`, the one project
//!   writer the gallery makes its projects with too), the shared pipelines settled, and, on a
//!   machine signed in to an organisation, the move made at once.
//! - `projects:undecided` — `undecidedProjectsCommand`: the projects nobody has kept or moved.
//! - `projects:moveToRecord` — `moveProjectToRecordCommand` and [`moving`]'s
//!   `moveProjectToRecord`, through [`moving::Handover`]: over this machine's sign-in in
//!   [`DeviceHandover`], and a recording's answers in the replay.
//!
//! - `itemTypes:update` — `record.updateItemType(input)`: the organisation's record for a type on
//!   a moved project, this database's `updateItemTypeCommand` otherwise.
//!
//! The record's half, `record:adopt`, is `super::record::adopt`; of `itemTypes:update`,
//! `record:updateItemType` in `super::record::items`.

pub mod moving;
pub mod reads;

use std::rc::Rc;

use serde_json::{Value, json};

use super::commands::field;
use super::live::LiveSupervisor;
use super::record::shape::{self, Shape};
use crate::core::record::remote_record::LocalFuture;
use crate::core::store::sql::{all, bound};
use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::{check_void, ok, refused};
use moving::Handover;

/// The channels answered here.
pub const CHANNELS: [&str; 4] = [
    "projects:create",
    "projects:undecided",
    "projects:moveToRecord",
    "itemTypes:update",
];

/// `KEEP_OR_MOVE_LINE` (`packages/core/src/record.ts`).
pub const KEEP_OR_MOVE_LINE: &str = "These projects are on this machine. EO will leave them here unless you say otherwise — \
     a kept project keeps running on this machine exactly as it does now.";

/// `PERSON_NAME_KEY` (`managed/session.ts`).
const PERSON_NAME_KEY: &str = "managed.personName";

/// `toView(db, getProject(db, id))`, or null for a project that is not here.
fn view_of(store: &Store, project_id: &str) -> Outcome<Value> {
    let view = store.read(|c| {
        crate::ported::projects_writes::project_view_of(c, project_id)
            .map_err(crate::core::store::refuse)
    })?;
    Ok(view.unwrap_or(Value::Null))
}

/// `createProject(db, { name, keyPrefix, workspaceIds })`: the row, each workspace in the order
/// named, and the project's own copy of the installation's item types, in one transaction.
pub fn create_project(
    store: &Store,
    name: &str,
    key_prefix: &str,
    workspace_ids: &[String],
) -> Outcome<String> {
    let id = store.new_id();
    let now = store.now();
    let writer = std::sync::Arc::clone(store.writer());
    store.write(|c| {
        c.execute(
            "INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) VALUES (?1, ?2, ?3, NULL, ?4, ?4)",
            rusqlite::params![id, name, key_prefix, now],
        )?;
        for (position, workspace_id) in workspace_ids.iter().enumerate() {
            crate::ported::projects_writes::update_workspace_project(
                c,
                now,
                workspace_id,
                Some(&id),
                i64::try_from(position).unwrap_or(i64::MAX),
            )
            .map_err(crate::core::store::refuse)?;
        }
        crate::ported::workspaces::copy_item_types_minting(c, now, &id, &|| writer.new_id())
            .map_err(|error| crate::core::store::refuse(error.0))?;
        Ok(())
    })?;
    Ok(id)
}

/// `ProjectsCreatePayload`.
fn create_shape() -> Shape {
    Shape::Object(vec![
        ("name", Shape::Filled),
        ("keyPrefix", Shape::Filled),
        (
            "repositoryIds",
            shape::or(shape::list(Shape::Text), || json!([])),
        ),
    ])
}

/// `itemTypes:update`'s request: `id`, then what changes; `fields` as `SpecFieldDraftSchema`
/// writes each, and `actionOverrides` read only so that sending it is refused, naming it.
fn update_item_type_shape() -> Shape {
    Shape::Object(vec![
        ("id", Shape::Text),
        ("label", shape::optional(Shape::Filled)),
        ("plural", shape::optional(Shape::Filled)),
        ("container", shape::optional(Shape::Flag)),
        (
            "fields",
            shape::optional(shape::list(Shape::Object(vec![
                ("name", Shape::Filled),
                (
                    "kind",
                    Shape::OneOf(&["string", "number", "boolean", "string list"]),
                ),
                ("required", Shape::Flag),
            ]))),
        ),
        ("actionOverrides", Shape::Unknown),
    ])
}

/// `record.updateItemType(input)` (EO-735): a type on a project the organisation's record holds
/// changed there and copied here; any other, here (`updateItemTypeCommand`).
pub async fn update_item_type(store: &Store, input: &Value) -> Outcome<Value> {
    if let Some(record) = crate::core::record::device_record::installed()
        && let Some(answer) = record.update_item_type(input).await
    {
        return answer;
    }
    crate::core::roles::item_type_commands::update_item_type_command(store, input)
}

/// `{ projectId: z.string() }`.
fn project_id_shape() -> Shape {
    Shape::Object(vec![("projectId", Shape::Text)])
}

/// `/^[A-Z][A-Z0-9]*$/`.
fn prefix_reads(prefix: &str) -> bool {
    let mut characters = prefix.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_uppercase())
        && characters.all(|rest| rest.is_ascii_uppercase() || rest.is_ascii_digit())
}

/// `createProjectCommand(db, input, handover)`.
pub async fn create_project_command(
    store: &Store,
    input: &Value,
    handover: Option<&dyn Handover>,
) -> Outcome<Value> {
    let name = crate::ported::js_trim(field(input, "name").as_str().unwrap_or_default()).to_owned();
    let key_prefix = crate::ported::js_trim(field(input, "keyPrefix").as_str().unwrap_or_default())
        .to_uppercase();
    let refuse =
        |problem: String| -> Outcome<Value> { Ok(json!({ "ok": false, "problem": problem })) };
    if name.is_empty() {
        return refuse("A project needs a name.".into());
    }
    if !prefix_reads(&key_prefix) {
        return refuse(
            "A key prefix is letters and digits, starting with a letter — SHOP, WEB2.".into(),
        );
    }
    let taken = store.read(|c| {
        crate::ported::workspaces::taken_key_prefixes(c)
            .map_err(|error| crate::core::store::refuse(error.0))
    })?;
    if taken.contains(&key_prefix) {
        return refuse(format!(
            "{key_prefix} is already in use by another project, and a prefix numbers exactly one project's tickets."
        ));
    }

    let mut workspace_ids: Vec<String> = Vec::new();
    for id in field(input, "repositoryIds")
        .as_array()
        .into_iter()
        .flatten()
    {
        let id = id.as_str().unwrap_or_default().to_owned();
        if !workspace_ids.contains(&id) {
            workspace_ids.push(id);
        }
    }
    let mut missing = Vec::new();
    for id in &workspace_ids {
        let here = store.read(|c| {
            crate::ported::projects_writes::workspace(c, id)
                .map(|found| found.is_some())
                .map_err(crate::core::store::refuse)
        })?;
        if !here {
            missing.push(format!("\"{id}\""));
        }
    }
    if !missing.is_empty() {
        return refuse(format!(
            "EO has no repository with id {}. Call repositories:list for the ones it has, or attach it first. Nothing was created.",
            missing.join(", ")
        ));
    }
    for id in &workspace_ids {
        let stranded = store.read(|c| {
            crate::ported::projects_writes::move_refusal(c, id, "")
                .map_err(crate::core::store::refuse)
        })?;
        if let Some(stranded) = stranded {
            return refuse(format!("{stranded} Nothing was created."));
        }
    }

    let project_id = create_project(store, &name, &key_prefix, &workspace_ids)?;
    let now = store.now();
    store.write(|c| {
        crate::ported::workspaces::settle_seeded_pipelines(c, now, &project_id)
            .map_err(|error| crate::core::store::refuse(error.0))
    })?;
    let Some(handover) = handover.filter(|handover| handover.signed_in()) else {
        return Ok(json!({ "ok": true, "project": view_of(store, &project_id)?, "problem": null }));
    };

    let moved = move_project_to_record_command(store, handover, &project_id).await?;
    if let Some(problem) = field(&moved, "problem").as_str() {
        return Ok(json!({
            "ok": true,
            "project": view_of(store, &project_id)?,
            "problem": format!(
                "\"{name}\" was created here, and EO could not hand it to your organisation: {problem} \
                 It is on this machine for now, and you can move it from Settings when the record is reachable."
            ),
        }));
    }
    Ok(json!({ "ok": true, "project": view_of(store, &project_id)?, "problem": null }))
}

/// `undecidedProjectsCommand(context)`.
pub fn undecided_projects_command(store: &Store, handover: &dyn Handover) -> Outcome<Value> {
    if !handover.signed_in() {
        return Ok(json!({ "projects": [], "line": KEEP_OR_MOVE_LINE }));
    }
    let preview = store.read(crate::core::channels::gallery::using::preview_project_id)?;
    let undecided = store.read(|c| {
        all(
            c,
            "SELECT id FROM projects WHERE (projects.managed_at IS NULL AND projects.kept_local_at IS NULL) \
             ORDER BY projects.created_at ASC",
            &[],
        )
    })?;
    let mut projects = Vec::new();
    for row in undecided {
        let id = crate::core::store::sql::text(&row[0]).unwrap_or_default();
        if preview.as_deref() == Some(id.as_str()) {
            continue;
        }
        projects.push(view_of(store, &id)?);
    }
    Ok(json!({ "projects": projects, "line": KEEP_OR_MOVE_LINE }))
}

/// `moveProjectToRecordCommand(context, payload)`.
pub async fn move_project_to_record_command(
    store: &Store,
    handover: &dyn Handover,
    project_id: &str,
) -> Outcome<Value> {
    let exists = store.read(|c| {
        crate::core::store::sql::first(
            c,
            "SELECT id FROM projects WHERE projects.id = ?1",
            &[bound(project_id)],
        )
    })?;
    if exists.is_none() {
        return Ok(
            json!({ "project": null, "moved": null, "problem": "EO has no project with that id." }),
        );
    }
    // The view as it stood before the move, which a refused move answers with.
    let before = view_of(store, project_id)?;
    let Some(person_id) = handover.person_id() else {
        return Ok(json!({
            "project": before,
            "moved": null,
            "problem": "EO is not signed in to an organisation, so there is no record to move this project to.",
        }));
    };
    let person_name = handover.person_name();
    match moving::move_project_to_record(
        store,
        handover,
        project_id,
        &person_id,
        person_name.as_deref(),
    )
    .await?
    {
        Err(problem) => Ok(json!({ "project": before, "moved": null, "problem": problem })),
        Ok(moved) => {
            Ok(json!({ "project": view_of(store, project_id)?, "moved": moved, "problem": null }))
        }
    }
}

/// This machine's sign-in as a move asks it (`keepOrMove` in `ipc/handlers.ts`): the device
/// record the core's supervisor installed, and the running supervisor's file store.
pub struct DeviceHandover {
    pub store: Rc<Store>,
    pub supervisor: Rc<dyn LiveSupervisor>,
}

impl DeviceHandover {
    fn signed_in_as(&self) -> Option<(String, String)> {
        let record = crate::core::record::device_record::installed()?;
        match record.session().status(&self.store) {
            Ok(crate::core::record::session::SessionStatus::SignedIn { person_id, .. }) => {
                let name = self
                    .store
                    .read(|c| {
                        crate::core::repo::settings::get_setting(c, PERSON_NAME_KEY, &json!(""))
                    })
                    .ok()
                    .and_then(|name| name.as_str().map(str::to_owned))
                    .unwrap_or_default();
                Some((person_id.as_str().unwrap_or_default().to_owned(), name))
            }
            _ => None,
        }
    }
}

impl Handover for DeviceHandover {
    fn signed_in(&self) -> bool {
        crate::core::record::device_record::installed().is_some_and(|record| record.linked())
    }

    fn person_id(&self) -> Option<String> {
        self.signed_in_as()
            .map(|(id, _)| id)
            .filter(|id| !id.is_empty())
    }

    fn person_name(&self) -> Option<String> {
        self.signed_in_as().map(|(_, name)| name)
    }

    fn send(&self, request: Value) -> LocalFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let Some(record) = crate::core::record::device_record::installed() else {
                return Err("EO is not signed in to an organisation.".to_owned());
            };
            let mut payload = json!({ "deviceId": record.device_id() });
            for key in ["project", "keyNextValue", "final", "abandon", "page"] {
                payload[key] = field(&request, key).clone();
            }
            let Some(asking) = record.request("record:adopt", payload) else {
                return Err("EO is not signed in to an organisation.".to_owned());
            };
            let answer = asking.await?;
            if field(&answer, "ok") != &Value::Bool(true) {
                let message = field(field(&answer, "error"), "message");
                return Err(message.as_str().unwrap_or_default().to_owned());
            }
            let data = field(&answer, "data");
            if let Some(problem) = field(data, "problem").as_str() {
                return Err(problem.to_owned());
            }
            Ok(field(data, "accepted").clone())
        })
    }

    fn has_files(&self) -> bool {
        self.supervisor.attachments().is_some()
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }
}

/// `channel`'s answer to `payload`, in the envelope, with the pushes its registration makes;
/// `None` for a channel not held here.
pub fn answer_later(
    store: Rc<Store>,
    handover: Rc<dyn Handover>,
    channel: &str,
    payload: Option<&Value>,
) -> Option<crate::core::supervisor::seams::LocalFuture<Value>> {
    let checked = match channel {
        "projects:create" => shape::checked(&create_shape(), payload),
        "projects:moveToRecord" => shape::checked(&project_id_shape(), payload),
        "projects:undecided" => check_void(payload).map(|()| Value::Null),
        "itemTypes:update" => shape::checked(&update_item_type_shape(), payload),
        _ => return None,
    };
    let channel = channel.to_owned();
    let input = match checked {
        Ok(input) => input,
        Err(issues) => return Some(Box::pin(std::future::ready(refused(&channel, issues)))),
    };
    Some(Box::pin(async move {
        let answered = match channel.as_str() {
            "projects:create" => {
                let created = create_project_command(&store, &input, Some(handover.as_ref())).await;
                // `announce`: a project made is every screen's business.
                if let Ok(created) = &created
                    && field(created, "ok") == &Value::Bool(true)
                {
                    store.push("config:changed", json!({}));
                }
                created
            }
            "projects:moveToRecord" => {
                let project_id = field(&input, "projectId")
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let moved =
                    move_project_to_record_command(&store, handover.as_ref(), &project_id).await;
                if moved.is_ok() {
                    store.push("config:changed", json!({}));
                    store.push("items:changed", json!({}));
                }
                moved
            }
            "itemTypes:update" => update_item_type(&store, &input).await,
            _ => undecided_projects_command(&store, handover.as_ref()),
        };
        match answered {
            Ok(data) => ok(data),
            Err(Thrown(error)) => {
                eprintln!("[eo-core] {channel} could not be answered: {error}");
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        }
    }))
}
