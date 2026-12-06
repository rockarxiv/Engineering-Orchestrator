//! `gallery/commands.ts`: "Use this" (`useTemplate`) and Preview (`previewTemplate`), with the
//! project each lands on (`templateTargetProjectId`, `previewProjectId`).

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use super::import::{create_agent, document_boards, import_pipeline, judged_here};
use super::preflight::document_steps;
use super::templates::Template;
use crate::core::repo::agents::list_agents;
use crate::core::repo::pipelines::{get_pipeline, list_pipelines, list_steps_for_pipeline};
use crate::core::repo::projects::{get_project, project_workspace_list};
use crate::core::repo::settings::{get_setting, set_setting};
use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::agents_writes::js_stringify;

/// `PREVIEW_PROJECT_KEY`.
pub const PREVIEW_PROJECT_KEY: &str = "gallery.previewProjectId";
/// `PREVIEW_PROJECT_NAME`.
const PREVIEW_PROJECT_NAME: &str = "Preview";
/// `PREVIEW_KEY_PREFIX`.
const PREVIEW_KEY_PREFIX: &str = "PRV";
/// `PREVIEW_PIPELINES_KEY`.
const PREVIEW_PIPELINES_KEY: &str = "gallery.previewPipelines";
/// `PREVIEW_AGENT_KEY`.
const PREVIEW_AGENT_KEY: &str = "eoPreviewAgent";
/// `ACTIVE_PROJECT_KEY`.
const ACTIVE_PROJECT_KEY: &str = "ui.activeProjectId";
/// `firstRun.ts`' `DONE_KEY`.
const FIRST_RUN_DONE_KEY: &str = "firstRun.doneAt";
/// `firstRun.ts`' `INSTALLED_KEY`.
const FIRST_RUN_PROJECT_KEY: &str = "firstRun.projectId";
/// `FOLDER_KIND`.
pub const FOLDER_KIND: &str = "folder";

fn thrown(error: impl std::fmt::Display) -> Thrown {
    Thrown(error.to_string())
}

fn fault(error: crate::ported::workspaces::Fault) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(error.0.into())
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// `listProjects(db)`: oldest first.
pub fn list_projects(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    let mut statement = connection.prepare("SELECT id FROM projects ORDER BY created_at ASC")?;
    let ids = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut projects = Vec::new();
    for id in ids {
        if let Some(project) = get_project(connection, &id)? {
            projects.push(project);
        }
    }
    Ok(projects)
}

/// `previewProjectId(db)`.
pub fn preview_project_id(connection: &Connection) -> rusqlite::Result<Option<String>> {
    let remembered = get_setting(connection, PREVIEW_PROJECT_KEY, &Value::Null)?;
    let Some(remembered) = remembered.as_str() else {
        return Ok(None);
    };
    Ok(get_project(connection, remembered)?
        .and_then(|project| project["id"].as_str().map(str::to_owned)))
}

/// `templateTargetProjectId(db)`.
pub fn template_target_project_id(connection: &Connection) -> rusqlite::Result<Option<String>> {
    let preview = preview_project_id(connection)?;
    let real: Vec<String> = list_projects(connection)?
        .into_iter()
        .filter(|project| project["archivedAt"].is_null())
        .filter_map(|project| project["id"].as_str().map(str::to_owned))
        .filter(|id| Some(id) != preview.as_ref())
        .collect();
    if real.is_empty() {
        return Ok(None);
    }
    let shown = crate::ported::items::active_project_id(connection)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
    Ok(real
        .iter()
        .find(|id| Some(*id) == shown.as_ref())
        .or_else(|| real.first())
        .cloned())
}

/// `isPreviewAgent(agent)`.
fn is_preview(agent: &Value) -> Outcome<bool> {
    core_domain_rs::port::is_preview_agent(agent.clone()).map_err(thrown)
}

/// `createProject(db, { name, keyPrefix, managed: false })`: the row and its own copy of the
/// installation's item types.
fn create_project(store: &Store, name: &str, key_prefix: &str) -> Outcome<String> {
    let id = store.new_id();
    let now = store.now();
    store.write(|connection| {
        connection.execute(
            "INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) \
             VALUES (?1, ?2, ?3, NULL, ?4, ?4)",
            rusqlite::params![id, name, key_prefix, now],
        )?;
        crate::ported::workspaces::copy_item_types(connection, now, &id).map_err(fault)?;
        Ok(())
    })?;
    Ok(id)
}

/// `createWorkspace(db, { projectId, kind: FOLDER_KIND, config: { path, perItemSubfolder: true },
/// position })`.
pub fn create_folder_workspace(store: &Store, project_id: &str, path: &str) -> Outcome<String> {
    let kind = rusqlite::types::Value::Text(FOLDER_KIND.into());
    let config = crate::ported::workspaces::parse_config(
        &kind,
        &json!({ "path": path, "perItemSubfolder": true }),
    )
    .ok_or_else(|| Thrown("a folder workspace its schema refuses".into()))?;
    if let Some(problem) = crate::ported::workspaces::folder_path_problem(path) {
        return Err(Thrown(problem));
    }
    let position = store
        .read(|connection| project_workspace_list(connection, project_id))?
        .len();
    let id = store.new_id();
    let now = store.now();
    store.write(|connection| {
        connection.execute(
            "INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            rusqlite::params![
                id,
                project_id,
                FOLDER_KIND,
                js_stringify(&Value::Object(config)),
                i64::try_from(position).unwrap_or(0),
                now
            ],
        )?;
        Ok(())
    })?;
    Ok(id)
}

/// `galleryBlanks(document)`.
pub fn gallery_blanks(document: &Value) -> Outcome<Vec<Value>> {
    desktop_gallery_rs::port::gallery_blanks(document.clone()).map_err(thrown)
}

/// `galleryRoleSlots(document)`.
pub fn gallery_role_slots(document: &Value) -> Outcome<Vec<Value>> {
    desktop_gallery_rs::port::gallery_role_slots(document.clone()).map_err(thrown)
}

/// `parseScheduleAnswer(text)`: `"monday 08:00"` or `"daily 08:00"`.
pub fn parse_schedule_answer(text: &str) -> Option<Value> {
    let text = crate::ported::js_trim(text);
    let mut parts = text
        .split(crate::ported::is_js_space)
        .filter(|part| !part.is_empty());
    let day = parts.next()?;
    let time = parts.next()?;
    if parts.next().is_some() || !day.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let (hour, minute) = time.split_once(':')?;
    let digits = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
    if !digits(hour) || !digits(minute) || hour.len() > 2 || minute.len() != 2 {
        return None;
    }
    let hour: u32 = hour.parse().ok()?;
    let minute: u32 = minute.parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    let day = day.to_ascii_lowercase();
    if day == "daily" {
        return Some(json!({ "kind": "daily", "hour": hour, "minute": minute }));
    }
    let weekday = [
        "sunday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ]
    .iter()
    .position(|name| *name == day)?;
    Some(json!({ "kind": "weekly", "weekday": weekday, "hour": hour, "minute": minute }))
}

/// `qualifiedItemType(type)`.
fn qualified(entry: &Value) -> String {
    format!(
        "{}:{}",
        entry["packSlug"].as_str().unwrap_or_default(),
        entry["slug"].as_str().unwrap_or_default()
    )
}

/// `jobItemType(document)`.
fn job_item_type(document: &Value) -> Option<String> {
    if !document["previewItem"].is_null() {
        return document["previewItem"]["type"].as_str().map(str::to_owned);
    }
    list(&document["itemTypes"]).first().map(qualified)
}

/// `pipelineNameClash(db, document, projectId)`.
fn pipeline_name_clash(
    connection: &Connection,
    document: &Value,
    project_id: &str,
) -> Outcome<Option<String>> {
    let lower =
        |name: &Value| crate::ported::js_trim(name.as_str().unwrap_or_default()).to_lowercase();
    let names: Vec<String> = document_boards(document)?
        .iter()
        .map(|board| lower(&board["pipeline"]["name"]))
        .collect();
    let pipelines = list_pipelines(connection, Some(&json!(project_id)), false)
        .map_err(|error| thrown(error.to_string()))?;
    Ok(pipelines
        .iter()
        .find(|pipeline| names.contains(&lower(&pipeline["name"])))
        .map(|pipeline| pipeline["name"].as_str().unwrap_or_default().to_owned()))
}

/// `roleSlotProblem(db, document, chosen)`.
fn role_slot_problem(
    connection: &Connection,
    slots: &[Value],
    chosen: &Map<String, Value>,
) -> rusqlite::Result<Option<String>> {
    for (step_id, person) in chosen {
        let person = person.as_str().unwrap_or_default();
        if crate::ported::js_trim(person).is_empty() {
            continue;
        }
        let Some(slot) = slots.iter().find(|slot| slot["stepId"] == step_id.as_str()) else {
            return Ok(Some(format!(
                "This template has no step called \"{step_id}\" for anybody to be put on."
            )));
        };
        let known = connection
            .query_row("SELECT 1 FROM people WHERE id = ?1", [person], |_| Ok(()))
            .map(|()| true)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(false),
                other => Err(other),
            })?;
        if !known {
            return Ok(Some(format!(
                "\"{}\" names somebody EO does not know. Choose a person from the list.",
                slot["name"].as_str().unwrap_or_default()
            )));
        }
    }
    Ok(None)
}

/// `pipelineAlreadyHere(db, document)`: the unadopted pipeline this document is an export of,
/// on an installation with nothing of its own yet.
fn pipeline_already_here(connection: &Connection, document: &Value) -> Outcome<Option<String>> {
    let steps = list(&document["steps"]);
    if steps.is_empty() {
        return Ok(None);
    }
    let preview = preview_project_id(connection).map_err(thrown)?;
    let projects = list_projects(connection).map_err(thrown)?;
    if projects
        .iter()
        .any(|project| project["id"].as_str() != preview.as_deref())
    {
        return Ok(None);
    }
    let mut live = Vec::new();
    for agent in list_agents(connection).map_err(thrown)? {
        if agent["archivedAt"].is_null() && !is_preview(&agent)? {
            live.push(agent);
        }
    }
    for step in document_steps(document)? {
        if step["type"] == "agent"
            && !step["ownerRole"].is_null()
            && !live.iter().any(|agent| agent["role"] == step["ownerRole"])
        {
            return Ok(None);
        }
    }
    for entry in list(&document["itemTypes"]) {
        let here = connection
            .query_row(
                "SELECT 1 FROM item_types WHERE project_id IS NULL AND pack_slug = ?1 AND slug = ?2 LIMIT 1",
                rusqlite::params![entry["packSlug"].as_str(), entry["slug"].as_str()],
                |_| Ok(()),
            )
            .map(|()| true)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(false),
                other => Err(other),
            })
            .map_err(thrown)?;
        if !here {
            return Ok(None);
        }
    }
    let wanted: Vec<&str> = steps
        .iter()
        .filter_map(|step| step["id"].as_str())
        .collect();
    for pipeline in list_pipelines(connection, None, false).map_err(thrown)? {
        if !pipeline["projectId"].is_null() {
            continue;
        }
        let id = pipeline["id"].as_str().unwrap_or_default();
        let held = list_steps_for_pipeline(connection, id).map_err(thrown)?;
        if held.len() != wanted.len() {
            continue;
        }
        if held
            .iter()
            .all(|step| step["id"].as_str().is_some_and(|id| wanted.contains(&id)))
        {
            return Ok(Some(id.to_owned()));
        }
    }
    Ok(None)
}

/// What `useTemplate` answers.
pub enum Used {
    /// `{ ok: true, projectId, pipelineId, jobId }`.
    Done {
        project_id: String,
        pipeline_id: String,
        job_id: Option<String>,
    },
    /// `{ ok: false, reason }`.
    Refused(String),
    /// Not judged here: the channel is the backend's.
    Back,
}

/// `useTemplate(db, input)`'s input.
pub struct UseInput<'a> {
    pub template: &'a Template,
    pub answers: &'a Map<String, Value>,
    pub role_slots: &'a Map<String, Value>,
    pub project_name: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub signed_in: &'a [String],
    pub agents: &'a Map<String, Value>,
}

/// A refusal raised inside the install's transaction (`UseRefused`), or a failure.
enum Failed {
    Refused(String),
    Back,
    Thrown(Thrown),
}

impl From<Thrown> for Failed {
    fn from(error: Thrown) -> Self {
        Failed::Thrown(error)
    }
}

/// `useTemplate(db, input)`, inside the caller's transaction (the colleagues' rows and the install
/// are one): nothing it refuses has been written.
pub fn use_template(store: &Store, input: &UseInput<'_>) -> Outcome<Used> {
    let document = &input.template.document;
    let blanks = gallery_blanks(document)?;
    let existing = match input.project_id {
        None => None,
        Some(id) => match store.read(|connection| get_project(connection, id))? {
            Some(project) => Some(project),
            None => return Ok(Used::Refused("That project no longer exists.".into())),
        },
    };
    let answered = |blank: &Value| -> String {
        let key = blank["key"].as_str().unwrap_or_default();
        input.answers.get(key).and_then(Value::as_str).map_or_else(
            || blank["default"].as_str().unwrap_or_default().to_owned(),
            str::to_owned,
        )
    };
    let missing: Vec<String> = blanks
        .iter()
        .filter(|blank| {
            blank["required"] == true
                && !(existing.is_some() && blank["kind"] == "keyPrefix")
                && crate::ported::js_trim(&answered(blank)).is_empty()
        })
        .map(|blank| format!("\"{}\"", blank["label"].as_str().unwrap_or_default()))
        .collect();
    if !missing.is_empty() {
        return Ok(Used::Refused(format!(
            "{} still needs an answer.",
            missing.join(", ")
        )));
    }
    let answer = |kind: &str| -> Option<String> {
        blanks
            .iter()
            .find(|blank| blank["kind"] == kind)
            .map(|blank| crate::ported::js_trim(&answered(blank)).to_owned())
    };
    let key_prefix = answer("keyPrefix").unwrap_or_default().to_uppercase();
    match &existing {
        None => {
            let well_formed = key_prefix
                .chars()
                .next()
                .is_some_and(|first| first.is_ascii_uppercase())
                && key_prefix
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
            if !well_formed {
                return Ok(Used::Refused(
                    "A key prefix is letters and digits, starting with a letter — REP, DOC2."
                        .into(),
                ));
            }
            let taken = store.read(|connection| {
                crate::ported::workspaces::taken_key_prefixes(connection).map_err(fault)
            })?;
            if taken.contains(&key_prefix) {
                return Ok(Used::Refused(format!(
                    "{key_prefix} is already in use by another project, and a prefix numbers exactly one project's items."
                )));
            }
        }
        Some(project) => {
            let id = project["id"].as_str().unwrap_or_default();
            if let Some(clash) =
                store.read(|connection| Ok(pipeline_name_clash(connection, document, id)))??
            {
                return Ok(Used::Refused(format!(
                    "{} already has a pipeline called \"{clash}\". Rename or archive that one first, or use this template on another project.",
                    project["name"].as_str().unwrap_or_default()
                )));
            }
        }
    }

    let folder = answer("folder");
    if let Some(folder) = folder.as_deref().filter(|folder| !folder.is_empty())
        && let Some(problem) = crate::ported::workspaces::folder_path_problem(folder)
    {
        return Ok(Used::Refused(problem));
    }

    let schedule_text = answer("schedule").unwrap_or_default();
    let schedule = if schedule_text.is_empty() {
        None
    } else {
        match parse_schedule_answer(&schedule_text) {
            Some(schedule) => Some(schedule),
            None => {
                return Ok(Used::Refused(format!(
                    "\"{schedule_text}\" is not a day and a time — write it as \"monday 08:00\" or \"daily 08:00\"."
                )));
            }
        }
    };

    let inputs = desktop_gallery_rs::port::step_input_values(
        document.clone(),
        Value::Array(blanks.clone()),
        Value::Object(input.answers.clone()),
    )
    .map_err(thrown)?
    .0;
    if inputs["ok"] != true {
        let problems: Vec<&str> = list(&inputs["problems"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        return Ok(Used::Refused(problems.join(" ")));
    }
    let by_step: Vec<(String, Value)> = list(&inputs["byStep"]["$map"])
        .iter()
        .filter_map(|pair| Some((pair[0].as_str()?.to_owned(), pair[1].clone())))
        .collect();

    let slots = gallery_role_slots(document)?;
    if let Some(problem) =
        store.read(|connection| role_slot_problem(connection, &slots, input.role_slots))?
    {
        return Ok(Used::Refused(problem));
    }

    // Adopting the pipeline this document *is* (`adoptPipeline`, `adoptTemplateBoards`) is not
    // the core's yet: handed back before anything is written.
    if existing.is_none()
        && store
            .read(|connection| Ok(pipeline_already_here(connection, document)))??
            .is_some()
    {
        return Ok(Used::Back);
    }
    if !judged_here(document)? {
        return Ok(Used::Back);
    }

    let files = if schedule.is_some() {
        match job_item_type(document) {
            Some(files) => Some(files),
            None => {
                return Ok(Used::Refused(format!(
                    "\"{}\" asks when to run but ships no kind of work to file, so a job would have nothing to make.",
                    input.template.title
                )));
            }
        }
    } else {
        None
    };

    store.begin()?;
    let installed = install(
        store,
        input,
        existing.as_ref(),
        &key_prefix,
        folder.as_deref(),
        schedule.as_ref(),
        files.as_deref(),
        &by_step,
        &slots,
    );
    store.end(matches!(installed, Ok(Used::Done { .. })))?;
    match installed {
        Ok(used) => Ok(used),
        Err(Failed::Refused(reason)) => Ok(Used::Refused(reason)),
        Err(Failed::Back) => Ok(Used::Back),
        Err(Failed::Thrown(Thrown(error))) => Ok(Used::Refused(format!(
            "That template could not be installed: {error}"
        ))),
    }
}

/// The writes of `useTemplate`, in its transaction.
#[allow(clippy::too_many_arguments)]
fn install(
    store: &Store,
    input: &UseInput<'_>,
    existing: Option<&Value>,
    key_prefix: &str,
    folder: Option<&str>,
    schedule: Option<&Value>,
    files: Option<&str>,
    by_step: &[(String, Value)],
    slots: &[Value],
) -> Result<Used, Failed> {
    let template = input.template;
    let document = &template.document;
    let project_id = match existing {
        Some(project) => project["id"].as_str().unwrap_or_default().to_owned(),
        None => {
            let wanted = input.project_name.unwrap_or(&template.title);
            let name = crate::ported::js_trim(wanted);
            let name = if name.is_empty() {
                template.title.as_str()
            } else {
                name
            };
            create_project(store, name, key_prefix)?
        }
    };
    set_setting(store, ACTIVE_PROJECT_KEY, &json!(project_id))?;

    if let Some(folder) = folder.filter(|folder| !folder.is_empty()) {
        create_folder_workspace(store, &project_id, folder)?;
    }

    let imported = import_pipeline(
        store,
        document,
        Some(&project_id),
        input.signed_in,
        input.agents,
        false,
    )?;
    let imported = imported.map_err(Failed::Refused)?;
    if existing.is_none() {
        let now = store.now();
        store.write(|connection| {
            crate::ported::workspaces::settle_seeded_pipelines(connection, now, &project_id)
                .map_err(fault)
        })?;
    }
    let installed = |id: &str| -> Option<&str> {
        imported
            .step_ids
            .iter()
            .find(|(held, _)| held == id)
            .map(|(_, own)| own.as_str())
    };

    // `writeStepInputs`.
    for (step_id, inputs) in by_step {
        if let Some(target) = installed(step_id) {
            let text = js_stringify(inputs);
            store.write(|connection| {
                connection.execute(
                    "UPDATE pipeline_steps SET inputs = ?1 WHERE id = ?2",
                    [&text, target],
                )?;
                Ok(())
            })?;
        }
    }
    // `claimHumanSteps`.
    for slot in slots {
        let step_id = slot["stepId"].as_str().unwrap_or_default();
        let Some(person) = input.role_slots.get(step_id).and_then(Value::as_str) else {
            continue;
        };
        if person.is_empty() {
            continue;
        }
        if let Some(target) = installed(step_id) {
            store.write(|connection| {
                connection.execute(
                    "UPDATE pipeline_steps SET owner_person_id = ?1 WHERE id = ?2",
                    [person, target],
                )?;
                Ok(())
            })?;
        }
    }

    let mut job_id = None;
    if let (Some(schedule), Some(files)) = (schedule, files) {
        let now = store.now();
        let trigger = json!({
            "kind": "schedule",
            "schedule": schedule,
            "timeZone": crate::core::jobs::item::local_zone(),
            "catchUpWithinMinutes": 180,
        });
        let template_row = json!({ "type": files, "title": template.title, "body": null });
        let created = store.write(|connection| {
            crate::ported::jobs::create_scheduled_job(
                connection,
                now,
                &project_id,
                &template.title,
                trigger.clone(),
                &imported.pipeline_id,
                template_row.clone(),
            )
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))
        })?;
        match created {
            None => return Err(Failed::Back),
            Some(Err(problem)) => return Err(Failed::Refused(problem)),
            Some(Ok(id)) => job_id = Some(id),
        }
    }
    Ok(Used::Done {
        project_id,
        pipeline_id: imported.pipeline_id,
        job_id,
    })
}

/// `noteFirstRunProject(db, projectId)`.
pub fn note_first_run_project(store: &Store, project_id: &str) -> Outcome<()> {
    let (done, others) = store.read(|connection| {
        let done = get_setting(connection, FIRST_RUN_DONE_KEY, &Value::Null)?;
        let preview = preview_project_id(connection)?;
        let others = list_projects(connection)?
            .iter()
            .filter(|project| {
                project["id"].as_str() != preview.as_deref()
                    && project["id"].as_str() != Some(project_id)
            })
            .count();
        Ok((done, others))
    })?;
    if !done.is_null() || others > 0 {
        return Ok(());
    }
    set_setting(store, FIRST_RUN_PROJECT_KEY, &json!(project_id))
}

// ── Preview ─────────────────────────────────────────────────────────

/// `freeProjectName(db, wanted)`.
fn free_project_name(connection: &Connection, wanted: &str) -> rusqlite::Result<String> {
    let taken: Vec<String> = list_projects(connection)?
        .iter()
        .filter_map(|project| project["name"].as_str().map(str::to_owned))
        .collect();
    if !taken.iter().any(|name| name == wanted) {
        return Ok(wanted.to_owned());
    }
    for suffix in 2..1000 {
        let candidate = format!("{wanted} {suffix}");
        if !taken.contains(&candidate) {
            return Ok(candidate);
        }
    }
    Ok(format!("{wanted} {}", crate::core::ids::uuidv7()))
}

/// `previewProject(db)`: the Preview project, made the first time.
fn preview_project(store: &Store) -> Outcome<String> {
    if let Some(remembered) = store.read(preview_project_id)? {
        return Ok(remembered);
    }
    let taken = store.read(|connection| {
        crate::ported::workspaces::taken_key_prefixes(connection).map_err(fault)
    })?;
    let mut prefix = PREVIEW_KEY_PREFIX.to_owned();
    let mut suffix = 2;
    while taken.contains(&prefix) {
        prefix = format!("{PREVIEW_KEY_PREFIX}{suffix}");
        suffix += 1;
    }
    let name = store.read(|connection| free_project_name(connection, PREVIEW_PROJECT_NAME))?;
    let id = create_project(store, &name, &prefix)?;
    // `keepProjectLocal(db, id)`: a project nobody manages, kept on this machine.
    let now = store.now();
    store.write(|connection| {
        connection.execute(
            "UPDATE projects SET kept_local_at = ?1, updated_at = ?1 WHERE id = ?2 AND managed_at IS NULL",
            rusqlite::params![now, id],
        )?;
        Ok(())
    })?;
    set_setting(store, PREVIEW_PROJECT_KEY, &json!(id))?;
    Ok(id)
}

/// `staffForPreview(db, document)`: a `fake` agent, marked as the preview's own, for each kind
/// nobody here can already play.
fn staff_for_preview(store: &Store, document: &Value) -> Outcome<()> {
    let mut roles: Vec<String> = Vec::new();
    for step in document_steps(document)? {
        if step["type"] == "agent"
            && let Some(role) = step["ownerRole"].as_str()
            && !roles.iter().any(|held| held == role)
        {
            roles.push(role.to_owned());
        }
    }
    let live: Vec<Value> = store
        .read(list_agents)?
        .into_iter()
        .filter(|agent| agent["archivedAt"].is_null() && agent["projectId"].is_null())
        .collect();
    for role in roles {
        let mine: Vec<&Value> = live
            .iter()
            .filter(|agent| agent["role"] == role.as_str())
            .collect();
        let mut runs = false;
        let mut previewed = false;
        for agent in &mine {
            let preview = is_preview(agent)?;
            previewed |= preview;
            let dispatchable = core_domain_rs::port::is_dispatchable((*agent).clone())
                .map_err(thrown)?
                == Value::Bool(true);
            let bound = core_domain_rs::port::is_bound_agent((*agent).clone()).map_err(thrown)?;
            runs |= !preview && dispatchable && bound;
        }
        if runs || previewed {
            continue;
        }
        let carried = super::preflight::role_of(document, &role);
        let instructions = carried
            .and_then(|role| role["prompt"].as_str())
            .unwrap_or_default()
            .to_owned();
        let id = store.new_id();
        let now = store.now();
        let mut config = Map::new();
        config.insert(PREVIEW_AGENT_KEY.into(), Value::Bool(true));
        store.write(|connection| {
            create_agent(
                connection,
                &id,
                &format!("{role} (preview)"),
                &role,
                "fake",
                &Value::Null,
                &instructions,
                &Value::Object(config.clone()),
                true,
                now,
            )
        })?;
    }
    Ok(())
}

/// `previewedPipelines(db)`: each token's live pipeline.
fn previewed_pipelines(connection: &Connection) -> rusqlite::Result<Map<String, Value>> {
    let stored = get_setting(connection, PREVIEW_PIPELINES_KEY, &json!({}))?;
    let mut live = Map::new();
    for (token, pipeline_id) in stored.as_object().into_iter().flatten() {
        let Some(id) = pipeline_id.as_str() else {
            continue;
        };
        if get_pipeline(connection, id)?.is_some_and(|pipeline| pipeline["archivedAt"].is_null()) {
            live.insert(token.clone(), json!(id));
        }
    }
    Ok(live)
}

/// What `previewTemplate` answers.
pub enum Previewed {
    Done {
        project_id: String,
        pipeline_id: String,
        item_id: String,
    },
    Refused(String),
    Back,
}

/// `previewTemplate(db, template)`.
pub fn preview_template(store: &Store, template: &Template) -> Outcome<Previewed> {
    let document = &template.document;
    let known = store.read(previewed_pipelines)?;
    let remembered = known
        .get(&template.token)
        .and_then(Value::as_str)
        .map(str::to_owned);
    // A pipeline to import is judged first, before the preview's project or agents are made.
    if remembered.is_none() && !judged_here(document)? {
        return Ok(Previewed::Back);
    }
    let project_id = preview_project(store)?;
    staff_for_preview(store, document)?;

    let mut pipeline_id = None;
    if let Some(remembered) = remembered
        && let Some(pipeline) = store.read(|connection| get_pipeline(connection, &remembered))?
        && pipeline["archivedAt"].is_null()
        && pipeline["projectId"] == project_id.as_str()
    {
        pipeline_id = pipeline["id"].as_str().map(str::to_owned);
    }
    let pipeline_id = match pipeline_id {
        Some(id) => id,
        None => {
            if !judged_here(document)? {
                return Ok(Previewed::Back);
            }
            let imported = match import_pipeline(
                store,
                document,
                Some(&project_id),
                &[],
                &Map::new(),
                true,
            )? {
                Ok(imported) => imported,
                Err(reason) => return Ok(Previewed::Refused(reason)),
            };
            let mut known = known;
            known.insert(template.token.clone(), json!(imported.pipeline_id));
            set_setting(store, PREVIEW_PIPELINES_KEY, &Value::Object(known))?;
            imported.pipeline_id
        }
    };

    let pipeline = store.read(|connection| get_pipeline(connection, &pipeline_id))?;
    let entry = pipeline
        .as_ref()
        .and_then(|pipeline| pipeline["entryStepId"].as_str())
        .map(str::to_owned);
    let Some(entry) = entry else {
        return Ok(Previewed::Refused(format!(
            "\"{}\" has no step for work to start on, so there is nothing to preview.",
            document["pipeline"]["name"].as_str().unwrap_or_default()
        )));
    };
    let example = &document["previewItem"];
    let named = example["type"]
        .as_str()
        .and_then(|qualified| qualified.split_once(':'))
        .filter(|(pack, slug)| !pack.is_empty() && !slug.is_empty())
        .map(|(pack, slug)| json!({ "packSlug": pack, "slug": slug }));
    let item_type = named.or_else(|| {
        list(&document["itemTypes"])
            .first()
            .map(|first| json!({ "packSlug": first["packSlug"], "slug": first["slug"] }))
    });
    let Some(item_type) = item_type else {
        return Ok(Previewed::Refused(format!(
            "\"{}\" ships no kind of work to file, so there is nothing to preview.",
            template.title
        )));
    };
    let title = example["title"]
        .as_str()
        .map_or_else(|| format!("{} — preview", template.title), str::to_owned);
    let or_null = |value: &Value| {
        if value.is_null() {
            Value::Null
        } else {
            value.clone()
        }
    };
    let created = crate::core::roles::item_create::create_item(
        store,
        &json!({
            "type": item_type,
            "projectId": project_id,
            "title": title,
            "body": or_null(&example["body"]),
            "spec": or_null(&example["spec"]),
            "stepId": entry,
            "previewAt": store.now(),
        }),
    )?;
    match created {
        Err(problem) => Ok(Previewed::Refused(problem)),
        Ok(item) => Ok(Previewed::Done {
            project_id,
            pipeline_id,
            item_id: item["id"].as_str().unwrap_or_default().to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_schedule_answer;
    use serde_json::json;

    #[test]
    fn a_schedule_is_a_day_and_a_time() {
        assert_eq!(
            parse_schedule_answer(" Monday 8:05 "),
            Some(json!({ "kind": "weekly", "weekday": 1, "hour": 8, "minute": 5 }))
        );
        assert_eq!(
            parse_schedule_answer("daily 23:59"),
            Some(json!({ "kind": "daily", "hour": 23, "minute": 59 }))
        );
        assert_eq!(parse_schedule_answer("daily 24:00"), None);
        assert_eq!(parse_schedule_answer("someday 08:00"), None);
        assert_eq!(parse_schedule_answer("monday 8:5"), None);
        assert_eq!(parse_schedule_answer("monday"), None);
    }
}
