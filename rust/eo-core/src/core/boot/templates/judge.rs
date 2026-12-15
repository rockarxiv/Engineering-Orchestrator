//! `storedGraphProblems` (`ipc/configCommands.ts`): a graph about to be written, judged by the
//! validator a publish uses, for every project the pipeline serves (EO-532), with the other
//! pipelines of the same update laid alongside it.

use serde_json::{Map, Value, json};

use crate::core::roles::architect::judged_registry;
use crate::core::roles::assist_output::{list_modules, list_steps_for_pipeline};
use crate::core::roles::pipeline_judgements::{
    list_incoming_hand_offs, list_steps_elsewhere, side_effecting_servers_by_step,
    step_agents_for_pipeline,
};
use crate::core::store::sql::{all, bound, js, text};
use crate::core::store::{Outcome, Store, Thrown, guards, refuse};

/// `projectsServedByPipeline(db, pipelineId)`: its own project, those with work on it, or (with
/// neither) the null project and every live one.
pub fn projects_served_by_pipeline(store: &Store, pipeline_id: &str) -> Outcome<Vec<Value>> {
    let adopted_by = store.read(|connection| {
        Ok(
            crate::core::repo::pipelines::get_pipeline(connection, pipeline_id)?
                .map_or(Value::Null, |pipeline| pipeline["projectId"].clone()),
        )
    })?;
    if !adopted_by.is_null() {
        return Ok(vec![adopted_by]);
    }
    let working = projects_with_work_on_pipeline(store, pipeline_id)?;
    if !working.is_empty() {
        return Ok(working);
    }
    let mut served = vec![Value::Null];
    served.extend(store.read(|connection| {
        Ok(all(
            connection,
            "SELECT id FROM projects WHERE projects.archived_at IS NULL ORDER BY projects.created_at ASC",
            &[],
        )?
        .iter()
        .map(|row| js(&row[0]))
        .collect::<Vec<_>>())
    })?);
    Ok(served)
}

/// `projectsWithWorkOnPipeline(db, pipelineId)`.
pub fn projects_with_work_on_pipeline(store: &Store, pipeline_id: &str) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        Ok(all(
            connection,
            "SELECT DISTINCT project_id FROM items WHERE (items.pipeline_id = ?1 AND items.archived_at IS NULL AND items.preview_at IS NULL)",
            &[bound(pipeline_id)],
        )?
        .iter()
        .map(|row| js(&row[0]))
        .collect())
    })
}

/// The other pipelines judged with this one: their steps and routes as they will be written.
pub type Alongside = Vec<(String, Vec<Value>, Vec<Value>)>;

/// `storedGraphProblems(db, pipelineId, steps, routes, entryStepId, alongside)`: the problems,
/// each `{ severity, stateId, message }`.
pub fn stored_graph_problems(
    store: &Store,
    pipeline_id: &str,
    steps: &[Value],
    routes: &[Value],
    entry_step_id: &Value,
    alongside: &Alongside,
) -> Outcome<Vec<Value>> {
    graph_problems(
        store,
        pipeline_id,
        steps,
        routes,
        entry_step_id,
        alongside,
        &Judged::default(),
    )
}

/// What a writer other than a template update judges a graph with (W8 C4a: `pipeline:save`,
/// `pipeline:validate`, and a trial's save): `None` everywhere is `storedGraphProblems`' own.
#[derive(Default)]
pub struct Judged {
    /// The roles' own definitions `validatePipeline` holds agent steps to, where the writer laid
    /// proposals over them (`registryWith`); `None` reads the installation's.
    pub role_actions: Option<Value>,
    /// The project a person is editing in (`judgedFor: { editing: true }`, the active project):
    /// the one whose pipelines a route may hand work to, and, for a pipeline no project adopted,
    /// whose item types its rules are held to and whose workspaces its steps may name. `None`
    /// judges for every project the pipeline serves (`{ serving }`).
    pub editing: Option<Value>,
    /// The entry rules it is written with, pinned (`validationInput`'s `entryRules`); `None`
    /// judges none.
    pub entry_rules: Option<Vec<Value>>,
}

/// A graph judged: `validationInput`'s input as the validator reads it (`outsideReachByStep`
/// reads it too), the validator's problems, and `foreignWorkspaceProblems`.
pub struct Judgement {
    pub input: Value,
    pub problems: Vec<Value>,
    pub foreign: Vec<Value>,
}

/// `validatePipeline(validationInput(...))` and `foreignWorkspaceProblems`, as [`Judged`] says.
pub fn graph_problems(
    store: &Store,
    pipeline_id: &str,
    steps: &[Value],
    routes: &[Value],
    entry_step_id: &Value,
    alongside: &Alongside,
    judged: &Judged,
) -> Outcome<Vec<Value>> {
    let judgement = judge_graph(
        store,
        pipeline_id,
        steps,
        routes,
        entry_step_id,
        alongside,
        judged,
    )?;
    let mut problems = judgement.problems;
    problems.extend(judgement.foreign);
    Ok(problems)
}

/// [`graph_problems`], with the validator's input kept.
pub fn judge_graph(
    store: &Store,
    pipeline_id: &str,
    steps: &[Value],
    routes: &[Value],
    entry_step_id: &Value,
    alongside: &Alongside,
    judged: &Judged,
) -> Outcome<Judgement> {
    // `judgedProjects(db, judgedFor)`.
    let projects = match &judged.editing {
        Some(active) => vec![active.clone()],
        None => projects_served_by_pipeline(store, pipeline_id)?,
    };

    let mut item_count = Map::new();
    let mut archived_count = Map::new();
    for row in
        store.read(|connection| all(connection, "SELECT step_id, archived_at FROM items", &[]))?
    {
        let Some(step) = text(&row[0]) else { continue };
        let held = item_count
            .get(&step)
            .and_then(Value::as_u64)
            .unwrap_or_default();
        item_count.insert(step.clone(), json!(held + 1));
        if !matches!(row[1], rusqlite::types::Value::Null) {
            let held = archived_count
                .get(&step)
                .and_then(Value::as_u64)
                .unwrap_or_default();
            archived_count.insert(step, json!(held + 1));
        }
    }

    let role_actions = match &judged.role_actions {
        Some(role_actions) => Some(json!({ "roleActions": role_actions })),
        None => store.read(|connection| {
            crate::ported::agents_writes::with_proposed_actions(connection, &[]).map_err(refuse)
        })?,
    };
    let Some(role_actions) = role_actions.and_then(|answer| answer.get("roleActions").cloned())
    else {
        return Err(Thrown(
            "the roles' own action definitions are not ones the core can vouch for, so the merged pipeline cannot be judged here"
                .into(),
        ));
    };

    let mut judged_steps = Vec::with_capacity(steps.len());
    for step in steps {
        let mut step = step.as_object().cloned().unwrap_or_default();
        let pinned = store.read(|connection| step_module_version(connection, &step))?;
        step.insert("moduleVersion".into(), pinned);
        judged_steps.push(Value::Object(step));
    }

    let (agents, project_id) = step_agents_for_pipeline(store, pipeline_id)?;
    let module_versions: Vec<Value> = store.read(|connection| {
        all(connection, "SELECT module_id, number, manifest, approved_at FROM module_versions", &[])?
            .iter()
            .map(|row| {
                Ok(json!({
                    "moduleId": js(&row[0]),
                    "number": js(&row[1]),
                    "manifest": crate::core::store::sql::json_column(&row[2], "module_versions.manifest")?,
                    "approvedAt": js(&row[3]),
                }))
            })
            .collect()
    })?;
    let granted: Vec<Value> = store.read(|connection| {
        Ok(all(
            connection,
            "SELECT module_id FROM module_trial_grants WHERE (module_trial_grants.trial_pipeline_id = ?1 AND module_trial_grants.withdrawn_at IS NULL)",
            &[bound(pipeline_id)],
        )?
        .iter()
        .map(|row| js(&row[0]))
        .collect())
    })?;
    let existing: Vec<Value> = list_steps_for_pipeline(store, pipeline_id)?
        .into_iter()
        .filter(|step| step["offBoard"] != Value::Bool(true))
        .map(|step| json!({ "id": step["id"], "name": step["name"] }))
        .collect();

    let mut elsewhere: Vec<Value> = Vec::new();
    for project in &projects {
        for step in list_steps_elsewhere(store, pipeline_id, project)? {
            if !elsewhere.iter().any(|held| held["id"] == step["id"]) {
                elsewhere.push(step);
            }
        }
    }
    let mut incoming = list_incoming_hand_offs(store, pipeline_id)?;
    let others: Vec<&(String, Vec<Value>, Vec<Value>)> = alongside
        .iter()
        .filter(|(id, _, _)| id != pipeline_id)
        .collect();
    if !others.is_empty() {
        elsewhere.retain(|step| {
            !alongside
                .iter()
                .any(|(id, _, _)| step["pipelineId"].as_str() == Some(id))
        });
        for (_, steps, _) in &others {
            elsewhere.extend(steps.iter().cloned());
        }
        let mine: Vec<Value> = list_steps_for_pipeline(store, pipeline_id)?
            .iter()
            .map(|step| step["id"].clone())
            .collect();
        let mut names = Vec::new();
        for (id, _, _) in &others {
            names.push(store.read(|connection| {
                Ok(crate::core::repo::pipelines::get_pipeline(connection, id)?
                    .map_or(Value::Null, |pipeline| pipeline["name"].clone()))
            })?);
        }
        incoming.retain(|hand_off| {
            !others
                .iter()
                .zip(&names)
                .any(|(_, name)| hand_off["pipelineName"] == *name)
        });
        for ((_, _, routes), name) in others.iter().zip(&names) {
            for route in routes {
                if mine.contains(&route["target"]) {
                    incoming.push(json!({ "target": route["target"], "pipelineName": name, "label": route["label"] }));
                }
            }
        }
    }

    let reached = store.read(|connection| {
        crate::ported::pipelines_writes::has_webhook_entry(connection, pipeline_id)
    })?;
    let unattended = store.read(|connection| {
        Ok(
            crate::core::repo::pipelines::get_pipeline(connection, pipeline_id)?
                .map_or(Value::Bool(false), |pipeline| {
                    pipeline["webhookUnattended"].clone()
                }),
        )
    })?;
    let adopted_by = store.read(|connection| {
        Ok(
            crate::core::repo::pipelines::get_pipeline(connection, pipeline_id)?
                .map_or(Value::Null, |pipeline| pipeline["projectId"].clone()),
        )
    })?;
    let typed_for = if adopted_by.is_null() {
        projects.clone()
    } else {
        vec![adopted_by.clone()]
    };
    let mut item_types = Vec::new();
    for project in &typed_for {
        let types = store.read(|connection| {
            crate::ported::knowledge::item_types_for(connection, project.as_str()).map_err(refuse)
        })?;
        for entry in types {
            let key = format!(
                "{}:{}",
                entry["packSlug"].as_str().unwrap_or_default(),
                entry["slug"].as_str().unwrap_or_default()
            );
            item_types.retain(|held: &Value| held[0] != key.as_str());
            item_types.push(json!([key, entry]));
        }
    }

    let mut input = Map::new();
    input.insert("steps".into(), Value::Array(judged_steps.clone()));
    input.insert("routes".into(), Value::Array(routes.to_vec()));
    input.insert("entryStepId".into(), entry_step_id.clone());
    input.insert("archivedCountByStep".into(), Value::Object(archived_count));
    input.insert("registry".into(), judged_registry(&role_actions));
    input.insert("agents".into(), Value::Array(agents));
    input.insert("projectId".into(), project_id);
    input.insert("modules".into(), Value::Array(list_modules(store)?));
    input.insert("moduleVersions".into(), Value::Array(module_versions));
    input.insert("trialGrantedModuleIds".into(), Value::Array(granted));
    input.insert("itemCountByStep".into(), Value::Object(item_count));
    input.insert("existingSteps".into(), Value::Array(existing));
    input.insert("stepsElsewhere".into(), Value::Array(elsewhere));
    input.insert("incomingHandOffs".into(), Value::Array(incoming));
    input.insert("entryReachedByWebhook".into(), Value::Bool(reached));
    input.insert(
        "sideEffectingServersByStep".into(),
        side_effecting_servers_by_step(store, &judged_steps)?,
    );
    input.insert("webhookUnattended".into(), unattended);
    let guards = guards::read_guards(store)?;
    if let Some(timeout) = guards.get("wallClockTimeoutMs") {
        input.insert("runTimeoutMs".into(), timeout.clone());
    }
    if let Some(rules) = &judged.entry_rules {
        input.insert("entryRules".into(), Value::Array(rules.clone()));
    }
    input.insert("itemTypes".into(), json!({ "$map": item_types }));

    let input = Value::Object(input);
    let read: eo_engine::pipeline_validation::ValidatePipelineInput =
        serde_json::from_value(input.clone()).map_err(|error| Thrown(error.to_string()))?;
    let problems: Vec<Value> = eo_engine::pipeline_validation::validate_pipeline(&read)
        .map_err(Thrown)?
        .into_iter()
        .map(|problem| serde_json::to_value(problem).unwrap_or(Value::Null))
        .collect();
    let foreign = foreign_workspace_problems(store, &adopted_by, &projects, steps)?;
    Ok(Judgement {
        input,
        problems,
        foreign,
    })
}

/// `stepModuleVersion(db, step)` for a step being judged.
fn step_module_version(
    connection: &rusqlite::Connection,
    step: &Map<String, Value>,
) -> rusqlite::Result<Value> {
    let kind = step.get("type").and_then(Value::as_str).unwrap_or("agent");
    let Some(Value::String(module)) = step.get("entryAction") else {
        return Ok(Value::Null);
    };
    if kind != "module" {
        return Ok(Value::Null);
    }
    if let Some(pinned) = step.get("moduleVersion").filter(|pinned| !pinned.is_null()) {
        return Ok(pinned.clone());
    }
    let rows = all(
        connection,
        "SELECT number, approved_at FROM module_versions WHERE module_id = ?1 ORDER BY number ASC",
        &[bound(module)],
    )?;
    let chosen = rows
        .iter()
        .rev()
        .find(|row| row[1] != rusqlite::types::Value::Null)
        .or_else(|| rows.last());
    Ok(chosen.map_or(Value::Null, |row| js(&row[0])))
}

/// `foreignWorkspaceProblems(db, pipelineId, steps, judgedFor)`.
fn foreign_workspace_problems(
    store: &Store,
    adopted_by: &Value,
    served: &[Value],
    steps: &[Value],
) -> Outcome<Vec<Value>> {
    let projects: Vec<Value> = if adopted_by.is_null() {
        served.to_vec()
    } else {
        vec![adopted_by.clone()]
    };
    let mut held: Vec<String> = Vec::new();
    for project in projects.iter().filter_map(Value::as_str) {
        held.extend(store.read(|connection| {
            Ok(all(
                connection,
                "SELECT id FROM workspaces WHERE workspaces.project_id = ?1",
                &[bound(project)],
            )?
            .iter()
            .filter_map(|row| text(&row[0]))
            .collect::<Vec<_>>())
        })?);
    }
    let mut problems = Vec::new();
    for step in steps {
        let Some(workspace_id) = step["workspaceId"].as_str() else {
            continue;
        };
        let choice =
            core_schemas_workspaces_rs::port::step_workspace_choice(Value::from(workspace_id))
                .map_err(Thrown)?;
        if choice["pick"] != "workspace" || held.iter().any(|held| held == workspace_id) {
            continue;
        }
        let workspace = store.read(|connection| {
            crate::core::repo::projects::get_workspace(connection, workspace_id)
        })?;
        let name = step["name"].as_str().unwrap_or_default();
        let message = match workspace {
            Some(workspace) => format!(
                "\"{name}\" runs on {}, which belongs to another project — work on this pipeline would happen on a disk nobody looking at it can see. Pick one of this project's workspaces, or add that one to this project first.",
                crate::core::repo::projects::workspace_label(&workspace)
            ),
            None => format!(
                "\"{name}\" names a workspace that no longer exists, so there would be nowhere for its runs to work. Pick one of this project's workspaces, or leave it on the ticket's own."
            ),
        };
        problems.push(json!({ "severity": "error", "stateId": step["id"], "message": message }));
    }
    Ok(problems)
}
