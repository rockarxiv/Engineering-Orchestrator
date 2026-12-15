//! `workspace/stackGateWarning.ts` (EO-780, rust/W8.md P1b): a warning, not a refusal, for a
//! `reached` edge whose step a dependency can arrive at before anything has been implemented. The
//! core asks it through `ReachedGateWarning` (`core/roles/dependency_change.rs`), reaching this
//! pack through `Pack::reached_gate_warning` (`eo_core::pack::reached_gate_warning`): the
//! assistant's approval of a work proposal (`assist:approve`, W8 LA-3) is the first to ask.

use std::collections::{HashMap, HashSet, VecDeque};

use eo_core::core::store::{Outcome, Store};
use serde_json::Value;

use super::state::get_git_workspace;

/// `IMPLEMENT_ACTION`: the action whose step writes a dependency's branch.
const IMPLEMENT_ACTION: &str = "implement";

/// `reachedGateWarning(db, item, dependency, stepId)`.
pub fn reached_gate_warning(
    store: &Store,
    item: &Value,
    dependency: &Value,
    step_id: &str,
) -> Outcome<Option<String>> {
    let Some(workspace_id) = item["workspaceId"].as_str() else {
        return Ok(None);
    };
    if dependency["workspaceId"].as_str() != Some(workspace_id)
        || get_git_workspace(store, workspace_id)?.is_none()
    {
        return Ok(None);
    }
    let Some(pipeline_id) = dependency["pipelineId"].as_str() else {
        return Ok(None);
    };
    let (entry, steps, routes) = store.read(|connection| {
        let entry: Option<Option<String>> = connection
            .query_row(
                "SELECT entry_step_id FROM pipelines WHERE id = ?1",
                [pipeline_id],
                |row| row.get(0),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                error => Err(error),
            })?;
        let mut statement = connection.prepare(
            "SELECT id, name, entry_action FROM pipeline_steps WHERE pipeline_id = ?1",
        )?;
        let steps = statement
            .query_map([pipeline_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?),
                ))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        let mut statement = connection.prepare(
            "SELECT from_step_id, target FROM step_routes WHERE pipeline_id = ?1 ORDER BY position ASC",
        )?;
        let routes = statement
            .query_map([pipeline_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((entry.flatten(), steps, routes))
    })?;
    let Some(entry) = entry else {
        return Ok(None);
    };
    if !reachable_without_implementing(&steps, &routes, &entry, step_id) {
        return Ok(None);
    }
    let step = store
        .read(|connection| {
            connection
                .query_row(
                    "SELECT name FROM pipeline_steps WHERE id = ?1",
                    [step_id],
                    |row| row.get::<_, String>(0),
                )
                .map(Some)
                .or_else(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    error => Err(error),
                })
        })?
        .unwrap_or_else(|| step_id.to_owned());
    let key = item["key"].as_str().unwrap_or_default();
    let dependency_key = dependency["key"].as_str().unwrap_or_default();
    Ok(Some(format!(
        "{dependency_key} can reach \"{step}\" without passing a step that implements, so {key} may be released before {dependency_key} has written anything on its branch. {key} would then be cut from {dependency_key}'s branch as it stands, and restacked onto it as it grows. If {key} needs {dependency_key}'s code, wait for a step after its implementation instead."
    )))
}

/// `reachableWithoutImplementing`: `target` along the routes from `entry` without leaving a step
/// that implements; arriving at one counts, its routes are not followed.
fn reachable_without_implementing(
    steps: &HashMap<String, (String, Option<String>)>,
    routes: &[(String, String)],
    entry: &str,
    target: &str,
) -> bool {
    let mut seen: HashSet<&str> = HashSet::from([entry]);
    let mut queue: VecDeque<&str> = VecDeque::from([entry]);
    while let Some(at) = queue.pop_front() {
        if at == target {
            return true;
        }
        if steps
            .get(at)
            .is_some_and(|(_, action)| action.as_deref() == Some(IMPLEMENT_ACTION))
        {
            continue;
        }
        for (from, to) in routes {
            if from != at || !steps.contains_key(to) || seen.contains(to.as_str()) {
                continue;
            }
            seen.insert(to);
            queue.push_back(to);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_implement_step_is_reached_but_not_passed() {
        let steps: HashMap<String, (String, Option<String>)> = [
            ("todo", None),
            ("impl", Some("implement")),
            ("review", Some("review")),
        ]
        .into_iter()
        .map(|(id, action)| (id.to_owned(), (id.to_owned(), action.map(str::to_owned))))
        .collect();
        let routes = vec![
            ("todo".to_owned(), "impl".to_owned()),
            ("impl".to_owned(), "review".to_owned()),
        ];
        assert!(reachable_without_implementing(
            &steps, &routes, "todo", "impl"
        ));
        assert!(reachable_without_implementing(
            &steps, &routes, "todo", "todo"
        ));
        assert!(!reachable_without_implementing(
            &steps, &routes, "todo", "review"
        ));
    }
}
