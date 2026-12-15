//! `repositoryIntelligence:getConfig` and `repositoryIntelligence:setConfig`
//! (`repositoryIntelligenceStatusCommand`, `ipc/handlers.ts`; EO-148, EO-154), answered on the
//! core's actor under `pack-developer`: the switch, and every repository with the notes EO holds
//! about its indexes. EO's own notes only: nothing here asks the implementation anything.

use std::collections::BTreeSet;

use eo_core::core::store::{Outcome, Store};
use eo_core::ported::{check_void, expected, object, ok, refused};
use serde_json::{Value, json};

use super::doors::workspace_path_of;
use super::gate;
use super::rows;
use crate::workspace::state::{active_runs, config_text, get_item, list_git_workspaces};

/// The channels.
pub const CHANNELS: [&str; 2] = [
    "repositoryIntelligence:getConfig",
    "repositoryIntelligence:setConfig",
];

/// `busyItemIds(db)`: the items a run is working in right now (`running` only).
fn busy_item_ids(store: &Store) -> Outcome<BTreeSet<String>> {
    Ok(active_runs(store)?
        .iter()
        .filter(|run| run["status"] == "running")
        .filter_map(|run| run["itemId"].as_str().map(str::to_owned))
        .collect())
}

/// `toView(db, row, busy, worktreeRoot)`.
fn to_view(
    store: &Store,
    row: &Value,
    busy: &BTreeSet<String>,
    worktree_root: Option<&str>,
) -> Outcome<Value> {
    let item_key = match row["itemId"].as_str() {
        Some(id) => get_item(store, id)?.map_or(Value::Null, |item| item["key"].clone()),
        None => Value::Null,
    };
    let mut view = row.as_object().cloned().unwrap_or_default();
    view.insert("itemKey".into(), item_key);
    view.insert(
        "workspacePath".into(),
        workspace_path_of(store, row, worktree_root)?.map_or(Value::Null, Value::String),
    );
    view.insert(
        "inUse".into(),
        Value::Bool(row["itemId"].as_str().is_some_and(|id| busy.contains(id))),
    );
    Ok(Value::Object(view))
}

/// A press's answer for the index `id` (`finish` in `ipc/repositoryIntelligenceCommands.ts`):
/// the row as it now stands, as the status screen shows one, or null where it is gone.
pub(super) fn index_view(store: &Store, id: &str, worktree_root: Option<&str>) -> Outcome<Value> {
    let Some(row) = store.read(|connection| rows::get_by_id(connection, id))? else {
        return Ok(Value::Null);
    };
    let busy = busy_item_ids(store)?;
    to_view(store, &row, &busy, worktree_root)
}

/// `repositoryIntelligenceStatusCommand(db, worktreeRoot)`.
pub fn status(store: &Store, worktree_root: Option<&str>) -> Outcome<Value> {
    let busy = busy_item_ids(store)?;
    let config = gate::read_on(store)?;
    let mut repositories = Vec::new();
    for workspace in list_git_workspaces(store)? {
        let id = workspace["id"].as_str().unwrap_or_default().to_owned();
        let mut indexes = Vec::new();
        for row in store.read(|connection| rows::list(connection, &id))? {
            indexes.push(to_view(store, &row, &busy, worktree_root)?);
        }
        repositories.push(json!({
            "repositoryId": id,
            "repositoryName": config_text(&workspace, "name"),
            "indexes": indexes,
        }));
    }
    let mut answer = config.to_value();
    answer["repositories"] = Value::Array(repositories);
    Ok(answer)
}

/// `RepositoryIntelligenceConfigPatchSchema`: `{ enabled?: boolean, provider?: string (min 1) }`.
fn patch_input(payload: Option<&Value>) -> Result<(Option<bool>, Option<String>), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let enabled = match fields.get("enabled") {
        None => None,
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    };
    let provider = match fields.get("provider") {
        None => None,
        Some(Value::String(text)) if text.is_empty() => {
            issues.push("Too small: expected string to have >=1 characters".to_owned());
            None
        }
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    if issues.is_empty() {
        Ok((enabled, provider))
    } else {
        Err(issues)
    }
}

/// Whether the answer holds to `RepositoryIntelligenceStatusSchema` where a stored value could
/// break it: the switch a boolean and the provider a non-empty string.
fn holds(answer: &Value) -> bool {
    answer["enabled"].is_boolean()
        && answer["provider"]
            .as_str()
            .is_some_and(|text| !text.is_empty())
}

/// `channel`'s answer to `payload` in the `IpcResult` envelope, or `None` for a channel that is
/// not one of these.
pub fn answer(
    store: &Store,
    channel: &str,
    payload: Option<&Value>,
    worktree_root: Option<&str>,
) -> Option<Value> {
    let answered = match channel {
        "repositoryIntelligence:getConfig" => match check_void(payload) {
            Err(issues) => return Some(refused(channel, issues)),
            Ok(()) => status(store, worktree_root),
        },
        "repositoryIntelligence:setConfig" => match patch_input(payload) {
            Err(issues) => return Some(refused(channel, issues)),
            Ok((enabled, provider)) => gate::write(store, enabled, provider.as_deref())
                .and_then(|_| status(store, worktree_root)),
        },
        _ => return None,
    };
    Some(match answered {
        Ok(data) if holds(&data) => ok(data),
        Ok(_) => {
            eprintln!("[eo-core] {channel}: the answer fails its own schema");
            json!({ "ok": false, "error": { "message": "Internal error" } })
        }
        Err(thrown) => {
            eprintln!("[eo-core] {channel} could not be answered: {}", thrown.0);
            json!({ "ok": false, "error": { "message": "Internal error" } })
        }
    })
}
