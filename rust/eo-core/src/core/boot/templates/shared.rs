//! `gallery/sharedPipelines.ts`: the pipelines every project shared before EO-766 given to a
//! project of their own — the first project keeps each, and each other project gets its own copy
//! with its work moved onto it — or, where that fails, kept shared and the person told.
//!
//! The core does the split where there is one project to give them to. Copying a pipeline for a
//! second project (`copyPipeline`, its module secrets, its work moved across by transition, the
//! Jira status map) is not the core's yet: where that is needed, nothing is written and the
//! pipelines stay shared until a start that has a backend.

use serde_json::{Value, json};

use super::updates::{SHARED_UNTIL_SPLIT_SETTING, transaction};
use crate::core::repo::pipelines::{
    get_pipeline, get_step, list_pipelines, list_routes_for_pipeline,
};
use crate::core::repo::settings::{clear_setting, set_setting};
use crate::core::store::messages::{resolve_messages_about, send_message_here};
use crate::core::store::sql::{all, bound, js, text};
use crate::core::store::{Outcome, Store};

/// `HAND_OFF_ELSEWHERE_SOURCE`.
const HAND_OFF_ELSEWHERE_SOURCE: &str = "pipeline-split";
/// `SPLIT_FAILED_SOURCE`.
const SPLIT_FAILED_SOURCE: &str = "pipeline-split-failed";
const SPLIT_FAILED_SUBJECT: &str = "split";
/// `SUGGESTIONS_PIPELINE_NAME`.
const SUGGESTIONS_PIPELINE_NAME: &str = "Pipeline changes";
/// `PREVIEW_PROJECT_KEY`.
const PREVIEW_PROJECT_KEY: &str = "gallery.previewProjectId";

/// `SharedPipelineSplit`, as the start logs it.
pub struct Split {
    pub pipeline_id: String,
    pub kept_by: String,
}

/// `ownProjects(db)`: every project but the gallery's preview and those the record manages.
fn own_projects(store: &Store) -> Outcome<Vec<String>> {
    store.read(|connection| {
        let remembered = crate::core::repo::settings::get_setting(
            connection,
            PREVIEW_PROJECT_KEY,
            &Value::Null,
        )?;
        let preview = match remembered.as_str() {
            Some(id) => crate::core::repo::projects::get_project(connection, id)?
                .map(|project| project["id"].clone()),
            None => None,
        };
        Ok(all(
            connection,
            "SELECT id, managed_at FROM projects ORDER BY projects.created_at ASC",
            &[],
        )?
        .iter()
        .filter(|row| matches!(row[1], rusqlite::types::Value::Null))
        .filter(|row| preview.as_ref() != Some(&js(&row[0])))
        .filter_map(|row| text(&row[0]))
        .collect())
    })
}

/// `staysShared(db, pipeline)`.
fn stays_shared(store: &Store, pipeline: &Value) -> Outcome<bool> {
    if pipeline["name"] == SUGGESTIONS_PIPELINE_NAME {
        return Ok(true);
    }
    let id = pipeline["id"].as_str().unwrap_or_default();
    let steps = store.read(|connection| {
        all(
            connection,
            "SELECT off_board FROM pipeline_steps WHERE pipeline_steps.pipeline_id = ?1",
            &[bound(id)],
        )
    })?;
    Ok(!steps.is_empty()
        && steps
            .iter()
            .all(|row| crate::core::store::sql::boolean(&row[0])))
}

fn shared_pipelines(store: &Store) -> Outcome<Vec<Value>> {
    let mut shared = Vec::new();
    for pipeline in store.read(|connection| list_pipelines(connection, None, false))? {
        if pipeline["projectId"].is_null() && !stays_shared(store, &pipeline)? {
            shared.push(pipeline);
        }
    }
    Ok(shared)
}

/// `projectOfStep(db, stepId)`.
fn project_of_step(store: &Store, step_id: &str) -> Outcome<Value> {
    store.read(|connection| {
        let Some(step) = get_step(connection, step_id)? else {
            return Ok(Value::Null);
        };
        Ok(
            get_pipeline(connection, step["pipelineId"].as_str().unwrap_or_default())?
                .map_or(Value::Null, |pipeline| pipeline["projectId"].clone()),
        )
    })
}

/// `handOffElsewhereLine(db, report)` for a route the kept pipeline still has.
fn hand_off_elsewhere_line(
    store: &Store,
    pipeline_id: &str,
    target_step_id: &str,
) -> Outcome<String> {
    store.read(|connection| {
        let pipeline_name = get_pipeline(connection, pipeline_id)?
            .and_then(|pipeline| pipeline["name"].as_str().map(str::to_owned))
            .unwrap_or_else(|| pipeline_id.to_owned());
        let step = get_step(connection, target_step_id)?;
        let target = match &step {
            Some(step) => get_pipeline(connection, step["pipelineId"].as_str().unwrap_or_default())?,
            None => None,
        };
        let theirs = match target.as_ref().and_then(|target| target["projectId"].as_str()) {
            Some(project) => crate::core::repo::projects::get_project(connection, project)?
                .and_then(|project| project["name"].as_str().map(str::to_owned)),
            None => None,
        };
        let step_name = step
            .as_ref()
            .and_then(|step| step["name"].as_str().map(str::to_owned))
            .unwrap_or_else(|| target_step_id.to_owned());
        let target_name = target
            .as_ref()
            .and_then(|target| target["name"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "another pipeline".to_owned());
        let belongs = theirs.map_or_else(String::new, |theirs| format!(", which belongs to {theirs}"));
        Ok(format!(
            "\"{pipeline_name}\" is this project's now, and it still hands work to \"{step_name}\" on \"{target_name}\"{belongs}. That hands this project's work to another project; redraw the route in the pipeline editor if it should not."
        ))
    })
}

/// `splitSharedPipelines(db, options)`.
fn split_shared_pipelines(store: &Store, is_the_record: bool) -> Outcome<Vec<Split>> {
    let owners = own_projects(store)?;
    let Some(keeper) = owners.first().cloned() else {
        return Ok(Vec::new());
    };
    let shared = shared_pipelines(store)?;
    if shared.is_empty() {
        return Ok(Vec::new());
    }
    let mut elsewhere: Vec<(String, String)> = Vec::new();
    let splits = transaction(store, || {
        let mut splits = Vec::new();
        for pipeline in &shared {
            let pipeline_id = pipeline["id"].as_str().unwrap_or_default().to_owned();
            let now = store.now();
            store.write(|connection| {
                connection.execute(
                    "UPDATE pipelines SET project_id = ?2, updated_at = ?3 WHERE pipelines.id = ?1",
                    rusqlite::params![pipeline_id, keeper, now],
                )
            })?;
            let mut targets: Vec<String> = Vec::new();
            for route in
                store.read(|connection| list_routes_for_pipeline(connection, &pipeline_id))?
            {
                let target = route["target"].as_str().unwrap_or_default().to_owned();
                if !targets.contains(&target) {
                    targets.push(target);
                }
            }
            for target in targets {
                let owner = project_of_step(store, &target)?;
                if !owner.is_null() && owner != keeper.as_str() {
                    elsewhere.push((pipeline_id.clone(), target));
                }
            }
            splits.push(Split {
                pipeline_id,
                kept_by: keeper.clone(),
            });
        }
        Ok(splits)
    })?;
    for (pipeline_id, target) in elsewhere {
        let body = hand_off_elsewhere_line(store, &pipeline_id, &target)?;
        send_message_here(
            store,
            &json!({
                "projectId": keeper,
                "source": HAND_OFF_ELSEWHERE_SOURCE,
                "subject": format!("{pipeline_id}:{target}"),
                "body": body,
            }),
            is_the_record,
            None,
        )?;
    }
    Ok(splits)
}

/// `splitSharedPipelinesOrHold(db, options)`.
pub fn split_shared_pipelines_or_hold(store: &Store, is_the_record: bool) -> Outcome<Vec<Split>> {
    let owners = own_projects(store)?;
    let pending = if owners.is_empty() {
        Vec::new()
    } else {
        shared_pipelines(store)?
    };
    // Not the core's yet: a copy for each project after the first. Nothing is written, so a
    // start that has a backend splits them as it always has.
    if owners.len() > 1 && !pending.is_empty() {
        eprintln!(
            "[eo] {} pipeline(s) shared among {} projects are left shared: EO's core does not copy a pipeline for a second project yet",
            pending.len(),
            owners.len()
        );
        return Ok(Vec::new());
    }
    match split_shared_pipelines(store, is_the_record) {
        Ok(splits) => {
            clear_setting(store, SHARED_UNTIL_SPLIT_SETTING)?;
            resolve_messages_about(store, SPLIT_FAILED_SOURCE, SPLIT_FAILED_SUBJECT, None)?;
            Ok(splits)
        }
        Err(error) => {
            eprintln!(
                "[eo] could not give each project its own copy of the pipelines they share; they stay shared, and EO tries again next launch {error}"
            );
            let reported = (|| -> Outcome<()> {
                let ids: Vec<Value> = pending
                    .iter()
                    .map(|pipeline| pipeline["id"].clone())
                    .collect();
                set_setting(store, SHARED_UNTIL_SPLIT_SETTING, &Value::Array(ids))?;
                resolve_messages_about(store, SPLIT_FAILED_SOURCE, SPLIT_FAILED_SUBJECT, None)?;
                let names = pending
                    .iter()
                    .map(|pipeline| {
                        format!("\"{}\"", pipeline["name"].as_str().unwrap_or_default())
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let body = format!(
                    "EO could not give each of your projects its own copy of {names}, which they shared before this version: {error}. \
                     Nothing was changed, and until it can, {} shared among your projects as before, so every board is where it was. \
                     EO tries again each time it starts. If this keeps happening, check that EO can read and write its module secrets folder, which the copies take each step's secrets from.",
                    if pending.len() == 1 {
                        "that pipeline stays"
                    } else {
                        "those pipelines stay"
                    }
                );
                send_message_here(
                    store,
                    &json!({ "projectId": null, "source": SPLIT_FAILED_SOURCE, "subject": SPLIT_FAILED_SUBJECT, "body": body }),
                    is_the_record,
                    None,
                )?;
                Ok(())
            })();
            if let Err(reporting) = reported {
                eprintln!("[eo] could not report the failed pipeline split {reporting}");
            }
            Ok(Vec::new())
        }
    }
}
