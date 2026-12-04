//! The handlers themselves, each a port of the TypeScript function its channel's registration
//! calls, with that registration's own pushes. They return what the handler returned, or what it
//! threw; the envelope and the contract's check of the answer are [`super::Channels::answer`]'s.

use serde_json::{Map, Value, json};

use super::live::LiveSupervisor;
use crate::core::repo::{self, StoreUnported, Unwired};
use crate::core::roles::feature::feature_is_done;
use crate::core::store::sql::{all, js};
use crate::core::store::{Outcome, Store, Thrown, comments, items};
use crate::core::supervisor::dispatch_blockers::resume_outlook;
use crate::core::supervisor::stopped_by_hand::clear_stop;
use crate::core::unported::Deps;

/// `ENGINE_PAUSED_KEY` (`engineActivity.ts`): the person's own pause, which outlives a relaunch.
pub const ENGINE_PAUSED_KEY: &str = "engine.paused";

/// `ACTIVE_PROJECT_KEY` (`ipc/repositoryCommands.ts`): the project the window shows.
pub const ACTIVE_PROJECT_KEY: &str = "ui.activeProjectId";

pub(crate) fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}

pub(crate) fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// `getItem(db, id)`, or the throw every one of these handlers makes for an item that is gone.
pub(crate) fn item_or_throw(store: &Store, item_id: &str) -> Outcome<Value> {
    store
        .read(|connection| items::get_item(connection, item_id))?
        .ok_or_else(|| Thrown(format!("ticket {item_id} not found")))
}

/// `listRunsForItem(db, itemId).find(running or queued)`.
pub(crate) fn active_run(store: &Store, item_id: &str) -> Outcome<Option<Value>> {
    let runs =
        store.read(|connection| repo::runs::list_runs_for_item(connection, item_id, None))?;
    Ok(runs
        .into_iter()
        .find(|run| matches!(field(run, "status").as_str(), Some("running" | "queued"))))
}

/// `item.stepId === null ? "no pipeline" : (getStep(db, item.stepId)?.name ?? item.stepId)`.
fn step_name(store: &Store, item: &Value) -> Outcome<String> {
    let step_id = field(item, "stepId");
    let Value::String(step_id) = step_id else {
        return Ok(if step_id.is_null() {
            "no pipeline".into()
        } else {
            text(step_id)
        });
    };
    let step = store.read(|connection| repo::pipelines::get_step(connection, step_id))?;
    Ok(step
        .and_then(|step| step.get("name").cloned())
        .filter(|name| !name.is_null())
        .map_or_else(|| step_id.clone(), |name| text(&name)))
}

/// `setItemHeld(db, id, heldAt)`: the one column, nothing else.
fn set_item_held(store: &Store, item_id: &str, held_at: Option<i64>) -> Outcome<()> {
    store.write(|connection| {
        connection.execute(
            "UPDATE items SET held_at = ?1 WHERE items.id = ?2",
            rusqlite::params![held_at, item_id],
        )?;
        Ok(())
    })
}

/// EO's own note on the item, as `postComment(db, { itemId, runId, author: engine, body })`.
fn engine_note(store: &Store, item_id: &str, run_id: Value, body: String) -> Outcome<Value> {
    comments::post_comment(
        store,
        &json!({ "itemId": item_id, "runId": run_id, "author": { "type": "engine" }, "body": body }),
    )
}

fn run_id_of(run: Option<&Value>) -> Value {
    run.map_or(Value::Null, |run| field(run, "id").clone())
}

// ── runs:cancel, engine:* ───────────────────────────────────────────

/// `cancelRun(engine, { runId })`: the run stopped, and nothing else asked for.
pub fn cancel_run(supervisor: &dyn LiveSupervisor, run_id: &str) -> Outcome<Value> {
    supervisor.cancel_run(run_id, None);
    Ok(json!({ "cancelled": true }))
}

fn engine_status(supervisor: &dyn LiveSupervisor) -> Value {
    let paused = supervisor.is_paused();
    let active = supervisor.active_run_count();
    let finishing = supervisor.finishing_run_count();
    json!({
        "paused": paused,
        "activeRunCount": crate::ported::js::number(active),
        "finishingRunCount": crate::ported::js::number(finishing),
    })
}

/// `pauseEngine`: the preference written, then the supervisor paused.
pub fn pause_engine(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    cancel_running: bool,
) -> Outcome<Value> {
    repo::settings::set_setting(store, ENGINE_PAUSED_KEY, &Value::Bool(true))?;
    supervisor.pause(cancel_running);
    Ok(engine_status(supervisor))
}

/// `resumeEngine`: the preference forgotten, then the supervisor resumed.
pub fn resume_engine(store: &Store, supervisor: &dyn LiveSupervisor) -> Outcome<Value> {
    repo::settings::clear_setting(store, ENGINE_PAUSED_KEY)?;
    supervisor.resume();
    Ok(engine_status(supervisor))
}

/// `engineStatus`.
pub fn status(supervisor: &dyn LiveSupervisor) -> Outcome<Value> {
    Ok(engine_status(supervisor))
}

// ── items:hold, items:resume ────────────────────────────────────────

/// `holdItem` (EO-45): the item parked on its step, any run in flight cancelled if the person
/// said so, and EO's note in the thread.
pub fn hold_item(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    input: &super::checks::Hold,
) -> Outcome<Value> {
    let item_id = input.item_id.as_str();
    let item = item_or_throw(store, item_id)?;
    let active = active_run(store, item_id)?;
    // `busy`: the lock first, then the row.
    let busy = supervisor.item_lock_held(item_id) || active.is_some();
    if busy && !input.cancel_active_run {
        return Ok(
            json!({ "held": false, "cancelledRunId": null, "blockedByActiveRun": true, "commentId": null }),
        );
    }
    let note = crate::ported::js_trim(&input.comment);
    let comment_id = if note.is_empty() {
        Value::Null
    } else {
        let comment = comments::post_comment(
            store,
            &json!({ "itemId": item_id, "author": { "type": "human" }, "body": note }),
        )?;
        field(&comment, "id").clone()
    };
    if let Some(run) = &active {
        supervisor.cancel_run(&text(field(run, "id")), Some("superseded"));
    }
    set_item_held(store, item_id, Some(store.now()))?;
    let step = step_name(store, &item)?;
    let body = if active.is_some() {
        format!(
            "Run cancelled because you put this ticket on hold at \"{step}\". It will stay on this step until you resume it."
        )
    } else {
        format!("Ticket put on hold at \"{step}\". It will stay on this step until you resume it.")
    };
    engine_note(store, item_id, run_id_of(active.as_ref()), body)?;
    supervisor.notify_state_change(None);
    store.push("items:changed", json!({ "itemId": item_id }));
    Ok(json!({
        "held": true,
        "cancelledRunId": run_id_of(active.as_ref()),
        "blockedByActiveRun": false,
        "commentId": comment_id,
    }))
}

/// `resumeHeldItem`: the hold cleared, a person's earlier stop cleared with it (EO-175), and what
/// happens next asked of the supervisor that decides it (EO-135).
pub fn resume_held_item(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    item_id: &str,
    cancel_active_run: bool,
) -> Outcome<Value> {
    let item = item_or_throw(store, item_id)?;
    let active = active_run(store, item_id)?;
    if active.is_some() && !cancel_active_run {
        return Ok(json!({ "resumed": false, "cancelledRunId": null, "blockedByActiveRun": true }));
    }
    if let Some(run) = &active {
        supervisor.cancel_run(&text(field(run, "id")), Some("superseded"));
    }
    set_item_held(store, item_id, None)?;
    clear_stop(
        Deps::new(store, &StoreUnported::new(store, &Unwired)),
        item_id,
    )?;
    let step = step_name(store, &item)?;
    let blocker = supervisor.dispatch_blocker_for(item_id);
    let outlook = resume_outlook(&step, &blocker)?;
    let body = if active.is_some() {
        format!(
            "Run cancelled because you resumed this ticket at \"{step}\" while that run was still in flight. {outlook}"
        )
    } else {
        format!("Ticket resumed at \"{step}\". {outlook}")
    };
    engine_note(store, item_id, run_id_of(active.as_ref()), body)?;
    supervisor.notify_state_change(None);
    store.push("items:changed", json!({ "itemId": item_id }));
    Ok(json!({
        "resumed": true,
        "cancelledRunId": run_id_of(active.as_ref()),
        "blockedByActiveRun": false,
    }))
}

// ── memory:consolidateNow ───────────────────────────────────────────

/// `consolidateNowCommand`: the supervisor's consolidator answers.
pub fn consolidate_now(supervisor: &dyn LiveSupervisor, scope: &Value) -> Outcome<Value> {
    Ok(supervisor.consolidate_memory_now(scope))
}

// ── projects:archive, projects:restore ──────────────────────────────

/// `listProjects(db)`: every project, oldest first.
pub(crate) fn list_projects(store: &Store) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        let mut projects = Vec::new();
        for row in all(
            connection,
            "SELECT id FROM projects ORDER BY projects.created_at ASC",
            &[],
        )? {
            if let Some(project) = repo::projects::get_project(connection, &text(&js(&row[0])))? {
                projects.push(project);
            }
        }
        Ok(projects)
    })
}

/// `activeProjectId(db)`: the window's project, never an archived one; the oldest live one where
/// the setting names none of them.
pub(crate) fn active_project_id(store: &Store) -> Outcome<Value> {
    let live: Vec<Value> = list_projects(store)?
        .into_iter()
        .filter(|project| field(project, "archivedAt").is_null())
        .collect();
    let Some(first) = live.first() else {
        return Ok(Value::Null);
    };
    let stored = store.read(|connection| {
        repo::settings::get_setting(connection, ACTIVE_PROJECT_KEY, &Value::Null)
    })?;
    let found = live
        .iter()
        .find(|project| field(project, "id") == &stored)
        .unwrap_or(first);
    Ok(field(found, "id").clone())
}

/// `itemsOn(db, project)`: every item on the project, archived ones too.
pub(crate) fn items_on(store: &Store, project_id: &Value) -> Outcome<Vec<Value>> {
    let every = store.read(|connection| repo::items::items_where(connection, "1 = 1", &[]))?;
    Ok(every
        .into_iter()
        .filter(|item| field(item, "projectId") == project_id)
        .collect())
}

/// `finishedItemIds(db, rows)`.
fn finished(store: &Store, rows: &[Value]) -> Outcome<Vec<Value>> {
    store.read(|connection| repo::versions::finished_item_ids(connection, rows))
}

/// `unfinishedCount(db, all)` (`ipc/deleteProjectCommand.ts`): not archived, and not done — a
/// step by the version the item entered on, a container by its live children
/// (`featureProgress(db, id, live)`).
pub(crate) fn unfinished_count(store: &Store, every: &[Value]) -> Outcome<usize> {
    let live: Vec<Value> = every
        .iter()
        .filter(|item| field(item, "archivedAt").is_null())
        .cloned()
        .collect();
    let done = finished(store, &live)?;
    let mut count = 0;
    for item in &live {
        let id = field(item, "id");
        let unfinished = if field(item, "stepId").is_null() {
            let stories: Vec<Value> = live
                .iter()
                .filter(|candidate| field(candidate, "parentId") == id)
                .cloned()
                .collect();
            let stories_done = finished(store, &stories)?;
            let progress = json!({
                "done": stories.iter().filter(|story| stories_done.contains(field(story, "id"))).count(),
                "total": stories.len(),
            });
            !feature_is_done(&progress)
        } else {
            !done.contains(id)
        };
        if unfinished {
            count += 1;
        }
    }
    Ok(count)
}

/// `stoppedByArchiveNote(projectName, stepName)` (EO-347).
fn stopped_by_archive_note(project_name: &str, step_name: &str) -> String {
    format!(
        "Run stopped because this ticket's project, \"{project_name}\", was archived. Nothing will be dispatched on it \
         while the project is archived; restoring the project carries it on from \"{step_name}\"."
    )
}

/// `managedProjectRefusal(name, "archived")`.
fn managed_project_refusal(name: &str) -> String {
    format!(
        "\"{name}\" is on your organisation's record, and the record owns it \u{2014} it cannot be archived from this machine."
    )
}

fn set_project_archived(store: &Store, project_id: &str, archived_at: Option<i64>) -> Outcome<()> {
    store.write(|connection| {
        connection.execute(
            "UPDATE projects SET archived_at = ?1 WHERE projects.id = ?2",
            rusqlite::params![archived_at, project_id],
        )?;
        Ok(())
    })
}

/// The archive's one transaction: the column, and the window moved off the project.
fn archive_in_one(store: &Store, project_id: &str) -> Outcome<()> {
    set_project_archived(store, project_id, Some(store.now()))?;
    let stored = store.read(|connection| {
        repo::settings::get_setting(connection, ACTIVE_PROJECT_KEY, &Value::Null)
    })?;
    if stored == Value::String(project_id.to_owned()) {
        let next = list_projects(store)?.into_iter().find(|candidate| {
            field(candidate, "id") != &stored && field(candidate, "archivedAt").is_null()
        });
        match next {
            Some(next) => {
                repo::settings::set_setting(store, ACTIVE_PROJECT_KEY, field(&next, "id"))?;
            }
            None => repo::settings::clear_setting(store, ACTIVE_PROJECT_KEY)?,
        }
    }
    Ok(())
}

/// `archiveProjectCommand` (EO-347), with its registration's pushes.
pub fn archive_project(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    project_id: &str,
    confirm: bool,
) -> Outcome<Value> {
    let project = store.read(|connection| repo::projects::get_project(connection, project_id))?;
    let mut nothing = Map::new();
    nothing.insert("archived".into(), Value::Bool(false));
    nothing.insert("unfinishedCount".into(), json!(0));
    nothing.insert("running".into(), json!([]));
    nothing.insert("activeProjectId".into(), active_project_id(store)?);
    let with = |mut base: Map<String, Value>, more: Value| -> Value {
        if let Value::Object(more) = more {
            base.extend(more);
        }
        Value::Object(base)
    };
    let Some(project) = project else {
        return Ok(with(
            nothing,
            json!({ "problem": "That project no longer exists.", "name": null }),
        ));
    };
    let name = text(field(&project, "name"));
    let refuse =
        |problem: String| with(nothing.clone(), json!({ "problem": problem, "name": name }));
    if !field(&project, "managedAt").is_null() {
        return Ok(refuse(managed_project_refusal(&name)));
    }
    if !field(&project, "adoptingAt").is_null() {
        return Ok(refuse(format!(
            "\"{name}\" is being moved to your organisation's record. Wait for the move to finish, then decide."
        )));
    }
    if !field(&project, "archivedAt").is_null() {
        return Ok(refuse(format!(
            "\"{name}\" is already archived. Restore it from Settings \u{2192} Projects to bring it back."
        )));
    }

    let on_it = items_on(store, field(&project, "id"))?;
    let mut active_runs: Vec<(Value, Value)> = Vec::new();
    for item in &on_it {
        let id = field(item, "id");
        if let Some(live) = active_run(store, &text(id))? {
            match active_runs.iter_mut().find(|(seen, _)| seen == id) {
                Some(entry) => entry.1 = live,
                None => active_runs.push((id.clone(), live)),
            }
        }
    }
    let run_of = |item: &Value| -> Option<Value> {
        let id = field(item, "id");
        active_runs
            .iter()
            .find(|(seen, _)| seen == id)
            .map(|(_, run)| run.clone())
    };
    let running: Vec<Value> = on_it
        .iter()
        .filter(|item| run_of(item).is_some())
        .map(|item| json!({ "itemKey": field(item, "key"), "title": field(item, "title") }))
        .collect();
    let facts = json!({
        "name": name,
        "unfinishedCount": unfinished_count(store, &on_it)?,
        "running": running,
    });
    if !confirm {
        let mut preview = nothing;
        if let Value::Object(facts) = facts {
            preview.extend(facts);
        }
        preview.insert("problem".into(), Value::Null);
        return Ok(Value::Object(preview));
    }

    let id = text(field(&project, "id"));
    store.begin()?;
    match archive_in_one(store, &id) {
        Ok(()) => store.end(true)?,
        Err(thrown) => {
            store.end(false)?;
            return Err(thrown);
        }
    }

    let deps_rest = Unwired;
    let unported = StoreUnported::new(store, &deps_rest);
    for item in &on_it {
        let Some(run) = run_of(item) else {
            continue;
        };
        let item_id = text(field(item, "id"));
        supervisor.cancel_run(&text(field(&run, "id")), Some("superseded"));
        clear_stop(Deps::new(store, &unported), &item_id)?;
        let step = match field(item, "stepId") {
            Value::Null => "no pipeline".to_owned(),
            step_id => store
                .read(|connection| repo::versions::step_for_item(connection, item))?
                .and_then(|step| step.get("name").cloned())
                .filter(|name| !name.is_null())
                .map_or_else(|| text(step_id), |name| text(&name)),
        };
        engine_note(
            store,
            &item_id,
            field(&run, "id").clone(),
            stopped_by_archive_note(&name, &step),
        )?;
    }
    supervisor.notify_state_change(None);
    let mut answer = match facts {
        Value::Object(facts) => facts,
        _ => Map::new(),
    };
    answer.insert("archived".into(), Value::Bool(true));
    answer.insert("problem".into(), Value::Null);
    answer.insert("activeProjectId".into(), active_project_id(store)?);
    store.push("config:changed", json!({}));
    store.push("items:changed", json!({}));
    Ok(Value::Object(answer))
}

/// `restoreProjectCommand` (EO-347), with its registration's pushes.
pub fn restore_project(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    project_id: &str,
) -> Outcome<Value> {
    let project = store.read(|connection| repo::projects::get_project(connection, project_id))?;
    let Some(project) = project else {
        return Ok(
            json!({ "restored": false, "problem": "That project no longer exists.", "name": null, "unfinishedCount": 0 }),
        );
    };
    let name = text(field(&project, "name"));
    if field(&project, "archivedAt").is_null() {
        return Ok(json!({
            "restored": false,
            "problem": format!("\"{name}\" is not archived."),
            "name": name,
            "unfinishedCount": 0,
        }));
    }
    set_project_archived(store, &text(field(&project, "id")), None)?;
    supervisor.notify_state_change(None);
    let count = unfinished_count(store, &items_on(store, field(&project, "id"))?)?;
    store.push("config:changed", json!({}));
    store.push("items:changed", json!({}));
    Ok(json!({ "restored": true, "problem": null, "name": name, "unfinishedCount": count }))
}

// ── agents:archive, agents:delete ───────────────────────────────────

/// `isDispatchable(agent)`.
fn is_dispatchable(agent: &Value) -> bool {
    field(agent, "enabled") == &Value::Bool(true) && field(agent, "archivedAt").is_null()
}

/// `isPreviewAgent(agent)`: `config[PREVIEW_AGENT_KEY] === true`.
fn is_preview_agent(agent: &Value) -> bool {
    field(field(agent, "config"), "eoPreviewAgent") == &Value::Bool(true)
}

/// `agentRemovalImpact(db, agent)` (EO-350): the steps naming it, who covers them (nobody: a step
/// runs the agent it names), its runs in flight, and whether it is the last system agent.
fn agent_removal_impact(store: &Store, agent: &Value) -> Outcome<Value> {
    let id = field(agent, "id");
    let role = field(agent, "role");
    let others: Vec<Value> = store
        .read(repo::agents::list_agents)?
        .into_iter()
        .filter(|other| field(other, "id") != id && field(other, "role") == role)
        .collect();
    let steps = store
        .read(|connection| {
            crate::ported::agents_writes::steps_naming_agents(connection)
                .map_err(crate::core::store::refuse)
        })?
        .remove(&text(id))
        .unwrap_or_default();
    let mut active_runs = Vec::new();
    for run in crate::core::store::runs::list_active_runs(store)?
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        if field(&run, "agentId") != id {
            continue;
        }
        let item =
            store.read(|connection| items::get_item(connection, &text(field(&run, "itemId"))))?;
        let of = |key: &str| {
            item.as_ref()
                .map(|item| field(item, key).clone())
                .unwrap_or_else(|| json!(""))
        };
        active_runs.push(json!({
            "runId": field(&run, "id"),
            "itemId": field(&run, "itemId"),
            "itemKey": of("key"),
            "itemTitle": of("title"),
        }));
    }
    let staffs = is_dispatchable(agent) && !is_preview_agent(agent);
    let last_system_agent =
        role == "system" && is_dispatchable(agent) && !others.iter().any(is_dispatchable);
    Ok(json!({
        "agentName": field(agent, "name"),
        "role": role,
        "leavesStepsWithNobody": staffs && !steps.is_empty(),
        "steps": steps,
        "coveredBy": [],
        "activeRuns": active_runs,
        "lastSystemAgent": last_system_agent,
    }))
}

/// `stepsStillNaming(impact, removal)` (EO-876): why the agent cannot go yet, or `None`.
fn steps_still_naming(impact: &Value, archive: bool) -> Option<String> {
    let steps = field(impact, "steps")
        .as_array()
        .cloned()
        .unwrap_or_default();
    if steps.is_empty() {
        return None;
    }
    let in_words = crate::ported::agents_writes::steps_in_words;
    let (current, older): (Vec<Value>, Vec<Value>) = steps
        .iter()
        .cloned()
        .partition(|step| field(step, "version").is_null());
    let mut remedies = Vec::new();
    if !current.is_empty() {
        remedies.push(format!("choose another agent for {}", in_words(&current)));
    }
    if !older.is_empty() {
        remedies.push(format!(
            "let the items still on {} finish, or move them to the current version",
            if older.len() == 1 {
                "that older version"
            } else {
                "those older versions"
            }
        ));
    }
    let first = remedies.join(", and ");
    let mut chars = first.chars();
    let first = match chars.next() {
        // `charAt(0).toUpperCase()`: the remedies are English and start with a lower-case letter.
        Some(initial) => initial.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    };
    let removal = if archive { "archive" } else { "delete" };
    Some(format!(
        "{} cannot be {} while {} {} it. {first} first, then {removal} it.",
        text(field(impact, "agentName")),
        if archive { "archived" } else { "deleted" },
        in_words(&steps),
        if steps.len() == 1 { "names" } else { "name" },
    ))
}

/// `cancelRunsOf(db, impact, engine)`: each run stopped as `superseded`, and a row nothing in this
/// process drives written `cancelled` here.
fn cancel_runs_of(store: &Store, supervisor: &dyn LiveSupervisor, impact: &Value) -> Outcome<()> {
    for entry in field(impact, "activeRuns")
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let run_id = text(field(&entry, "runId"));
        supervisor.cancel_run(&run_id, Some("superseded"));
        let run = crate::core::store::runs::get_run(store, &run_id)?;
        if let Some(run) = run
            && matches!(field(&run, "status").as_str(), Some("queued" | "running"))
        {
            crate::core::store::runs::update_run(
                store,
                &text(field(&run, "id")),
                &json!({
                    "status": "cancelled",
                    "error": "cancelled because its agent was removed",
                    "endedAt": store.now(),
                }),
            )?;
        }
    }
    Ok(())
}

/// `announceCancelledRuns(impact)` and `announcePipeline`: the registration's pushes.
fn announce_removal(store: &Store, removed: bool, impact: &Value) {
    if removed {
        let runs = field(impact, "activeRuns")
            .as_array()
            .cloned()
            .unwrap_or_default();
        for run in &runs {
            store.push(
                "runs:changed",
                json!({ "runId": field(run, "runId"), "itemId": field(run, "itemId"), "status": "cancelled" }),
            );
        }
        let mut items: Vec<&Value> = Vec::new();
        for run in &runs {
            let item = field(run, "itemId");
            if !items.contains(&item) {
                items.push(item);
            }
        }
        for item in items {
            store.push("items:changed", json!({ "itemId": item }));
        }
    }
    store.push("config:changed", json!({}));
}

/// The agent as `getAgent` reads it, unless it is gone or deleted.
fn live_agent(store: &Store, id: &str) -> Outcome<Option<Value>> {
    Ok(store
        .read(|connection| repo::agents::get_agent(connection, id))?
        .filter(|agent| field(agent, "deletedAt").is_null()))
}

const NO_AGENT: &str = "That agent no longer exists.";

/// `archiveAgentCommand` (EO-186, EO-350, EO-876), with its registration's pushes.
pub fn archive_agent(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    id: &str,
    confirm: bool,
) -> Outcome<Value> {
    let answer = |archived: bool, problem: Value, impact: Value| {
        announce_removal(store, archived, &impact);
        json!({ "archived": archived, "problem": problem, "impact": impact })
    };
    let Some(agent) = live_agent(store, id)? else {
        return Ok(answer(false, json!(NO_AGENT), Value::Null));
    };
    if !field(&agent, "archivedAt").is_null() {
        return Ok(answer(true, Value::Null, Value::Null));
    }
    let impact = agent_removal_impact(store, &agent)?;
    if let Some(named) = steps_still_naming(&impact, true) {
        return Ok(answer(false, json!(named), impact));
    }
    if !confirm {
        return Ok(answer(false, Value::Null, impact));
    }
    cancel_runs_of(store, supervisor, &impact)?;
    // `archiveAgent(db, id)`: still there, so stamped.
    let now = store.now();
    let archived = store.write(|connection| {
        Ok(connection.execute(
            "UPDATE agents SET archived_at = ?1, updated_at = ?1, revision = agents.revision + 1 WHERE agents.id = ?2",
            rusqlite::params![now, text(field(&agent, "id"))],
        )? > 0)
    })?;
    if !archived {
        return Ok(answer(false, json!(NO_AGENT), Value::Null));
    }
    Ok(answer(true, Value::Null, impact))
}

/// `deleteAgentCommand` (EO-350), with its registration's pushes: the tombstone `deleteAgent`
/// leaves — the row kept with its name and role, everything else cleared, its attachments gone.
pub fn delete_agent(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    id: &str,
    confirm: bool,
) -> Outcome<Value> {
    let answer = |deleted: bool, problem: Value, impact: Value| {
        announce_removal(store, deleted, &impact);
        json!({ "deleted": deleted, "problem": problem, "impact": impact })
    };
    let Some(agent) = live_agent(store, id)? else {
        return Ok(answer(false, json!(NO_AGENT), Value::Null));
    };
    let impact = agent_removal_impact(store, &agent)?;
    if let Some(named) = steps_still_naming(&impact, false) {
        return Ok(answer(false, json!(named), impact));
    }
    if !confirm {
        return Ok(answer(false, Value::Null, impact));
    }
    cancel_runs_of(store, supervisor, &impact)?;
    let now = store.now();
    let agent_id = text(field(&agent, "id"));
    let deleted = store.write(|connection| {
        let Some(agent) = repo::agents::get_agent(connection, &agent_id)? else {
            return Ok(false);
        };
        let kept = |key: &str| match field(&agent, key) {
            Value::Null => rusqlite::types::Value::Integer(now),
            stamp => crate::core::store::sql::bind(stamp),
        };
        for table in ["agent_mcp_servers", "agent_skills", "agent_cli_tools"] {
            connection.execute(
                &format!("DELETE FROM {table} WHERE {table}.agent_id = ?1"),
                [&agent_id],
            )?;
        }
        connection.execute(
            "UPDATE agents SET instructions = '', prompt_hash = NULL, config = '{}', provider = '', model = NULL, \
             enabled = 0, archived_at = ?1, deleted_at = ?2, updated_at = ?3, revision = agents.revision + 1 \
             WHERE agents.id = ?4",
            rusqlite::params_from_iter([
                kept("archivedAt"),
                kept("deletedAt"),
                rusqlite::types::Value::Integer(now),
                rusqlite::types::Value::Text(agent_id.clone()),
            ]),
        )?;
        Ok(true)
    })?;
    if !deleted {
        return Ok(answer(false, json!(NO_AGENT), Value::Null));
    }
    Ok(answer(true, Value::Null, impact))
}

// ── memory:consolidations ───────────────────────────────────────────

/// `memoryScopeProjectId(db, scope)`: the project a memory scope belongs to.
fn memory_scope_project_id(store: &Store, scope: &Value) -> Outcome<Value> {
    let kind = field(scope, "kind").as_str().unwrap_or_default();
    let id = text(field(scope, "id"));
    if kind == "project" {
        return Ok(json!(id));
    }
    store.read(|connection| {
        if kind == "container" {
            // `containerScopeProjectId`: the container item's project.
            return Ok(crate::core::store::sql::first(
                connection,
                "SELECT project_id FROM items WHERE items.id = ?1",
                &[crate::core::store::sql::bound(&id)],
            )?
            .map_or(Value::Null, |row| js(&row[0])));
        }
        if let Some(row) = crate::core::store::sql::first(
            connection,
            "SELECT project_id FROM workspaces WHERE workspaces.id = ?1",
            &[crate::core::store::sql::bound(&id)],
        )? {
            return Ok(js(&row[0]));
        }
        Ok(crate::core::store::sql::first(
            connection,
            "SELECT project_id FROM memories WHERE (memories.scope_kind = ?1 AND memories.scope_id = ?2 AND memories.project_id IS NOT NULL) LIMIT ?3",
            &[
                crate::core::store::sql::bound(kind),
                crate::core::store::sql::bound(&id),
                rusqlite::types::Value::Integer(1),
            ],
        )?
        .map_or(Value::Null, |row| js(&row[0])))
    })
}

/// `listConsolidations(db, scope)` with `summariseConsolidation`: newest first, with the counts.
/// The second half is whether every row is one `MemoryConsolidationSummarySchema` accepts, which
/// is only judged once the whole answer is (after the supervisor has been asked).
fn local_consolidations(store: &Store, scope: &Value) -> Outcome<(Vec<Value>, bool)> {
    store.read(|connection| {
        let rows = all(
            connection,
            "SELECT id, scope_kind, scope_id, \"trigger\", status, started_at, finished_at, restored_at, retired_ids, written_ids, note \
             FROM memory_consolidations WHERE (memory_consolidations.scope_kind = ?1 AND memory_consolidations.scope_id = ?2) \
             ORDER BY memory_consolidations.started_at DESC, memory_consolidations.id DESC",
            &[
                crate::core::store::sql::bound(&text(field(scope, "kind"))),
                crate::core::store::sql::bound(&text(field(scope, "id"))),
            ],
        )?;
        let mut views = Vec::with_capacity(rows.len());
        let mut fits = true;
        for row in rows {
            let retired = crate::core::store::sql::json_column(&row[8], "memory_consolidations.retired_ids")?;
            let written = crate::core::store::sql::json_column(&row[9], "memory_consolidations.written_ids")?;
            // `MemoryConsolidationSummarySchema`: a row it refuses fails the whole answer.
            let one_of = |value: &Value, options: &[&str]| value.as_str().is_some_and(|value| options.contains(&value));
            let strings = |list: &Value| list.as_array().is_some_and(|list| list.iter().all(Value::is_string));
            if !one_of(&js(&row[1]), &["project", "workspace", "container"])
                || js(&row[2]).as_str().is_none_or(str::is_empty)
                || !one_of(&js(&row[3]), &["cap", "schedule", "manual", "container_done"])
                || !one_of(&js(&row[4]), &["running", "succeeded", "failed", "skipped", "restored"])
                || !strings(&retired)
                || !strings(&written)
            {
                fits = false;
            }
            let length = |list: &Value| list.as_array().map_or(0, Vec::len);
            let view = summarise_consolidation(json!({
                "id": js(&row[0]),
                "scope": { "kind": js(&row[1]), "id": js(&row[2]) },
                "trigger": js(&row[3]),
                "status": js(&row[4]),
                "startedAt": js(&row[5]),
                "finishedAt": js(&row[6]),
                "restoredAt": js(&row[7]),
                "replacedCount": length(&retired),
                "producedCount": length(&written),
                "retiredIds": retired,
                "writtenIds": written,
                "note": js(&row[10]),
            }));
            views.push(view);
        }
        Ok((views, fits))
    })
}

/// `summariseConsolidation(view)`: the view, its two counts, and whether it was put back.
fn summarise_consolidation(mut view: Value) -> Value {
    let restored = !field(&view, "restoredAt").is_null();
    if let Value::Object(fields) = &mut view {
        fields.insert("restored".into(), Value::Bool(restored));
    }
    view
}

/// `record.memoryConsolidations(scope)`, each summarised: the record holding the scope's project
/// answers (a moved project's is the organisation's), as `memory:get` reads them (W8 C2). `Err`
/// where a row fails its own schema.
pub(crate) async fn scope_consolidations(
    store: &Store,
    doors: &dyn super::live::Doors,
    scope: &Value,
) -> Outcome<Vec<Value>> {
    let project = memory_scope_project_id(store, scope)?;
    let moved = match &project {
        Value::String(project) => store
            .read(|connection| repo::projects::get_project(connection, project))?
            .is_some_and(|project| !field(&project, "managedAt").is_null()),
        _ => false,
    };
    if moved {
        return Ok(doors
            .record_memory_consolidations(scope)
            .await?
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(summarise_consolidation)
            .collect());
    }
    let (consolidations, fits) = local_consolidations(store, scope)?;
    if fits {
        Ok(consolidations)
    } else {
        Err(Thrown(
            "a consolidation fails its own schema (MemoryConsolidationViewSchema)".into(),
        ))
    }
}

/// `listConsolidationsCommand` (EO-480, EO-482, EO-589): the record holding the scope's project
/// answers the list (a moved project's is the organisation's), and the supervisor says whether
/// one is queued or running here.
pub async fn memory_consolidations(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    doors: &dyn super::live::Doors,
    scope: &Value,
) -> Outcome<Value> {
    let project = memory_scope_project_id(store, scope)?;
    let moved = match &project {
        Value::String(project) => store
            .read(|connection| repo::projects::get_project(connection, project))?
            .is_some_and(|project| !field(&project, "managedAt").is_null()),
        _ => false,
    };
    let (consolidations, fits) = if moved {
        let answered = doors
            .record_memory_consolidations(scope)
            .await?
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(summarise_consolidation)
            .collect();
        (answered, true)
    } else {
        local_consolidations(store, scope)?
    };
    let pending = supervisor.memory_consolidation_pending(scope);
    if !fits
        || !matches!(pending.as_str(), None | Some("queued" | "running"))
        || !(pending.is_null() || pending.is_string())
    {
        return Err(Thrown(
            "the answer fails its own schema (MemoryConsolidationsResponseSchema)".into(),
        ));
    }
    Ok(json!({ "consolidations": consolidations, "pending": pending }))
}
