//! `followApprovedModule(db, moduleId, { isTheRecord })` (`modules/followApproved.ts`, EO-770):
//! every pipeline pinned below a module's newest version moved onto it once that version is
//! approved — each module step and module entry rule behind it, as a new pipeline version — or,
//! where the pipeline would not validate on it, held where it is with a message saying why.
//!
//! Made inside the approval's own transaction, as the TypeScript makes it: the caller has begun
//! one ([`Store::begin`]), so each write here is a savepoint of it and each judgement reads what it
//! has written so far.

use serde_json::{Map, Value, json};

use crate::core::boot::templates::graph::{GraphOptions, replace_pipeline_graph};
use crate::core::boot::templates::judge::{Judged, graph_problems};
use crate::core::repo::module_writes::module_row;
use crate::core::repo::pipelines::{
    list_pipelines, list_routes_for_pipeline, list_steps_for_pipeline,
};
use crate::core::store::messages::{resolve_messages_about, send_message_here};
use crate::core::store::sql::{bound, first};
use crate::core::store::{Outcome, Store, Thrown};

/// `MODULE_UPDATE_HELD_SOURCE`.
pub const MODULE_UPDATE_HELD_SOURCE: &str = "module_update_held";

/// `MODULE_ENTRY_RULE_KIND`.
const MODULE_ENTRY_RULE_KIND: &str = "module";

/// `versionLabel(n)`.
fn version_label(number: f64) -> String {
    format!("v{}", crate::core::roles::number(number))
}

/// `heldByTheRecord(db, pipelineId)`: a pipeline the organisation's record holds, by its
/// project's move or by a published pipelines section.
fn held_by_the_record(store: &Store, pipeline: &Value) -> Outcome<bool> {
    store.read(|connection| {
        if let Some(project) = pipeline["projectId"].as_str()
            && crate::core::record::record_role::project_moved_to_the_record(connection, project)?
        {
            return Ok(true);
        }
        Ok(first(
            connection,
            "SELECT section FROM published_sections WHERE published_sections.section = ?1",
            &[bound("pipelines")],
        )?
        .is_some())
    })
}

/// `newestModuleVersion(db, moduleId)`.
fn newest_module_version(store: &Store, module_id: &str) -> Outcome<Option<f64>> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT number FROM module_versions WHERE module_versions.module_id = ?1 ORDER BY module_versions.number DESC LIMIT 1",
            &[bound(module_id)],
        )?
        .and_then(|row| crate::core::store::sql::js(&row[0]).as_f64()))
    })
}

/// A graph moved onto `to`: its steps, its entry rules, and the versions it moved from.
struct Moved {
    steps: Vec<Value>,
    entry_rules: Vec<Value>,
    from: Vec<f64>,
}

/// `movedGraph(db, pipeline, moduleId, to)`: `None` where nothing in it is behind.
fn moved_graph(
    store: &Store,
    pipeline: &Value,
    module_id: &str,
    to: f64,
) -> Outcome<Option<Moved>> {
    let pipeline_id = pipeline["id"].as_str().unwrap_or_default();
    let mut from: Vec<f64> = Vec::new();
    let mut note = |version: f64| {
        if !from.contains(&version) {
            from.push(version);
        }
    };
    let behind = |version: &Value| version.as_f64().filter(|number| *number < to);
    let steps = store
        .read(|connection| list_steps_for_pipeline(connection, pipeline_id))?
        .into_iter()
        .map(|mut step| {
            if step["type"] == "module"
                && step["entryAction"].as_str() == Some(module_id)
                && let Some(version) = behind(&step["moduleVersion"])
            {
                note(version);
                step["moduleVersion"] = crate::ported::js::number(to);
            }
            step
        })
        .collect();
    let entry_rules = pipeline["entryRules"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|rule| {
            let mut rule = rule.clone();
            if rule["kind"] == MODULE_ENTRY_RULE_KIND
                && rule["module"].as_str() == Some(module_id)
                && let Some(version) = behind(&rule["moduleVersion"])
            {
                note(version);
                rule["moduleVersion"] = crate::ported::js::number(to);
            }
            rule
        })
        .collect();
    if from.is_empty() {
        return Ok(None);
    }
    from.sort_by(f64::total_cmp);
    Ok(Some(Moved {
        steps,
        entry_rules,
        from,
    }))
}

/// `heldBody(pipelineName, moduleName, from, to, problems)`.
fn held_body(pipeline: &str, module: &str, from: &[f64], to: f64, problems: &[String]) -> String {
    let was: Vec<String> = from.iter().map(|each| version_label(*each)).collect();
    let was = was.join(", ");
    let to = version_label(to);
    let mut lines = vec![
        format!(
            "**{pipeline}** stays on {module} {was}. {module} {to} was approved, but moving the pipeline to it would leave a pipeline that does not validate:"
        ),
        String::new(),
    ];
    lines.extend(problems.iter().map(|problem| format!("- {problem}")));
    lines.push(String::new());
    lines.push(format!(
        "Change {pipeline} so it works with {module} {to} and publish it, or change the module and approve it again."
    ));
    lines.join("\n")
}

/// The problems moving `pipeline` onto `moved` has, or the version it filed.
fn move_pipeline(
    store: &Store,
    pipeline: &Value,
    module: &Value,
    moved: &Moved,
    to: f64,
) -> Outcome<Result<(), Vec<String>>> {
    let pipeline_id = pipeline["id"].as_str().unwrap_or_default();
    let routes = store.read(|connection| list_routes_for_pipeline(connection, pipeline_id))?;
    let on_board: Vec<Value> = moved
        .steps
        .iter()
        .filter(|step| !crate::ported::js::truthy(&step["offBoard"]))
        .cloned()
        .collect();
    let problems: Vec<String> = graph_problems(
        store,
        pipeline_id,
        &on_board,
        &routes,
        &pipeline["entryStepId"],
        &Vec::new(),
        &Judged {
            entry_rules: Some(moved.entry_rules.clone()),
            ..Judged::default()
        },
    )?
    .into_iter()
    .filter(|problem| problem["severity"] == "error")
    .map(|problem| crate::core::roles::template(problem.get("message")))
    .collect();
    if !problems.is_empty() {
        return Ok(Err(problems));
    }
    let steps: Vec<Map<String, Value>> = moved
        .steps
        .iter()
        .map(|step| {
            let mut step = step.as_object().cloned().unwrap_or_default();
            step.shift_remove("ownerPersonId");
            step.shift_remove("ownerGroupId");
            step
        })
        .collect();
    let routes: Vec<Map<String, Value>> = routes
        .iter()
        .map(|route| {
            let mut route = route.as_object().cloned().unwrap_or_default();
            route.shift_remove("id");
            route
        })
        .collect();
    let slug = crate::core::roles::template(module.get("slug"));
    let name = crate::core::roles::template(module.get("name"));
    let from: Vec<String> = moved.from.iter().map(|each| version_label(*each)).collect();
    let options = GraphOptions {
        entry_step_id: Some(pipeline["entryStepId"].clone()),
        entry_rules: Some(moved.entry_rules.clone()),
        created_by: Some(format!("module:{slug}@{}", crate::core::roles::number(to))),
        release_notes: Some(format!(
            "{name} {} → {}",
            from.join(", "),
            version_label(to)
        )),
    };
    let writer = std::sync::Arc::clone(store.writer());
    let written = store.write(|connection| {
        replace_pipeline_graph(connection, &writer, pipeline_id, &steps, &routes, &options)
    })?;
    Ok(match written {
        Ok(_) => Ok(()),
        Err(holding) => Err(holding
            .iter()
            .map(|hold| format!("\"{}\" still holds {} item(s).", hold.step_name, hold.count))
            .collect()),
    })
}

/// `followApprovedModule(db, moduleId, { isTheRecord })`: `{ pipelineId, outcome, from, to, … }`
/// for each pipeline it moved or held.
pub fn follow_approved_module(
    store: &Store,
    module_id: &str,
    is_the_record: bool,
) -> Outcome<Vec<Value>> {
    let module = store.read(|connection| module_row(connection, module_id))?;
    let to = newest_module_version(store, module_id)?;
    let (Some(module), Some(to)) = (module, to) else {
        return Ok(Vec::new());
    };
    let mut results = Vec::new();
    for pipeline in store.read(|connection| list_pipelines(connection, None, false))? {
        if !is_the_record && held_by_the_record(store, &pipeline)? {
            continue;
        }
        let Some(moved) = moved_graph(store, &pipeline, module_id, to)? else {
            continue;
        };
        let pipeline_id = pipeline["id"].as_str().unwrap_or_default().to_owned();
        let subject = format!("{pipeline_id}:{module_id}");
        let from: Vec<Value> = moved
            .from
            .iter()
            .map(|each| crate::ported::js::number(*each))
            .collect();
        // A throw on the way is the pipeline held with what was thrown, as the TypeScript's catch.
        let problems = match move_pipeline(store, &pipeline, &module, &moved, to) {
            Ok(Ok(())) => {
                resolve_messages_about(store, MODULE_UPDATE_HELD_SOURCE, &subject, None)?;
                let version = store.read(|connection| {
                    Ok(first(
                        connection,
                        "SELECT number FROM pipeline_versions WHERE pipeline_versions.pipeline_id = ?1 ORDER BY pipeline_versions.number DESC LIMIT 1",
                        &[bound(&pipeline_id)],
                    )?
                    .map_or(Value::Null, |row| crate::core::store::sql::js(&row[0])))
                })?;
                results.push(json!({
                    "pipelineId": pipeline_id,
                    "outcome": "moved",
                    "from": from,
                    "to": crate::ported::js::number(to),
                    "version": version,
                }));
                continue;
            }
            Ok(Err(problems)) => problems,
            Err(Thrown(message)) => vec![message],
        };
        resolve_messages_about(store, MODULE_UPDATE_HELD_SOURCE, &subject, None)?;
        let body = held_body(
            &crate::core::roles::template(pipeline.get("name")),
            &crate::core::roles::template(module.get("name")),
            &moved.from,
            to,
            &problems,
        );
        send_message_here(
            store,
            &json!({
                "projectId": pipeline["projectId"],
                "source": MODULE_UPDATE_HELD_SOURCE,
                "subject": subject,
                "body": body,
            }),
            is_the_record,
            None,
        )?;
        results.push(json!({
            "pipelineId": pipeline_id,
            "outcome": "held",
            "from": from,
            "to": crate::ported::js::number(to),
            "problems": problems,
        }));
    }
    Ok(results)
}
