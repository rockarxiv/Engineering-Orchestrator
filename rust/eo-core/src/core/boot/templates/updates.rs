//! `gallery/templateUpdates.ts`: a pipeline made from a template takes the template's newer
//! version at start (EO-531, EO-532) — merged three ways with what the person changed, judged as
//! a publish judges it, and held with a message where it cannot be taken — and the boards a newer
//! version adds are made alongside it (EO-905).

use serde_json::{Map, Value, json};

use super::agents::{Binding, Installation, ask_for_kinds, bind_added_kinds, settle_kinds};
use super::conflicts::{
    Conflict, TEMPLATE_CONFLICT_SOURCE, open_update_conflict, record_update_conflict,
    resolve_update_conflict, set_update_conflict_notices, update_conflict_noticed,
};
use super::graph::{
    GraphOptions, Holding, bind_resting_items_to_current_version, create_pipeline,
    replace_pipeline_graph,
};
use super::history::{TemplateHistory, TemplateVersion, compare_template_versions};
use super::judge::{Alongside, projects_with_work_on_pipeline, stored_graph_problems};
use super::origins::{
    Holder, PipelineOrigin, get_pipeline_origin, record_applied_template_update,
    record_pipeline_origin, store_template_snapshot, template_board_holders, template_snapshot,
};
use crate::core::repo::agents::list_agents;
use crate::core::repo::pipelines::{
    get_pipeline, get_step, list_pipelines, list_routes_for_pipeline, list_steps_for_pipeline,
};
use crate::core::store::messages::send_message_here;
use crate::core::store::{Outcome, Store, Thrown};

/// `USER_ATTENTION_TARGET`.
const USER_ATTENTION_TARGET: &str = "user_attention";
/// `TERMINAL_TARGET`.
const TERMINAL_TARGET: &str = "terminal";
/// `SHARED_UNTIL_SPLIT_SETTING`.
pub const SHARED_UNTIL_SPLIT_SETTING: &str = "pipelines.sharedUntilSplit";
/// `HELD_BY_THE_RECORD_RESOLUTION`.
const HELD_BY_THE_RECORD_RESOLUTION: &str = "held by the record";
/// `FIX_WITH_ASSISTANT`.
const FIX_WITH_ASSISTANT: &str = "Fix with assistant";

fn thrown(message: impl Into<String>) -> Thrown {
    Thrown(message.into())
}

/// `db.transaction(work)` over calls that each write.
pub(super) fn transaction<T>(store: &Store, work: impl FnOnce() -> Outcome<T>) -> Outcome<T> {
    store.begin()?;
    let done = work();
    store.end(done.is_ok())?;
    done
}

/// `TemplateUpdateResult`.
#[derive(Debug, Clone)]
pub struct UpdateResult {
    pub pipeline_id: String,
    pub slug: String,
    pub from: String,
    pub to: String,
    pub outcome: Outcome_,
}

/// What became of one pipeline's update.
#[derive(Debug, Clone)]
pub enum Outcome_ {
    Applied { version: Value, changes: usize },
    CaughtUp,
    Conflict { conflict_id: String },
    Waiting { kinds: Vec<String> },
}

/// `CreatedBoard`.
#[derive(Debug, Clone)]
pub struct CreatedBoard {
    pub pipeline_id: String,
    pub name: String,
    pub slug: String,
    pub version: String,
    pub project_id: Value,
    /// `{ fromStepId, resultKey, templateTarget, decision }`.
    pub waiting: Vec<(String, String, String, bool)>,
}

fn boards_of(document: &Value) -> Outcome<Vec<Value>> {
    core_schemas_pipelineexport_rs::port::document_boards(document.clone()).map_err(Thrown)
}

fn steps_of(value: &Value) -> &[Value] {
    value["steps"].as_array().map_or(&[], Vec::as_slice)
}

fn routes_of(value: &Value) -> &[Value] {
    value["routes"].as_array().map_or(&[], Vec::as_slice)
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

fn author(slug: &str, version: &str) -> String {
    core_templatestatus_rs::port::template_update_author(slug.to_owned(), version.to_owned())
        .unwrap_or_default()
}

fn pipeline_project(store: &Store, pipeline_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        Ok(get_pipeline(connection, pipeline_id)?
            .map_or(Value::Null, |pipeline| pipeline["projectId"].clone()))
    })
}

fn holders(store: &Store, slug: &str, project_id: &Value) -> Outcome<Vec<Holder>> {
    store.read(|connection| template_board_holders(connection, slug, project_id))
}

fn origin_of(store: &Store, pipeline_id: &str) -> Outcome<Option<PipelineOrigin>> {
    store.read(|connection| get_pipeline_origin(connection, pipeline_id))
}

fn step(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| get_step(connection, id))
}

fn agents(store: &Store) -> Outcome<Value> {
    Ok(Value::Array(store.read(list_agents)?))
}

fn module_id(store: &Store, slug: &str) -> Outcome<String> {
    Ok(
        crate::core::roles::assist_output::get_module_by_slug(store, slug)?
            .and_then(|module| module["id"].as_str().map(str::to_owned))
            .unwrap_or_else(|| slug.to_owned()),
    )
}

/// `agentNamedForKind(agents, steps, kind) ?? agentForKind(agents, kind, projectId)`'s id.
fn agent_for(agents: &Value, steps: &Value, kind: &Value, project_id: &Value) -> Outcome<Value> {
    let named = desktop_stepagents_rs::port::agent_named_for_kind(
        agents.clone(),
        steps.clone(),
        kind.clone(),
    )
    .map_err(Thrown)?;
    let agent = match named {
        Some(agent) => Some(agent),
        None => desktop_stepagents_rs::port::agent_for_kind(
            agents.clone(),
            kind.clone(),
            project_id.clone(),
            eo_js::undefined_value(),
        )
        .map_err(Thrown)?,
    };
    Ok(agent.map_or(Value::Null, |agent| agent["id"].clone()))
}

/// `applyTemplateUpdates(db, history, options)`.
pub fn apply_template_updates(
    store: &Store,
    history: &TemplateHistory,
    is_the_record: bool,
) -> Outcome<Vec<UpdateResult>> {
    let now = store.now();
    let (created, waiting) = create_added_boards(store, history, is_the_record, now)?;
    let mut installations: Vec<((String, Value), Vec<String>)> = Vec::new();
    for pipeline in store.read(|connection| list_pipelines(connection, None, false))? {
        let pipeline_id = pipeline["id"].as_str().unwrap_or_default().to_owned();
        if !is_the_record && held_by_the_record(store, &pipeline_id)? {
            retire_obsolete_hold(store, &pipeline_id, now)?;
            continue;
        }
        if created.iter().any(|board| board.pipeline_id == pipeline_id) {
            continue;
        }
        let Some(origin) = origin_of(store, &pipeline_id)? else {
            continue;
        };
        let key = (origin.slug.clone(), pipeline["projectId"].clone());
        match installations.iter_mut().find(|(held, _)| *held == key) {
            Some((_, ids)) => ids.push(pipeline_id),
            None => installations.push((key, vec![pipeline_id])),
        }
    }
    let mut results = Vec::new();
    for (key, pipeline_ids) in installations {
        if let Some((_, kinds)) = waiting.iter().find(|(held, _)| *held == key) {
            for pipeline_id in &pipeline_ids {
                let Some(origin) = origin_of(store, pipeline_id)? else {
                    continue;
                };
                let Some(template) = newer_template_version(&origin, history) else {
                    continue;
                };
                results.push(UpdateResult {
                    pipeline_id: pipeline_id.clone(),
                    slug: origin.slug.clone(),
                    from: origin.version.clone(),
                    to: template.version.clone(),
                    outcome: Outcome_::Waiting {
                        kinds: kinds.clone(),
                    },
                });
            }
            continue;
        }
        match update_installation(store, &pipeline_ids, history, now, is_the_record, &created) {
            Ok(done) => results.extend(done),
            Err(error) => eprintln!(
                "[eo] the template update for pipelines {} could not be compared and was left for the next launch: {error}",
                pipeline_ids.join(", ")
            ),
        }
    }
    Ok(results)
}

type Waiting = Vec<((String, Value), Vec<String>)>;

fn create_added_boards(
    store: &Store,
    history: &TemplateHistory,
    is_the_record: bool,
    now: i64,
) -> Outcome<(Vec<CreatedBoard>, Waiting)> {
    let mut installations: Vec<((String, Value), Vec<PipelineOrigin>)> = Vec::new();
    for pipeline in store.read(|connection| list_pipelines(connection, None, false))? {
        let pipeline_id = pipeline["id"].as_str().unwrap_or_default();
        if !is_the_record && held_by_the_record(store, pipeline_id)? {
            continue;
        }
        let Some(origin) = origin_of(store, pipeline_id)? else {
            continue;
        };
        let key = (origin.slug.clone(), pipeline["projectId"].clone());
        match installations.iter_mut().find(|(held, _)| *held == key) {
            Some((_, origins)) => origins.push(origin),
            None => installations.push((key, vec![origin])),
        }
    }

    let mut created = Vec::new();
    let mut waiting: Waiting = Vec::new();
    for ((slug, project_id), origins) in installations {
        let Some(newest) = history.newest(&slug) else {
            continue;
        };
        if !origins
            .iter()
            .any(|origin| compare_template_versions(&newest.version, &origin.version).is_gt())
        {
            continue;
        }
        let mut known: Vec<Value> = Vec::new();
        for holder in holders(store, &slug, &project_id)? {
            if let Some(origin) = origin_of(store, &holder.pipeline_id)? {
                known.extend(
                    boards_of(&origin.base)?
                        .iter()
                        .map(|board| board["key"].clone()),
                );
            }
        }
        let boards = boards_of(&newest.document)?;
        let added: Vec<usize> = boards
            .iter()
            .enumerate()
            .filter(|(index, board)| {
                *index > 0 && !steps_of(board).is_empty() && !known.contains(&board["key"])
            })
            .map(|(index, _)| index)
            .collect();
        if added.is_empty() {
            continue;
        }
        let installation = Installation {
            slug: slug.clone(),
            project_id: project_id.clone(),
        };
        let attempt = (|| -> Outcome<Option<Vec<String>>> {
            let kinds: Vec<String> = added
                .iter()
                .flat_map(|index| steps_of(&boards[*index]).iter())
                .filter(|step| step["type"] == "agent")
                .filter_map(|step| step["ownerRole"].as_str().map(str::to_owned))
                .collect();
            let binding = bind_added_kinds(store, &installation, &newest.document, &kinds)?;
            if !binding.waiting.is_empty() {
                let title = newest.document["template"]["title"]
                    .as_str()
                    .unwrap_or_default();
                ask_for_kinds(
                    store,
                    &installation,
                    &binding.waiting,
                    title,
                    &newest.version,
                    is_the_record,
                    now,
                )?;
                return Ok(Some(
                    binding
                        .waiting
                        .iter()
                        .map(|wait| wait.kind.clone())
                        .collect(),
                ));
            }
            let title = newest.document["template"]["title"]
                .as_str()
                .unwrap_or_default();
            let boards = transaction(store, || {
                let boards = create_template_boards(
                    store,
                    &newest.document,
                    &added,
                    &project_id,
                    Some(&author(&slug, &newest.version)),
                    Some(&format!(
                        "Created by the {title} template's {} update, which adds this board.",
                        newest.version
                    )),
                    now,
                    &binding,
                )?;
                share_while_unsplit(store, &project_id, &origins, &boards)?;
                Ok(boards)
            })?;
            created.extend(boards);
            let kinds: Vec<String> = binding.bound.iter().map(|(kind, _)| kind.clone()).collect();
            settle_kinds(store, &installation, &kinds, now)?;
            Ok(None)
        })();
        match attempt {
            Ok(Some(kinds)) => waiting.push(((slug.clone(), project_id.clone()), kinds)),
            Ok(None) => {}
            Err(error) => eprintln!(
                "[eo] the boards the {slug} {} template adds could not be made and are left for the next launch: {error}",
                newest.version
            ),
        }
    }
    Ok((created, waiting))
}

fn share_while_unsplit(
    store: &Store,
    project_id: &Value,
    origins: &[PipelineOrigin],
    boards: &[CreatedBoard],
) -> Outcome<()> {
    if !project_id.is_null() || boards.is_empty() {
        return Ok(());
    }
    let unsplit = store.read(|connection| {
        crate::core::repo::settings::get_setting(connection, SHARED_UNTIL_SPLIT_SETTING, &json!([]))
    })?;
    let mut unsplit: Vec<Value> = unsplit.as_array().cloned().unwrap_or_default();
    if !origins
        .iter()
        .any(|origin| unsplit.contains(&Value::from(origin.pipeline_id.as_str())))
    {
        return Ok(());
    }
    for board in boards {
        let id = Value::from(board.pipeline_id.as_str());
        if !unsplit.contains(&id) {
            unsplit.push(id);
        }
    }
    crate::core::repo::settings::set_setting(
        store,
        SHARED_UNTIL_SPLIT_SETTING,
        &Value::Array(unsplit),
    )
}

/// `createTemplateBoards(db, document, indexes, projectId, version)`. `created_by` and
/// `release_notes` are `None` for the TypeScript's `null`, as the gallery's adopt path passes them.
#[allow(clippy::too_many_arguments)]
pub fn create_template_boards(
    store: &Store,
    document: &Value,
    indexes: &[usize],
    project_id: &Value,
    created_by: Option<&str>,
    release_notes: Option<&str>,
    now: i64,
    bound: &Binding,
) -> Outcome<Vec<CreatedBoard>> {
    let boards = boards_of(document)?;
    let making: Vec<(usize, &Value)> = indexes
        .iter()
        .filter_map(|index| boards.get(*index).map(|board| (*index, board)))
        .collect();
    let mut fresh: Vec<(String, String)> = Vec::new();
    let mut claimed: Vec<String> = Vec::new();
    for (_, board) in &making {
        for each in steps_of(board) {
            let template_id = each["id"].as_str().unwrap_or_default().to_owned();
            let id = if step(store, &template_id)?.is_none() && !claimed.contains(&template_id) {
                template_id.clone()
            } else {
                store.new_id()
            };
            fresh.retain(|(held, _)| *held != template_id);
            fresh.push((template_id, id.clone()));
            claimed.push(id);
        }
    }
    let fresh_of = |id: &str| {
        fresh
            .iter()
            .find(|(held, _)| held == id)
            .map(|(_, own)| own.clone())
    };
    let slug = document["template"]["slug"].as_str().unwrap_or_default();
    let mut elsewhere: Vec<(String, String)> = Vec::new();
    for holder in holders(store, slug, project_id)? {
        for (template_id, id) in &holder.step_ids {
            let id = id.as_str().unwrap_or_default();
            if !elsewhere.iter().any(|(held, _)| held == template_id) && step(store, id)?.is_some()
            {
                elsewhere.push((template_id.clone(), id.to_owned()));
            }
        }
    }
    let target = |id: &str| -> Option<String> {
        if id == USER_ATTENTION_TARGET || id == TERMINAL_TARGET {
            return Some(id.to_owned());
        }
        fresh_of(id).or_else(|| {
            elsewhere
                .iter()
                .find(|(held, _)| held == id)
                .map(|(_, own)| own.clone())
        })
    };
    let agents = agents(store)?;
    let mut running = Vec::new();
    for holder in holders(store, slug, project_id)? {
        running.extend(
            store.read(|connection| list_steps_for_pipeline(connection, &holder.pipeline_id))?,
        );
    }
    let running = Value::Array(running);
    let writer = store.writer().clone();

    transaction(store, || {
        let mut created = Vec::new();
        for (index, board) in &making {
            let head = &board["pipeline"];
            let pipeline_id = store.write(|connection| {
                create_pipeline(
                    connection,
                    &writer,
                    project_id,
                    &head["name"],
                    &head["icon"],
                    now + *index as i64,
                )
            })?;
            let mut waiting: Vec<(String, String, String, bool)> = Vec::new();
            let mut routes: Vec<Map<String, Value>> = Vec::new();
            for route in routes_of(board) {
                let template_target = route["target"].as_str().unwrap_or_default();
                let from_template = route["fromStepId"].as_str().unwrap_or_default();
                let from = fresh_of(from_template).unwrap_or_else(|| from_template.to_owned());
                let mut placed = route.as_object().cloned().unwrap_or_default();
                placed.insert("pipelineId".into(), Value::from(pipeline_id.as_str()));
                placed.insert("fromStepId".into(), Value::from(from.as_str()));
                if let Some(to) = target(template_target) {
                    placed.insert("target".into(), Value::from(to));
                    routes.push(placed);
                    continue;
                }
                let decision = steps_of(board)
                    .iter()
                    .any(|each| each["id"] == route["fromStepId"] && each["type"] == "user");
                waiting.push((
                    from,
                    text_of(&route["resultKey"]),
                    template_target.to_owned(),
                    decision,
                ));
                if !decision {
                    placed.insert("target".into(), Value::from(USER_ATTENTION_TARGET));
                    routes.push(placed);
                }
            }
            let mut steps = Vec::new();
            for each in steps_of(board) {
                let mut placed = each.as_object().cloned().unwrap_or_default();
                let owner_role = placed.shift_remove("ownerRole").unwrap_or(Value::Null);
                let template_id = placed["id"].as_str().unwrap_or_default().to_owned();
                let id = fresh_of(&template_id).unwrap_or(template_id);
                let agent_id = if placed["type"] == "agent" {
                    match owner_role.as_str().and_then(|kind| bound.get(kind)) {
                        Some(chosen) => Value::from(chosen),
                        None => agent_for(&agents, &running, &owner_role, project_id)?,
                    }
                } else {
                    Value::Null
                };
                let entry_action = match (&placed["type"], &placed["entryAction"]) {
                    (Value::String(kind), Value::String(module)) if kind == "module" => {
                        Value::from(module_id(store, module)?)
                    }
                    (_, entry) => entry.clone(),
                };
                let results: Vec<Value> = placed["results"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|result| {
                        !waiting.iter().any(|(from, key, _, decision)| {
                            *decision && *from == id && Some(key.as_str()) == result["key"].as_str()
                        })
                    })
                    .collect();
                placed.insert("id".into(), Value::from(id.as_str()));
                placed.insert("agentId".into(), agent_id);
                placed.insert("pipelineId".into(), Value::from(pipeline_id.as_str()));
                placed.insert("entryAction".into(), entry_action);
                placed.insert("moduleVersion".into(), Value::Null);
                placed.insert("results".into(), Value::Array(results));
                placed.insert("offBoard".into(), Value::Bool(false));
                steps.push(placed);
            }
            let entry = match head["entryStepId"].as_str() {
                None => Value::Null,
                Some(entry) => fresh_of(entry).map_or(Value::Null, Value::from),
            };
            let mut rules = Vec::new();
            for rule in head["entryRules"].as_array().into_iter().flatten() {
                let mut rule = rule.as_object().cloned().unwrap_or_default();
                rule.shift_remove("moduleVersion");
                if rule.get("kind").and_then(Value::as_str) == Some("module")
                    && let Some(Value::String(module)) = rule.get("module").cloned()
                {
                    rule.insert("module".into(), Value::from(module_id(store, &module)?));
                }
                rules.push(Value::Object(rule));
            }
            let options = GraphOptions {
                entry_step_id: Some(entry),
                entry_rules: Some(rules),
                created_by: created_by.map(str::to_owned),
                release_notes: release_notes.map(str::to_owned),
            };
            let written = store.write(|connection| {
                replace_pipeline_graph(connection, &writer, &pipeline_id, &steps, &routes, &options)
            })?;
            if let Err(holding) = written {
                let ids: Vec<String> = holding.iter().map(|hold| hold.step_id.clone()).collect();
                return Err(thrown(format!(
                    "A freshly created pipeline refused its graph: {}",
                    ids.join(", ")
                )));
            }
            let mut step_ids = Map::new();
            for each in steps_of(board) {
                let template_id = each["id"].as_str().unwrap_or_default();
                step_ids.insert(
                    template_id.to_owned(),
                    Value::from(fresh_of(template_id).unwrap_or_else(|| template_id.to_owned())),
                );
            }
            store.write(|connection| {
                record_pipeline_origin(connection, &writer, &pipeline_id, document, &step_ids, None)
            })?;
            created.push(CreatedBoard {
                pipeline_id,
                name: text_of(&head["name"]),
                slug: slug.to_owned(),
                version: document["template"]["version"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                project_id: project_id.clone(),
                waiting,
            });
        }
        Ok(created)
    })
}

/// `pointRoutesWaitingOn(db, pipelineId, slug, previous, next, createdBy)`.
pub(crate) fn point_routes_waiting_on(
    store: &Store,
    pipeline_id: &str,
    slug: &str,
    previous: &Map<String, Value>,
    next: &Map<String, Value>,
    created_by: &str,
) -> Outcome<()> {
    let mut gained: Vec<(String, String)> = Vec::new();
    for (template_id, id) in next {
        let id = id.as_str().unwrap_or_default();
        if previous.get(template_id).and_then(Value::as_str) == Some(id) {
            continue;
        }
        if step(store, id)?.is_some_and(|held| held["pipelineId"] == pipeline_id) {
            gained.push((template_id.clone(), id.to_owned()));
        }
    }
    if gained.is_empty() {
        return Ok(());
    }
    let project_id = pipeline_project(store, pipeline_id)?;
    let writer = store.writer().clone();
    for holder in holders(store, slug, &project_id)? {
        if holder.pipeline_id == pipeline_id {
            continue;
        }
        let Some(origin) = origin_of(store, &holder.pipeline_id)? else {
            continue;
        };
        let Some(index) =
            core_schemas_pipelineexport_rs::port::board_holding(origin.base.clone(), origin.held())
                .map_err(Thrown)?
        else {
            continue;
        };
        let based = boards_of(&origin.base)?[index as usize].clone();
        let mut steps: Vec<Map<String, Value>> = store
            .read(|connection| list_steps_for_pipeline(connection, &holder.pipeline_id))?
            .into_iter()
            .map(|each| {
                let mut each = each.as_object().cloned().unwrap_or_default();
                each.shift_remove("ownerPersonId");
                each.shift_remove("ownerGroupId");
                each
            })
            .collect();
        let mut routes: Vec<Map<String, Value>> = store
            .read(|connection| list_routes_for_pipeline(connection, &holder.pipeline_id))?
            .into_iter()
            .map(|each| {
                let mut each = each.as_object().cloned().unwrap_or_default();
                each.shift_remove("id");
                each
            })
            .collect();
        let mut changed = false;
        for route in routes_of(&based) {
            let Some(to) = route["target"]
                .as_str()
                .and_then(|target| gained.iter().find(|(held, _)| held == target))
                .map(|(_, id)| id.clone())
            else {
                continue;
            };
            let Some(from) = route["fromStepId"]
                .as_str()
                .and_then(|from| origin.local(from))
                .map(str::to_owned)
            else {
                continue;
            };
            if let Some(current) = routes.iter_mut().find(|each| {
                each["fromStepId"] == from.as_str() && each["resultKey"] == route["resultKey"]
            }) {
                if current["target"] != USER_ATTENTION_TARGET {
                    continue;
                }
                current.insert("target".into(), Value::from(to));
                changed = true;
                continue;
            }
            let result = steps_of(&based)
                .iter()
                .find(|each| each["id"] == route["fromStepId"])
                .and_then(|each| {
                    each["results"]
                        .as_array()?
                        .iter()
                        .find(|result| result["key"] == route["resultKey"])
                        .cloned()
                });
            let Some(held) = steps.iter_mut().find(|each| each["id"] == from.as_str()) else {
                continue;
            };
            let Some(result) = result else { continue };
            let offered = held["results"].as_array().is_some_and(|results| {
                results.iter().any(|each| each["key"] == route["resultKey"])
            });
            if held["type"] != "user" || offered {
                continue;
            }
            let mut results = held["results"].as_array().cloned().unwrap_or_default();
            results.push(result);
            held.insert("results".into(), Value::Array(results));
            let mut added = Map::new();
            added.insert(
                "pipelineId".into(),
                Value::from(holder.pipeline_id.as_str()),
            );
            added.insert("fromStepId".into(), Value::from(from.as_str()));
            added.insert("resultKey".into(), route["resultKey"].clone());
            added.insert("label".into(), route["label"].clone());
            added.insert("tone".into(), route["tone"].clone());
            added.insert("target".into(), Value::from(to));
            added.insert("position".into(), route["position"].clone());
            added.insert(
                "traversalLimit".into(),
                route.get("traversalLimit").cloned().unwrap_or(Value::Null),
            );
            routes.push(added);
            changed = true;
        }
        if !changed {
            continue;
        }
        let name = store
            .read(|connection| get_pipeline(connection, pipeline_id))?
            .and_then(|pipeline| pipeline["name"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "another board".to_owned());
        let options = GraphOptions {
            created_by: Some(created_by.to_owned()),
            release_notes: Some(format!(
                "Pointed the routes that waited for {name} at the steps its template update added."
            )),
            ..GraphOptions::default()
        };
        // A step still holding work refuses it, and the routes wait on, as the TypeScript ignores it.
        let _ = store.write(|connection| {
            replace_pipeline_graph(
                connection,
                &writer,
                &holder.pipeline_id,
                &steps,
                &routes,
                &options,
            )
        })?;
    }
    Ok(())
}

/// `retireObsoleteHold(db, pipelineId, now)`.
fn retire_obsolete_hold(store: &Store, pipeline_id: &str, now: i64) -> Outcome<bool> {
    let Some(obsolete) = store.read(|connection| open_update_conflict(connection, pipeline_id))?
    else {
        return Ok(false);
    };
    resolve_update_conflict(store, &obsolete.id, HELD_BY_THE_RECORD_RESOLUTION, now)?;
    eprintln!(
        "[eo] the {} {} update held here for pipeline {pipeline_id} was closed: your organisation's record holds that pipeline now, and holds its updates.",
        obsolete.template_slug, obsolete.to_version
    );
    Ok(true)
}

/// `heldByTheRecord(db, pipelineId)`.
pub(crate) fn held_by_the_record(store: &Store, pipeline_id: &str) -> Outcome<bool> {
    let project_id = pipeline_project(store, pipeline_id)?;
    store.read(|connection| {
        if let Some(project) = project_id.as_str()
            && crate::core::record::record_role::project_moved_to_the_record(connection, project)?
        {
            return Ok(true);
        }
        Ok(crate::core::store::sql::first(
            connection,
            "SELECT section FROM published_sections WHERE published_sections.section = ?1",
            &[crate::core::store::sql::bound("pipelines")],
        )?
        .is_some())
    })
}

/// `kindsToBind(agents, steps)`.
fn kinds_to_bind(agents: &Value, steps: &[Value]) -> Outcome<Vec<String>> {
    let mut kinds = Vec::new();
    for each in steps {
        let Some(kind) = each["ownerRole"].as_str() else {
            continue;
        };
        if each["type"] != "agent" {
            continue;
        }
        let kept = !each["agentId"].is_null()
            && core_domain_rs::port::step_agent_kind(agents.clone(), each.clone())
                .map_err(Thrown)?
                == each["ownerRole"];
        if !kept {
            kinds.push(kind.to_owned());
        }
    }
    Ok(kinds)
}

/// `newerTemplateVersion(origin, history)`.
pub fn newer_template_version<'h>(
    origin: &PipelineOrigin,
    history: &'h TemplateHistory,
) -> Option<&'h TemplateVersion> {
    history
        .newest(&origin.slug)
        .filter(|newest| compare_template_versions(&newest.version, &origin.version).is_gt())
}

/// `installedStepIds(...)`'s answer: a template step id to the step the installation runs.
#[derive(Clone)]
pub(crate) struct Local {
    step_ids: Map<String, Value>,
    own: Vec<String>,
    elsewhere: Vec<(String, String)>,
}

impl Local {
    fn get(&self, id: &str) -> String {
        if let Some(local) = self.step_ids.get(id).and_then(Value::as_str) {
            return local.to_owned();
        }
        if self.own.iter().any(|own| own == id) {
            return id.to_owned();
        }
        self.elsewhere
            .iter()
            .find(|(held, _)| held == id)
            .map_or_else(|| id.to_owned(), |(_, local)| local.clone())
    }
}

/// `PipelineComparison`.
pub(crate) struct Comparison {
    pub(crate) origin: PipelineOrigin,
    pub(crate) template: TemplateVersion,
    pub(crate) base: Value,
    pub(crate) current: Value,
    pub(crate) next: Value,
    pub(crate) merge: Value,
    pub(crate) base_board: Value,
    pub(crate) next_board: Value,
}

fn installed_step_ids(
    store: &Store,
    origin: &PipelineOrigin,
    document: &Value,
    board: usize,
    siblings: Option<&[(String, String)]>,
) -> Outcome<Local> {
    let boards = boards_of(document)?;
    let chosen = boards
        .get(board)
        .or_else(|| boards.first())
        .cloned()
        .unwrap_or(Value::Null);
    let own: Vec<String> = steps_of(&chosen)
        .iter()
        .filter_map(|each| each["id"].as_str().map(str::to_owned))
        .collect();
    let elsewhere = match siblings {
        Some(siblings) => siblings.to_vec(),
        None => sibling_step_ids(store, &origin.slug, &origin.pipeline_id, &own)?,
    };
    Ok(Local {
        step_ids: origin.step_ids.clone(),
        own,
        elsewhere,
    })
}

fn sibling_step_ids(
    store: &Store,
    slug: &str,
    pipeline_id: &str,
    own: &[String],
) -> Outcome<Vec<(String, String)>> {
    let project_id = pipeline_project(store, pipeline_id)?;
    let mut ids: Vec<(String, String)> = Vec::new();
    for holder in holders(store, slug, &project_id)? {
        if holder.pipeline_id == pipeline_id {
            continue;
        }
        for (template_id, id) in &holder.step_ids {
            if !own.contains(template_id) && !ids.iter().any(|(held, _)| held == template_id) {
                ids.push((
                    template_id.clone(),
                    id.as_str().unwrap_or_default().to_owned(),
                ));
            }
        }
    }
    Ok(ids)
}

/// `graphOfDocument(db, pipelineId, document, local)`.
fn graph_of_document(
    store: &Store,
    pipeline_id: &str,
    document: &Value,
    local: &Local,
) -> Outcome<Value> {
    let mut sorted: Vec<&Value> = steps_of(document).iter().collect();
    sorted.sort_by(|a, b| {
        let (a, b) = (
            a["position"].as_f64().unwrap_or(0.0),
            b["position"].as_f64().unwrap_or(0.0),
        );
        a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut steps = Vec::new();
    for each in sorted {
        let mut placed = each.as_object().cloned().unwrap_or_default();
        let entry_action = match (&placed["type"], &placed["entryAction"]) {
            (Value::String(kind), Value::String(module)) if kind == "module" => {
                Value::from(module_id(store, module)?)
            }
            (_, entry) => entry.clone(),
        };
        let brief = match placed.get("brief") {
            Some(Value::Array(parts)) => Value::Array(
                parts
                    .iter()
                    .map(|part| {
                        let mut part = part.clone();
                        if part["show"] == "output"
                            && let Some(Value::String(step_id)) = part.get("step").cloned()
                        {
                            part["step"] = Value::from(local.get(&step_id));
                        }
                        part
                    })
                    .collect(),
            ),
            _ => Value::Null,
        };
        let id = local.get(placed["id"].as_str().unwrap_or_default());
        placed.insert("id".into(), Value::from(id));
        placed.insert("pipelineId".into(), Value::from(pipeline_id));
        placed.insert("agentId".into(), Value::Null);
        placed.insert("entryAction".into(), entry_action);
        placed.insert("inputs".into(), json!({}));
        placed.insert("timeoutMs".into(), Value::Null);
        placed.insert("workspaceMode".into(), Value::from("isolated"));
        placed.insert("workspaceId".into(), Value::Null);
        placed.insert("offBoard".into(), Value::Bool(false));
        placed.insert("ownerPersonId".into(), Value::Null);
        placed.insert("ownerGroupId".into(), Value::Null);
        placed.insert("moduleVersion".into(), Value::Null);
        placed.insert("brief".into(), brief);
        steps.push(Value::Object(placed));
    }
    let mut routes = Vec::new();
    for route in routes_of(document) {
        let mut placed = route.as_object().cloned().unwrap_or_default();
        let limit = match placed.get("traversalLimit") {
            None | Some(Value::Null) => Value::Null,
            Some(limit) => limit.clone(),
        };
        placed.insert("id".into(), Value::from(store.new_id()));
        placed.insert("pipelineId".into(), Value::from(pipeline_id));
        placed.insert(
            "fromStepId".into(),
            Value::from(local.get(route["fromStepId"].as_str().unwrap_or_default())),
        );
        placed.insert(
            "target".into(),
            Value::from(local.get(route["target"].as_str().unwrap_or_default())),
        );
        placed.insert("traversalLimit".into(), limit);
        routes.push(Value::Object(placed));
    }
    Ok(json!({ "steps": steps, "routes": routes }))
}

/// `compareWithTemplate(db, pipelineId, template, nextSiblings)`.
pub(crate) fn compare_with_template(
    store: &Store,
    pipeline_id: &str,
    template: &TemplateVersion,
    next_siblings: Option<&[(String, String)]>,
) -> Outcome<Option<(Comparison, Local)>> {
    let Some(origin) = origin_of(store, pipeline_id)? else {
        return Ok(None);
    };
    let held = origin.held();
    let base_index =
        core_schemas_pipelineexport_rs::port::board_holding(origin.base.clone(), held.clone())
            .map_err(Thrown)?;
    let next_index = core_schemas_pipelineexport_rs::port::same_board(
        origin.base.clone(),
        held,
        template.document.clone(),
    )
    .map_err(Thrown)?;
    let (Some(base_index), Some(next_index)) = (base_index, next_index) else {
        return Ok(None);
    };
    let base_board =
        core_schemas_pipelineexport_rs::port::board_document(origin.base.clone(), base_index)
            .map_err(Thrown)?;
    let next_board =
        core_schemas_pipelineexport_rs::port::board_document(template.document.clone(), next_index)
            .map_err(Thrown)?;
    let next_local = installed_step_ids(
        store,
        &origin,
        &template.document,
        next_index as usize,
        next_siblings,
    )?;
    let base_local = installed_step_ids(store, &origin, &origin.base, base_index as usize, None)?;
    let base = graph_of_document(store, pipeline_id, &base_board, &base_local)?;
    let next = graph_of_document(store, pipeline_id, &next_board, &next_local)?;
    let agents = agents(store)?;
    let mut steps = Vec::new();
    for each in store.read(|connection| list_steps_for_pipeline(connection, pipeline_id))? {
        if each["offBoard"] == Value::Bool(true) {
            continue;
        }
        steps.push(desktop_stepagents_rs::port::with_kind(agents.clone(), each).map_err(Thrown)?);
    }
    let routes = store.read(|connection| list_routes_for_pipeline(connection, pipeline_id))?;
    let current = json!({ "steps": steps, "routes": routes });
    let merge =
        templatemerge_rs::port::merge_three_way(base.clone(), current.clone(), next.clone())
            .map_err(Thrown)?;
    Ok(Some((
        Comparison {
            origin,
            template: template.clone(),
            base,
            current,
            next,
            merge,
            base_board,
            next_board,
        },
        next_local,
    )))
}

struct Candidate {
    pipeline_id: String,
    origin: PipelineOrigin,
    template: TemplateVersion,
    open: Option<Conflict>,
}

struct Prepared {
    candidate: usize,
    compared: Comparison,
    taken: usize,
    steps: Vec<Value>,
    routes: Vec<Value>,
    step_ids: Map<String, Value>,
    entry_step_id: Value,
    siblings: Vec<(String, String)>,
}

fn summary(candidate: &Candidate, outcome: Outcome_) -> UpdateResult {
    UpdateResult {
        pipeline_id: candidate.pipeline_id.clone(),
        slug: candidate.origin.slug.clone(),
        from: candidate.origin.version.clone(),
        to: candidate.template.version.clone(),
        outcome,
    }
}

fn notes_of(
    store: &Store,
    history: &TemplateHistory,
    created: &[CreatedBoard],
    candidate: &Candidate,
) -> Outcome<(String, Vec<CreatedBoard>)> {
    let project_id = pipeline_project(store, &candidate.pipeline_id)?;
    let made_here: Vec<CreatedBoard> = created
        .iter()
        .filter(|board| board.slug == candidate.origin.slug && board.project_id == project_id)
        .cloned()
        .collect();
    let mut lines = vec![release_notes(
        history,
        &candidate.origin,
        &candidate.template,
    )];
    lines.extend(
        made_here
            .iter()
            .map(|board| format!("Created the {} board this version adds.", board.name)),
    );
    let notes = lines
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Ok((notes, made_here))
}

fn update_installation(
    store: &Store,
    pipeline_ids: &[String],
    history: &TemplateHistory,
    now: i64,
    is_the_record: bool,
    created: &[CreatedBoard],
) -> Outcome<Vec<UpdateResult>> {
    let mut results = Vec::new();
    let mut candidates: Vec<Candidate> = Vec::new();
    for pipeline_id in pipeline_ids {
        let Some(origin) = origin_of(store, pipeline_id)? else {
            continue;
        };
        let Some(template) = newer_template_version(&origin, history) else {
            continue;
        };
        let open = store.read(|connection| open_update_conflict(connection, pipeline_id))?;
        if let Some(open) = &open
            && open.to_version == template.version
        {
            if announce_held_update(store, open, is_the_record, now)? {
                results.push(UpdateResult {
                    pipeline_id: pipeline_id.clone(),
                    slug: origin.slug.clone(),
                    from: open.from_version.clone(),
                    to: open.to_version.clone(),
                    outcome: Outcome_::Conflict {
                        conflict_id: open.id.clone(),
                    },
                });
            }
            continue;
        }
        candidates.push(Candidate {
            pipeline_id: pipeline_id.clone(),
            origin,
            template: template.clone(),
            open,
        });
    }
    let mut batch: Vec<usize> = (0..candidates.len()).collect();

    let mut minted: Vec<((String, String), String)> = Vec::new();
    let mut bound_kinds: Vec<(Installation, Vec<String>)> = Vec::new();
    while !batch.is_empty() {
        let planned = planned_step_ids(store, &candidates, &batch, &mut minted)?;
        let mut prepared: Vec<Prepared> = Vec::new();
        let mut leaving: Vec<usize> = Vec::new();
        bound_kinds.clear();
        for &index in &batch {
            let candidate = &candidates[index];
            let siblings = next_sibling_step_ids(store, candidate, &planned)?;
            let Some((compared, _)) = compare_with_template(
                store,
                &candidate.pipeline_id,
                &candidate.template,
                Some(&siblings),
            )?
            else {
                leaving.push(index);
                continue;
            };
            if compared.merge["ok"] != Value::Bool(true) {
                let conflicts = compared.merge["comparison"]["conflicts"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let (notes, made_here) = notes_of(store, history, created, candidate)?;
                let conflict_id = hold_update(
                    store,
                    &compared,
                    &notes,
                    &conflicts,
                    &[],
                    now,
                    is_the_record,
                    &made_here,
                )?;
                results.push(summary(candidate, Outcome_::Conflict { conflict_id }));
                leaving.push(index);
                continue;
            }
            let installation = Installation {
                slug: candidate.origin.slug.clone(),
                project_id: pipeline_project(store, &candidate.pipeline_id)?,
            };
            let merged_steps = compared.merge["merged"]["steps"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let kinds = kinds_to_bind(&agents(store)?, &merged_steps)?;
            let binding =
                bind_added_kinds(store, &installation, &candidate.template.document, &kinds)?;
            if !binding.waiting.is_empty() {
                let title = candidate.template.document["template"]["title"]
                    .as_str()
                    .unwrap_or_default();
                ask_for_kinds(
                    store,
                    &installation,
                    &binding.waiting,
                    title,
                    &candidate.template.version,
                    is_the_record,
                    now,
                )?;
                let kinds: Vec<String> = binding
                    .waiting
                    .iter()
                    .map(|wait| wait.kind.clone())
                    .collect();
                results.extend(batch.iter().map(|each| {
                    summary(
                        &candidates[*each],
                        Outcome_::Waiting {
                            kinds: kinds.clone(),
                        },
                    )
                }));
                return Ok(results);
            }
            bound_kinds.push((
                installation,
                binding.bound.iter().map(|(kind, _)| kind.clone()).collect(),
            ));
            let pipeline_id = candidate.pipeline_id.clone();
            let (steps, routes, step_ids) = place_merge(
                store,
                &compared,
                &mut |id| minted_id(store, &mut minted, &pipeline_id, id),
                &binding,
            )?;
            let current_entry = store
                .read(|connection| get_pipeline(connection, &candidate.pipeline_id))?
                .map_or(Value::Null, |pipeline| pipeline["entryStepId"].clone());
            let entry_step_id = merged_entry_step(&compared, &current_entry, &step_ids);
            let taken = compared.merge["comparison"]["changes"]
                .as_array()
                .map_or(0, |changes| {
                    changes
                        .iter()
                        .filter(|change| change["outcome"] == "template")
                        .count()
                });
            prepared.push(Prepared {
                candidate: index,
                compared,
                taken,
                steps,
                routes,
                step_ids,
                entry_step_id,
                siblings,
            });
        }
        if !leaving.is_empty() {
            batch.retain(|index| !leaving.contains(index));
            continue;
        }

        let alongside: Alongside = prepared
            .iter()
            .map(|each| {
                (
                    candidates[each.candidate].pipeline_id.clone(),
                    each.steps.clone(),
                    each.routes.clone(),
                )
            })
            .collect();
        for each in &prepared {
            if each.taken == 0 {
                continue;
            }
            let candidate = &candidates[each.candidate];
            let mut problems = unheld_links(store, each)?;
            for problem in stored_graph_problems(
                store,
                &candidate.pipeline_id,
                &each.steps,
                &each.routes,
                &each.entry_step_id,
                &alongside,
            )? {
                if problem["severity"] == "error" {
                    problems.push(text_of(&problem["message"]));
                }
            }
            if problems.is_empty() {
                continue;
            }
            let (notes, made_here) = notes_of(store, history, created, candidate)?;
            let conflict_id = hold_update(
                store,
                &each.compared,
                &notes,
                &[],
                &problems,
                now,
                is_the_record,
                &made_here,
            )?;
            results.push(summary(candidate, Outcome_::Conflict { conflict_id }));
            leaving.push(each.candidate);
        }
        if !leaving.is_empty() {
            batch.retain(|index| !leaving.contains(index));
            continue;
        }

        match write_installation(store, history, created, &candidates, &prepared, now)? {
            Err((refused, messages)) => {
                let each = &prepared[refused];
                let candidate = &candidates[each.candidate];
                let (notes, made_here) = notes_of(store, history, created, candidate)?;
                let conflict_id = hold_update(
                    store,
                    &each.compared,
                    &notes,
                    &[],
                    &messages,
                    now,
                    is_the_record,
                    &made_here,
                )?;
                results.push(summary(candidate, Outcome_::Conflict { conflict_id }));
                let gone = each.candidate;
                batch.retain(|index| *index != gone);
                continue;
            }
            Ok(applied) => {
                for (installation, kinds) in &bound_kinds {
                    settle_kinds(store, installation, kinds, now)?;
                }
                for (each, version) in prepared.iter().zip(applied) {
                    let candidate = &candidates[each.candidate];
                    results.push(summary(
                        candidate,
                        match version {
                            None => Outcome_::CaughtUp,
                            Some(version) => Outcome_::Applied {
                                version,
                                changes: each.taken,
                            },
                        },
                    ));
                }
                break;
            }
        }
    }
    Ok(results)
}

/// The candidate whose graph was refused, and why.
type Refused = (usize, Vec<String>);

/// `writeInstallation(db, prepared, notesOf, now)`: each pipeline's version, or the one whose
/// graph was refused and why.
fn write_installation(
    store: &Store,
    history: &TemplateHistory,
    created: &[CreatedBoard],
    candidates: &[Candidate],
    prepared: &[Prepared],
    now: i64,
) -> Outcome<Result<Vec<Option<Value>>, Refused>> {
    let writer = store.writer().clone();
    let mut refused: Option<Refused> = None;
    let written = transaction(store, || {
        let mut applied = Vec::new();
        for (position, each) in prepared.iter().enumerate() {
            let candidate = &candidates[each.candidate];
            let pipeline_id = &candidate.pipeline_id;
            let by = author(&candidate.origin.slug, &candidate.template.version);
            let mut version = None;
            if each.taken > 0 {
                let (notes, _) = notes_of(store, history, created, candidate)?;
                let preserved: Vec<Value> = store
                    .read(|connection| list_steps_for_pipeline(connection, pipeline_id))?
                    .into_iter()
                    .filter(|step| step["offBoard"] == Value::Bool(true))
                    .collect();
                let steps: Vec<Map<String, Value>> = each
                    .steps
                    .iter()
                    .chain(preserved.iter())
                    .map(|step| {
                        let mut step = step.as_object().cloned().unwrap_or_default();
                        step.shift_remove("ownerPersonId");
                        step.shift_remove("ownerGroupId");
                        step
                    })
                    .collect();
                let routes: Vec<Map<String, Value>> = each
                    .routes
                    .iter()
                    .map(|route| {
                        let mut route = route.as_object().cloned().unwrap_or_default();
                        route.shift_remove("id");
                        route
                    })
                    .collect();
                let options = GraphOptions {
                    entry_step_id: Some(each.entry_step_id.clone()),
                    created_by: Some(by.clone()),
                    release_notes: (!notes.is_empty()).then_some(notes),
                    ..GraphOptions::default()
                };
                let replaced = store.write(|connection| {
                    replace_pipeline_graph(
                        connection,
                        &writer,
                        pipeline_id,
                        &steps,
                        &routes,
                        &options,
                    )
                })?;
                let number = match replaced {
                    Ok(number) => number,
                    Err(holding) => {
                        refused = Some((position, holding_messages(&holding)));
                        return Err(thrown("a template update's graph was refused"));
                    }
                };
                store.write(|connection| {
                    record_applied_template_update(
                        connection,
                        pipeline_id,
                        &candidate.template.version,
                        &number,
                        now,
                    )
                })?;
                version = Some(number);
            }
            store.write(|connection| {
                record_pipeline_origin(
                    connection,
                    &writer,
                    pipeline_id,
                    &candidate.template.document,
                    &each.step_ids,
                    None,
                )
            })?;
            store.write(|connection| {
                bind_resting_items_to_current_version(connection, &writer, pipeline_id)
            })?;
            if let Some(open) = &candidate.open {
                resolve_update_conflict(store, &open.id, "superseded", now)?;
            }
            applied.push(version);
        }
        for each in prepared {
            let candidate = &candidates[each.candidate];
            point_routes_waiting_on(
                store,
                &candidate.pipeline_id,
                &candidate.origin.slug,
                &candidate.origin.step_ids,
                &each.step_ids,
                &author(&candidate.origin.slug, &candidate.template.version),
            )?;
        }
        Ok(applied)
    });
    match (written, refused) {
        (Ok(applied), _) => Ok(Ok(applied)),
        (Err(_), Some(refused)) => Ok(Err(refused)),
        (Err(error), None) => Err(error),
    }
}

fn holding_messages(holding: &[Holding]) -> Vec<String> {
    holding
        .iter()
        .map(|hold| {
            format!(
                "\"{}\" still holds {} item(s), and the update removes it.",
                hold.step_name, hold.count
            )
        })
        .collect()
}

/// A pipeline's planned step ids: each template step id and the id it is given.
type Planned = (String, Vec<(String, String)>);

/// `plannedStepIds(db, batch, minted)`.
fn planned_step_ids(
    store: &Store,
    candidates: &[Candidate],
    batch: &[usize],
    minted: &mut Vec<((String, String), String)>,
) -> Outcome<Vec<Planned>> {
    let mut planned = Vec::new();
    for &index in batch {
        let candidate = &candidates[index];
        let Some(board) = core_schemas_pipelineexport_rs::port::same_board(
            candidate.origin.base.clone(),
            candidate.origin.held(),
            candidate.template.document.clone(),
        )
        .map_err(Thrown)?
        else {
            continue;
        };
        let boards = boards_of(&candidate.template.document)?;
        let mut ids = Vec::new();
        for each in steps_of(&boards[board as usize]) {
            let template_id = each["id"].as_str().unwrap_or_default();
            let id = match candidate.origin.local(template_id) {
                Some(local) => local.to_owned(),
                None => match step(store, template_id)? {
                    None => template_id.to_owned(),
                    Some(holder) if holder["pipelineId"] == candidate.pipeline_id.as_str() => {
                        template_id.to_owned()
                    }
                    Some(_) => minted_id(store, minted, &candidate.pipeline_id, template_id),
                },
            };
            ids.retain(|(held, _): &(String, String)| held != template_id);
            ids.push((template_id.to_owned(), id));
        }
        planned.push((candidate.pipeline_id.clone(), ids));
    }
    Ok(planned)
}

/// `mintedId(minted, pipelineId, templateStepId)`.
fn minted_id(
    store: &Store,
    minted: &mut Vec<((String, String), String)>,
    pipeline_id: &str,
    template_step_id: &str,
) -> String {
    let key = (pipeline_id.to_owned(), template_step_id.to_owned());
    if let Some((_, id)) = minted.iter().find(|(held, _)| *held == key) {
        return id.clone();
    }
    let id = store.new_id();
    minted.push((key, id.clone()));
    id
}

/// `nextSiblingStepIds(db, candidate, planned)`.
fn next_sibling_step_ids(
    store: &Store,
    candidate: &Candidate,
    planned: &[(String, Vec<(String, String)>)],
) -> Outcome<Vec<(String, String)>> {
    let project_id = pipeline_project(store, &candidate.pipeline_id)?;
    let mut ids: Vec<(String, String)> = Vec::new();
    for holder in holders(store, &candidate.origin.slug, &project_id)? {
        if holder.pipeline_id == candidate.pipeline_id {
            continue;
        }
        let entries: Vec<(String, String)> =
            match planned.iter().find(|(id, _)| *id == holder.pipeline_id) {
                Some((_, planned)) => planned.clone(),
                None => holder
                    .step_ids
                    .iter()
                    .map(|(key, id)| (key.clone(), id.as_str().unwrap_or_default().to_owned()))
                    .collect(),
            };
        for (template_id, id) in entries {
            if !ids.iter().any(|(held, _)| *held == template_id) {
                ids.push((template_id, id));
            }
        }
    }
    Ok(ids)
}

/// `unheldLinks(db, prepared)`.
fn unheld_links(store: &Store, prepared: &Prepared) -> Outcome<Vec<String>> {
    let compared = &prepared.compared;
    let boards = boards_of(&compared.template.document)?;
    let own: Vec<&Value> = steps_of(&compared.next_board)
        .iter()
        .map(|each| &each["id"])
        .collect();
    let mut problems = Vec::new();
    for route in routes_of(&compared.next_board) {
        let target = route["target"].as_str().unwrap_or_default();
        if own.contains(&&route["target"])
            || prepared.siblings.iter().any(|(held, _)| held == target)
        {
            continue;
        }
        let Some(board) = boards
            .iter()
            .find(|board| steps_of(board).iter().any(|each| each["id"] == target))
        else {
            continue;
        };
        let Some(from) = route["fromStepId"]
            .as_str()
            .and_then(|from| prepared.step_ids.get(from))
            .and_then(Value::as_str)
        else {
            continue;
        };
        if !prepared.routes.iter().any(|each| {
            each["fromStepId"] == from
                && each["resultKey"] == route["resultKey"]
                && each["target"] == target
        }) {
            continue;
        }
        let Some(target_step) = steps_of(board).iter().find(|each| each["id"] == target) else {
            continue;
        };
        let source = match step(store, from)? {
            Some(held) => text_of(&held["name"]),
            None => steps_of(&compared.next_board)
                .iter()
                .find(|each| each["id"] == route["fromStepId"])
                .map_or_else(|| from.to_owned(), |each| text_of(&each["name"])),
        };
        let board_name = text_of(&board["pipeline"]["name"]);
        problems.push(format!(
            "\"{}\" out of \"{source}\" goes to \"{}\" on {board_name}, which {board_name} does not have here: the update that adds it was not applied, or the step was removed. Resolve {board_name}'s update first, or point the route elsewhere.",
            text_of(&route["label"]),
            text_of(&target_step["name"]),
        ));
    }
    Ok(problems)
}

/// `holdUpdate(db, compared, notes, conflicts, problems, now, isTheRecord, created)`: the
/// conflict's id.
#[allow(clippy::too_many_arguments)]
fn hold_update(
    store: &Store,
    compared: &Comparison,
    notes: &str,
    conflicts: &[Value],
    problems: &[String],
    now: i64,
    is_the_record: bool,
    created: &[CreatedBoard],
) -> Outcome<String> {
    let pipeline_id = compared.origin.pipeline_id.clone();
    let version = compared.template.version.clone();
    let noticed =
        store.read(|connection| update_conflict_noticed(connection, &pipeline_id, &version))?;
    let projects = if noticed {
        Vec::new()
    } else {
        notice_projects(store, &pipeline_id, is_the_record)?
    };
    let writer = store.writer().clone();
    let conflict_id = transaction(store, || {
        if let Some(older) =
            store.read(|connection| open_update_conflict(connection, &pipeline_id))?
        {
            resolve_update_conflict(store, &older.id, "superseded", now)?;
        }
        let template_id = store.write(|connection| {
            store_template_snapshot(connection, &writer, &compared.template.document)
        })?;
        let id = store.new_id();
        let names = comparison_step_names(compared);
        let next_ids: Vec<&Value> = steps_of(&compared.next_board)
            .iter()
            .map(|each| &each["id"])
            .collect();
        let created: Vec<CreatedBoard> = created
            .iter()
            .map(|board| {
                let mut board = board.clone();
                board.waiting.retain(|(_, _, target, _)| {
                    next_ids.iter().any(|id| id.as_str() == Some(target))
                });
                board
            })
            .collect();
        let facts = Facts {
            pipeline_id: pipeline_id.clone(),
            title: text_of(&compared.template.document["template"]["title"]),
            from_version: compared.origin.version.clone(),
            to_version: version.clone(),
            notes: notes.to_owned(),
            conflicts: conflicts.to_vec(),
            problems: problems.to_vec(),
            names,
            created,
        };
        let notice_ids = send_conflict_notices(store, &projects, &id, is_the_record, now, &facts)?;
        store.write(|connection| {
            record_update_conflict(
                connection,
                &id,
                &pipeline_id,
                &compared.origin.slug,
                &compared.origin.version,
                &version,
                &compared.origin.base_id,
                &template_id,
                notes,
                conflicts,
                problems,
                &notice_ids,
                now,
            )
        })?;
        Ok(id)
    })?;
    if !noticed && projects.is_empty() {
        eprintln!(
            "[eo] the {} {version} update to pipeline {pipeline_id} is held; no project has work on it, so nobody was told.",
            compared.origin.slug
        );
    }
    Ok(conflict_id)
}

/// `ConflictNoticeFacts`.
struct Facts {
    pipeline_id: String,
    title: String,
    from_version: String,
    to_version: String,
    notes: String,
    conflicts: Vec<Value>,
    problems: Vec<String>,
    names: Names,
    created: Vec<CreatedBoard>,
}

/// A step's name by id, then the live step's, then the id itself.
pub(crate) struct Names(Vec<(String, String)>);

impl Names {
    pub(crate) fn name(&self, store: &Store, id: &str) -> String {
        if let Some((_, name)) = self.0.iter().find(|(held, _)| held == id) {
            return name.clone();
        }
        step(store, id)
            .ok()
            .flatten()
            .map_or_else(|| id.to_owned(), |held| text_of(&held["name"]))
    }
}

fn comparison_step_names(compared: &Comparison) -> Names {
    let mut names: Vec<(String, String)> = Vec::new();
    for each in steps_of(&compared.current)
        .iter()
        .chain(steps_of(&compared.base))
        .chain(steps_of(&compared.next))
    {
        let id = text_of(&each["id"]);
        if !names.iter().any(|(held, _)| *held == id) {
            names.push((id, text_of(&each["name"])));
        }
    }
    Names(names)
}

pub(crate) fn conflict_step_names(store: &Store, conflict: &Conflict) -> Outcome<Names> {
    let mut names: Vec<(String, String)> = Vec::new();
    for each in
        store.read(|connection| list_steps_for_pipeline(connection, &conflict.pipeline_id))?
    {
        let id = text_of(&each["id"]);
        names.retain(|(held, _)| *held != id);
        names.push((id, text_of(&each["name"])));
    }
    let step_ids = origin_of(store, &conflict.pipeline_id)?
        .map(|origin| origin.step_ids)
        .unwrap_or_default();
    if let Some(snapshot) =
        store.read(|connection| template_snapshot(connection, &conflict.template_id))?
    {
        let steps =
            core_schemas_pipelineexport_rs::port::document_steps(snapshot).map_err(Thrown)?;
        for each in steps.as_array().into_iter().flatten() {
            let template_id = text_of(&each["id"]);
            let id = step_ids
                .get(&template_id)
                .and_then(Value::as_str)
                .map_or(template_id.clone(), str::to_owned);
            if !names.iter().any(|(held, _)| *held == id) {
                names.push((id, text_of(&each["name"])));
            }
        }
    }
    Ok(Names(names))
}

fn send_conflict_notices(
    store: &Store,
    projects: &[Value],
    conflict_id: &str,
    is_the_record: bool,
    now: i64,
    facts: &Facts,
) -> Outcome<Vec<String>> {
    if projects.is_empty() {
        return Ok(Vec::new());
    }
    let body = conflict_notice_body(store, facts)?;
    let options = json!([{ "kind": "open", "label": FIX_WITH_ASSISTANT, "opens": { "type": "updateConflictChat", "conflictId": conflict_id } }]);
    let mut ids = Vec::new();
    for project in projects {
        let sent = send_message_here(
            store,
            &json!({ "projectId": project, "source": TEMPLATE_CONFLICT_SOURCE, "subject": conflict_id, "body": body, "options": options }),
            is_the_record,
            Some(&json!(now)),
        )?;
        for message in sent.as_array().into_iter().flatten() {
            ids.push(text_of(&message["id"]));
        }
    }
    Ok(ids)
}

/// `announceHeldUpdate(db, conflict, isTheRecord, summary, now)`: whether it told anybody.
fn announce_held_update(
    store: &Store,
    conflict: &Conflict,
    is_the_record: bool,
    now: i64,
) -> Outcome<bool> {
    let noticed = store.read(|connection| {
        update_conflict_noticed(connection, &conflict.pipeline_id, &conflict.to_version)
    })?;
    if !conflict.notice_ids.is_empty() || noticed {
        return Ok(false);
    }
    let projects = notice_projects(store, &conflict.pipeline_id, is_the_record)?;
    if projects.is_empty() {
        return Ok(false);
    }
    transaction(store, || {
        let title = store
            .read(|connection| template_snapshot(connection, &conflict.template_id))?
            .and_then(|snapshot| snapshot["template"]["title"].as_str().map(str::to_owned))
            .unwrap_or_else(|| conflict.template_slug.clone());
        let facts = Facts {
            pipeline_id: conflict.pipeline_id.clone(),
            title,
            from_version: conflict.from_version.clone(),
            to_version: conflict.to_version.clone(),
            notes: conflict.notes.clone(),
            conflicts: conflict.conflicts.clone(),
            problems: conflict.problems.clone(),
            names: conflict_step_names(store, conflict)?,
            created: Vec::new(),
        };
        let ids =
            send_conflict_notices(store, &projects, &conflict.id, is_the_record, now, &facts)?;
        store.write(|connection| set_update_conflict_notices(connection, &conflict.id, &ids))
    })?;
    Ok(true)
}

/// `FIELD_WORDS`.
pub(crate) fn field_words(field: &str) -> &'static str {
    match field {
        "type" => "kind of step",
        "entryAction" => "what it runs",
        "ownerRole" => "owner",
        "watch" => "keep checking",
        "inputs" => "inputs",
        "timeoutMs" => "time limit",
        "results" => "results",
        _ => "undefined",
    }
}

/// `describeConflicts(conflicts, stepName, "person")`.
fn describe_conflicts(store: &Store, conflicts: &[Value], names: &Names) -> Vec<String> {
    describe_conflicts_to(store, conflicts, names, false)
}

/// `describeConflicts(conflicts, stepName, reader)`: told to the person (`you`), or to the
/// assistant about the person (W8 LA-2, `describeUpdateConflict`).
pub(crate) fn describe_conflicts_to(
    store: &Store,
    conflicts: &[Value],
    names: &Names,
    assistant: bool,
) -> Vec<String> {
    let they = if assistant { "the person" } else { "you" };
    let target_name = |target: &Value| -> String {
        match target {
            Value::String(target) if target == "user_attention" => "a person".into(),
            Value::String(target) if target == "terminal" => "the end".into(),
            Value::String(target) => format!("**{}**", names.name(store, target)),
            _ => "nowhere".into(),
        }
    };
    let route_side = |value: Option<&Value>| -> String {
        match value {
            None | Some(Value::Null) => "nowhere (no such route)".into(),
            Some(value) => target_name(value.get("target").unwrap_or(&Value::Null)),
        }
    };
    let gone = |value: Option<&Value>| matches!(value, None | Some(Value::Null));
    conflicts
        .iter()
        .map(|change| {
            let key = &change["key"];
            let step_name = |field: &str| names.name(store, key[field].as_str().unwrap_or_default());
            match key["kind"].as_str() {
                Some("route") => format!(
                    "**{}**'s '{}' route: it went to {}; {they} {} it going to {}; the template sends it to {}.",
                    step_name("fromStepId"),
                    text_of(&key["resultKey"]),
                    route_side(change.get("base")),
                    if assistant { "has" } else { "have" },
                    route_side(change.get("current")),
                    route_side(change.get("template")),
                ),
                Some("setting") => format!(
                    "**{}**'s {}: {they} and the template both changed it, differently.",
                    step_name("stepId"),
                    field_words(key["field"].as_str().unwrap_or_default())
                ),
                _ => format!(
                    "The **{}** step: {they} {}, and the template {}.",
                    step_name("stepId"),
                    if gone(change.get("current")) { "removed it" } else { "changed it" },
                    if gone(change.get("template")) { "removes it" } else { "changes it" },
                ),
            }
        })
        .collect()
}

fn conflict_notice_body(store: &Store, facts: &Facts) -> Outcome<String> {
    let name = store
        .read(|connection| get_pipeline(connection, &facts.pipeline_id))?
        .and_then(|pipeline| pipeline["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "A pipeline".to_owned());
    let mut lines = vec![format!(
        "**{name}** could not take the *{}* template's update from {} to {}. Nothing from it was applied, and the pipeline keeps working exactly as it is.",
        facts.title, facts.from_version, facts.to_version
    )];
    if !facts.conflicts.is_empty() {
        lines.push(String::new());
        lines.push("You and the template both changed the same things:".into());
        lines.extend(
            describe_conflicts(store, &facts.conflicts, &facts.names)
                .into_iter()
                .map(|line| format!("- {line}")),
        );
    }
    if !facts.problems.is_empty() {
        lines.push(String::new());
        lines.push("The merged pipeline would not be valid:".into());
        lines.extend(facts.problems.iter().map(|problem| format!("- {problem}")));
    }
    for board in &facts.created {
        let routes: Vec<&(String, String, String, bool)> =
            board.waiting.iter().filter(|route| !route.3).collect();
        let decisions: Vec<&(String, String, String, bool)> =
            board.waiting.iter().filter(|route| route.3).collect();
        let mut line = format!(
            "EO created the **{}** board, which this version adds, so its steps are there to route into while you resolve this.",
            board.name
        );
        if !routes.is_empty() {
            line.push_str(&format!(
                " {} {} for a person until this update is resolved: {} to a step this update adds.",
                routes
                    .iter()
                    .map(|route| format!("Its '{}' route", route.1))
                    .collect::<Vec<_>>()
                    .join(", "),
                if routes.len() == 1 { "waits" } else { "wait" },
                if routes.len() == 1 {
                    "it goes"
                } else {
                    "they go"
                },
            ));
        }
        if !decisions.is_empty() {
            line.push_str(&format!(
                " {} {} not offered on it until this update is resolved: {} to a step this update adds.",
                decisions.iter().map(|route| format!("'{}'", route.1)).collect::<Vec<_>>().join(", "),
                if decisions.len() == 1 { "is" } else { "are" },
                if decisions.len() == 1 { "that decision goes" } else { "those decisions go" },
            ));
        }
        lines.push(String::new());
        lines.push(line);
    }
    if !facts.notes.is_empty() {
        lines.push(String::new());
        lines.push("Release notes:".into());
        lines.extend(facts.notes.split('\n').map(|line| format!("- {line}")));
    }
    lines.push(String::new());
    lines.push(format!(
        "**{FIX_WITH_ASSISTANT}** opens a chat in which the assistant compares the versions and proposes drafts. Nothing changes until you publish one or keep your own."
    ));
    Ok(lines.join("\n"))
}

/// A merged graph placed: its steps, its routes, and the template step ids they hold.
type Placed = (Vec<Value>, Vec<Value>, Map<String, Value>);

/// `placeMerge(db, compared, merged, mint, bound)`: the steps and routes to write, and the
/// template step ids they hold.
fn place_merge(
    store: &Store,
    compared: &Comparison,
    mint: &mut dyn FnMut(&str) -> String,
    bound: &Binding,
) -> Outcome<Placed> {
    let pipeline_id = compared.origin.pipeline_id.as_str();
    let merged = &compared.merge["merged"];
    let merged_steps = steps_of(merged);
    let current_steps = steps_of(&compared.current);
    let before: Vec<&Value> = current_steps.iter().map(|each| &each["id"]).collect();
    let mut renamed: Vec<(String, String)> = Vec::new();
    for each in merged_steps {
        if before.contains(&&each["id"]) {
            continue;
        }
        let id = each["id"].as_str().unwrap_or_default();
        if let Some(holder) = step(store, id)?
            && holder["pipelineId"] != pipeline_id
        {
            let minted = mint(id);
            renamed.push((id.to_owned(), minted));
        }
    }
    let placed = |id: &str| {
        renamed
            .iter()
            .find(|(held, _)| held == id)
            .map_or_else(|| id.to_owned(), |(_, own)| own.clone())
    };
    let added = merged_steps
        .iter()
        .any(|each| !before.contains(&&each["id"]))
        || merged_steps.len() != current_steps.len();

    let agents = agents(store)?;
    let project_id = pipeline_project(store, pipeline_id)?;
    let current_value = Value::Array(current_steps.to_vec());
    let mut steps = Vec::new();
    for (index, each) in merged_steps.iter().enumerate() {
        let agent_id = if each["type"] != "agent" {
            Value::Null
        } else if !each["agentId"].is_null()
            && core_domain_rs::port::step_agent_kind(agents.clone(), each.clone())
                .map_err(Thrown)?
                == each["ownerRole"]
        {
            each["agentId"].clone()
        } else if let Some(chosen) = each["ownerRole"].as_str().and_then(|kind| bound.get(kind)) {
            Value::from(chosen)
        } else {
            agent_for(&agents, &current_value, &each["ownerRole"], &project_id)?
        };
        let mut out = each.as_object().cloned().unwrap_or_default();
        out.shift_remove("ownerRole");
        let id = placed(out["id"].as_str().unwrap_or_default());
        out.insert("agentId".into(), agent_id);
        out.insert("id".into(), Value::from(id));
        out.insert("pipelineId".into(), Value::from(pipeline_id));
        if added {
            out.insert("position".into(), Value::from(index));
        }
        steps.push(Value::Object(out));
    }
    let theirs = routes_of(&compared.current);
    let mut routes = Vec::new();
    for route in routes_of(merged) {
        let kept = theirs
            .iter()
            .rev()
            .find(|each| {
                each["fromStepId"] == route["fromStepId"] && each["resultKey"] == route["resultKey"]
            })
            .is_some_and(|each| each["target"] == route["target"]);
        let mut out = route.as_object().cloned().unwrap_or_default();
        out.insert("pipelineId".into(), Value::from(pipeline_id));
        out.insert(
            "fromStepId".into(),
            Value::from(placed(route["fromStepId"].as_str().unwrap_or_default())),
        );
        if !kept {
            out.insert(
                "target".into(),
                Value::from(placed(route["target"].as_str().unwrap_or_default())),
            );
        }
        routes.push(Value::Object(out));
    }
    let held: Vec<&Value> = steps.iter().map(|each| &each["id"]).collect();
    let mut step_ids = Map::new();
    for each in steps_of(&compared.next_board) {
        let template_id = each["id"].as_str().unwrap_or_default();
        let id = placed(compared.origin.local(template_id).unwrap_or(template_id));
        if held.contains(&&Value::from(id.as_str())) {
            step_ids.insert(template_id.to_owned(), Value::from(id));
        }
    }
    Ok((steps, routes, step_ids))
}

/// `mergedEntryStep(compared, current, stepIds)`.
fn merged_entry_step(
    compared: &Comparison,
    current: &Value,
    step_ids: &Map<String, Value>,
) -> Value {
    let base = compared.base_board["pipeline"]["entryStepId"]
        .as_str()
        .and_then(|based| compared.origin.local(based))
        .map_or(Value::Null, Value::from);
    let next = compared.next_board["pipeline"]["entryStepId"]
        .as_str()
        .and_then(|wanted| step_ids.get(wanted).cloned())
        .unwrap_or(Value::Null);
    if *current == base && !next.is_null() {
        next
    } else {
        current.clone()
    }
}

/// `releaseNotes(history, origin, template)`.
fn release_notes(
    history: &TemplateHistory,
    origin: &PipelineOrigin,
    template: &TemplateVersion,
) -> String {
    history
        .get(&origin.slug)
        .unwrap_or_default()
        .iter()
        .filter(|version| {
            compare_template_versions(&version.version, &origin.version).is_gt()
                && !compare_template_versions(&version.version, &template.version).is_gt()
        })
        .map(|version| format!("{}: {}", version.version, version.notes))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `noticeProjects(db, pipelineId, isTheRecord)`.
fn notice_projects(store: &Store, pipeline_id: &str, is_the_record: bool) -> Outcome<Vec<Value>> {
    let Some(pipeline) = store.read(|connection| get_pipeline(connection, pipeline_id))? else {
        return Ok(Vec::new());
    };
    let candidates: Vec<Value> = if pipeline["projectId"].is_null() {
        projects_with_work_on_pipeline(store, pipeline_id)?
            .into_iter()
            .filter(|id| !id.is_null())
            .collect()
    } else {
        vec![pipeline["projectId"].clone()]
    };
    let mut projects = Vec::new();
    for project in candidates {
        let moved = store.read(|connection| {
            crate::core::record::record_role::project_moved_to_the_record(
                connection,
                project.as_str().unwrap_or_default(),
            )
        })?;
        if is_the_record || !moved {
            projects.push(project);
        }
    }
    Ok(projects)
}
