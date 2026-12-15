//! `pipeline:moveStepItems` (`moveStepItemsCommand`, `ipc/pipelineCommands.ts`, EO-327) and
//! `roleActions:inspect` (`inspectRoleActionCommand`, `ipc/roleActionCommands.ts`, EO-427), on the
//! core's store (W8 LA-2).
//!
//! Moving a step's work off it before it goes is a person's move like any other: a note above
//! each move, then a transition the engine's one writer makes (invariant 1). Archived work, work
//! an agent is running and work on an older version without the destination are left and counted,
//! so a bulk move that skipped something never reads as an empty step.

use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use crate::core::repo;
use crate::core::store::sql::{all, js};
use crate::core::store::{Outcome, Store, comments, transitions};
use crate::ported::items;

/// `stepClearanceReason(stepName)`.
fn step_clearance_reason(step_name: &str) -> String {
    format!("moved off {step_name} before it is removed")
}

fn name_of(step: &Value) -> String {
    match &step["name"] {
        Value::String(name) => name.clone(),
        other => other.to_string(),
    }
}

/// `moveStepItemsCommand(db, input)`: `{ moved, archived, running, otherVersion, problem }`.
pub fn move_step_items(store: &Store, from_step_id: &str, to_step_id: &str) -> Outcome<Value> {
    let from = store.read(|connection| repo::pipelines::get_step(connection, from_step_id))?;
    let to = store.read(|connection| repo::pipelines::get_step(connection, to_step_id))?;
    let refuse = |problem: String| json!({ "moved": 0, "archived": 0, "running": 0, "otherVersion": 0, "problem": problem });
    let Some(from) = from else {
        return Ok(refuse(format!(
            "No step \"{from_step_id}\" to move work off."
        )));
    };
    let Some(to) = to else {
        return Ok(refuse(format!("No step \"{to_step_id}\" to move work to.")));
    };
    if to["id"] == from["id"] {
        return Ok(refuse(format!(
            "{} cannot be moved to itself.",
            name_of(&from)
        )));
    }
    // `listItemsIncludingArchived(db)`: every item, in the order the join reads them.
    let on_step: Vec<Value> = store.read(|connection| {
        Ok(all(
            connection,
            "SELECT items.id, items.step_id, items.pipeline_id, items.pipeline_version_id, items.archived_at \
             FROM items INNER JOIN item_types ON items.type_id = item_types.id",
            &[],
        )?
        .iter()
        .map(|row| {
            json!({
                "id": js(&row[0]),
                "stepId": js(&row[1]),
                "pipelineId": js(&row[2]),
                "pipelineVersionId": js(&row[3]),
                "archivedAt": js(&row[4]),
            })
        })
        .filter(|item| item["stepId"] == from["id"])
        .collect())
    })?;
    let archived = on_step
        .iter()
        .filter(|item| !item["archivedAt"].is_null())
        .count();
    let active: Vec<Value> = crate::core::store::runs::list_active_runs(store)?
        .as_array()
        .into_iter()
        .flatten()
        .map(|run| run["itemId"].clone())
        .collect();
    let live: Vec<&Value> = on_step
        .iter()
        .filter(|item| item["archivedAt"].is_null() && !active.contains(&item["id"]))
        .collect();
    let running = on_step
        .iter()
        .filter(|item| item["archivedAt"].is_null() && active.contains(&item["id"]))
        .count();
    // `versionHasStep(db, item, to.id)`: an item finishing on an older version moves only to a
    // step that version has.
    let mut movable = Vec::new();
    for item in &live {
        let bound =
            store.read(|connection| repo::versions::bound_graph_for_item(connection, item))?;
        let has = bound.is_none_or(|bound| {
            bound["steps"]
                .as_array()
                .is_some_and(|steps| steps.iter().any(|step| step["id"] == to["id"]))
        });
        if has {
            movable.push(*item);
        }
    }
    let other_version = live.len() - movable.len();
    let (from_name, to_name) = (name_of(&from), name_of(&to));
    for item in &movable {
        comments::post_comment(
            store,
            &json!({
                "itemId": item["id"],
                "author": { "type": "engine" },
                "kind": "note",
                "body": format!(
                    "Moved from **{from_name}** to **{to_name}**: {from_name} is being removed from the pipeline, and work on a step cannot be left standing on one that no longer exists."
                ),
            }),
        )?;
        transitions::transition_item(
            store,
            &json!({
                "itemId": item["id"],
                "toStepId": to["id"],
                "toPipelineId": to["pipelineId"],
                "actor": "human",
                "reason": step_clearance_reason(&from_name),
            }),
        )?;
    }
    Ok(json!({
        "moved": movable.len(),
        "archived": archived,
        "running": running,
        "otherVersion": other_version,
        "problem": null,
    }))
}

/// `actionRouteUses(db, role, action)` (EO-427): the steps that dispatch `role`'s `action`, each
/// with the result keys it routes — a live step said again for an older version only where that
/// version routes it differently.
pub fn action_route_uses(store: &Store, role: &str, action: &str) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        let refuse = crate::core::store::refuse;
        let mut kinds: Vec<(String, String)> = Vec::new();
        for mut row in items::all(connection, "SELECT id, role FROM agents", &[]).map_err(refuse)? {
            kinds.push((
                items::text(items::take(&mut row, 0), "agents.id").map_err(refuse)?,
                items::text(items::take(&mut row, 1), "agents.role").map_err(refuse)?,
            ));
        }
        let kind_of = |kind: &str, agent: Option<&str>| -> Option<&str> {
            if kind != "agent" {
                return None;
            }
            let agent = agent?;
            kinds.iter().find(|(id, _)| id == agent).map(|(_, role)| role.as_str())
        };
        let mut uses: Vec<Value> = Vec::new();
        for pipeline in repo::pipelines::list_pipelines(connection, None, false)? {
            let pipeline_id = pipeline["id"].as_str().unwrap_or_default().to_owned();
            let pipeline_name = pipeline["name"].clone();
            let routes = repo::pipelines::list_routes_for_pipeline(connection, &pipeline_id)?;
            let routed = |routes: &[(Value, Value)], step_id: &Value| -> Vec<Value> {
                let mut keys: Vec<Value> = Vec::new();
                for (from, key) in routes {
                    if from == step_id && !keys.contains(key) {
                        keys.push(key.clone());
                    }
                }
                keys
            };
            let live_routes: Vec<(Value, Value)> = routes
                .iter()
                .map(|route| (route["fromStepId"].clone(), route["resultKey"].clone()))
                .collect();
            for step in repo::pipelines::list_steps_for_pipeline(connection, &pipeline_id)? {
                if kind_of(step["type"].as_str().unwrap_or_default(), step["agentId"].as_str())
                    != Some(role)
                    || step["entryAction"].as_str() != Some(action)
                {
                    continue;
                }
                uses.push(json!({
                    "pipelineId": step["pipelineId"],
                    "pipelineName": pipeline_name,
                    "stepId": step["id"],
                    "stepName": step["name"],
                    "routedKeys": routed(&live_routes, &step["id"]),
                }));
            }
            for (number, steps, count) in
                crate::ported::knowledge::older_versions_in_use(connection, &pipeline_id)
                    .map_err(refuse)?
            {
                let version_routes: Vec<(Value, Value)> = all(
                    connection,
                    "SELECT routes FROM pipeline_versions WHERE pipeline_versions.pipeline_id = ?1 AND pipeline_versions.number = ?2",
                    &[Sql::Text(pipeline_id.clone()), crate::core::store::sql::bind(&number)],
                )?
                .first()
                .map(|row| crate::core::store::sql::json_column(&row[0], "pipeline_versions.routes"))
                .transpose()?
                .and_then(|routes| routes.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .map(|route| (route["fromStepId"].clone(), route["resultKey"].clone()))
                .collect();
                for step in &steps {
                    if kind_of(&step.kind, step.agent_id.as_deref()) != Some(role)
                        || step.entry_action.as_deref() != Some(action)
                    {
                        continue;
                    }
                    let id = json!(step.id);
                    let keys = routed(&version_routes, &id);
                    let same_as_live = uses.iter().any(|used| {
                        used["stepId"] == id
                            && used.get("finishing").is_none()
                            && used["routedKeys"].as_array().is_some_and(|live| {
                                live.len() == keys.len() && keys.iter().all(|key| live.contains(key))
                            })
                    });
                    if same_as_live {
                        continue;
                    }
                    uses.push(json!({
                        "pipelineId": step.pipeline_id,
                        "pipelineName": pipeline_name,
                        "stepId": step.id,
                        "stepName": step.name,
                        "routedKeys": keys,
                        "finishing": { "version": number, "items": count },
                    }));
                }
            }
        }
        Ok(uses)
    })
}

/// `inspectRoleActionCommand(db, activeProjectId(db), payload)`: the schema a provider is handed
/// for `role`'s `action` and the steps a change to it would reach; `None` where the core cannot
/// vouch for the schema and the backend answers.
pub fn inspect_role_action(store: &Store, role: &str, action: &str) -> Outcome<Option<Value>> {
    let project = super::super::commands::active_project_id(store)?;
    let schema = store.read(|connection| {
        crate::core::output_schemas::output_schema_for_role(
            connection,
            project.as_str(),
            action,
            role,
        )
        .map_err(crate::core::store::refuse)
    })?;
    let Some(schema) = schema else {
        return Ok(None);
    };
    Ok(Some(json!({
        "providerSchema": schema,
        "uses": action_route_uses(store, role, action)?,
    })))
}
