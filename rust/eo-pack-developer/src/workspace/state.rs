//! What the checkouts read and write about items and workspaces, through the core's store: the
//! `git` and `jira` extensions as `@eo/core` reads them (`gitStateOf`, `jiraStateOf`), the git
//! extension written as `updateItem(db, id, { git })` writes it, a Jira outbox row as
//! `enqueueOutbox` queues it, and the git workspaces as `workspacesRepo.ts` lists them.

use eo_core::core::repo::projects::{get_workspace, project_workspace_list};
use eo_core::core::repo::{StoreUnported, Unwired};
use eo_core::core::store::{Outcome, Store, Thrown};
use eo_core::core::unported::Deps;
use serde_json::{Map, Value, json};

use super::GIT_WORKTREE_KIND;

/// The fields of `GitItemStateSchema`, in its order, with their defaults.
const GIT_FIELDS: [(&str, Value); 10] = [
    ("branch", Value::Null),
    ("pullRequest", Value::Null),
    ("baseBranch", Value::Null),
    ("namedBranch", Value::Bool(false)),
    ("attachedAt", Value::Null),
    ("reference", Value::Null),
    ("reviewers", Value::Null),
    ("stackedOn", Value::Null),
    ("restacked", Value::Bool(false)),
    ("pushedHead", Value::Null),
];

/// `NO_GIT_STATE`.
fn no_git_state() -> Map<String, Value> {
    GIT_FIELDS
        .iter()
        .map(|(key, default)| ((*key).to_owned(), default.clone()))
        .collect()
}

/// `readGitState(data)`: the extension as `GitItemStateSchema` parses it, its defaults filled, or
/// `NO_GIT_STATE` where any field is out of shape.
pub fn read_git_state(data: Option<&Value>) -> Map<String, Value> {
    let Some(Value::Object(fields)) = data else {
        return no_git_state();
    };
    let mut state = Map::new();
    for (key, default) in &GIT_FIELDS {
        let given = fields.get(*key);
        let value = match (*key, given) {
            (_, None) => default.clone(),
            ("namedBranch" | "restacked", Some(Value::Bool(flag))) => Value::Bool(*flag),
            ("namedBranch" | "restacked", Some(_)) => return no_git_state(),
            (_, Some(Value::Null)) => Value::Null,
            ("branch" | "pullRequest" | "baseBranch" | "attachedAt" | "reference", Some(text)) => {
                if !text.is_string() {
                    return no_git_state();
                }
                text.clone()
            }
            ("reviewers", Some(Value::Array(names))) if names.iter().all(Value::is_string) => {
                Value::Array(names.clone())
            }
            ("stackedOn", Some(Value::Object(stack))) => {
                match (stack.get("itemId"), stack.get("commit")) {
                    (Some(item @ Value::String(_)), Some(commit @ Value::String(_))) => {
                        json!({ "itemId": item, "commit": commit })
                    }
                    _ => return no_git_state(),
                }
            }
            ("pushedHead", Some(Value::Object(head))) => {
                match (head.get("commit"), head.get("pushUrl")) {
                    (
                        Some(commit @ Value::String(_)),
                        Some(url @ (Value::String(_) | Value::Null)),
                    ) => {
                        json!({ "commit": commit, "pushUrl": url })
                    }
                    _ => return no_git_state(),
                }
            }
            _ => return no_git_state(),
        };
        state.insert((*key).to_owned(), value);
    }
    state
}

/// `gitStateOf(item)`.
pub fn git_state_of(item: &Value) -> Map<String, Value> {
    read_git_state(
        item.get("extensions")
            .and_then(|extensions| extensions.get("git")),
    )
}

/// A text field of the git state, where it is one.
pub fn git_text(state: &Map<String, Value>, key: &str) -> Option<String> {
    state.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// `jiraStateOf(item)`'s key and sync, as `JiraItemStateSchema` parses the extension.
pub fn jira_state_of(item: &Value) -> (Option<String>, bool) {
    let data = item
        .get("extensions")
        .and_then(|extensions| extensions.get("jira"));
    let Some(Value::Object(fields)) = data else {
        return (None, true);
    };
    let nullable =
        |key: &str| matches!(fields.get(key), None | Some(Value::Null | Value::String(_)));
    let flag = |key: &str| matches!(fields.get(key), None | Some(Value::Bool(_)));
    if !(nullable("key") && nullable("id") && flag("sync") && flag("pullPending")) {
        return (None, true);
    }
    (
        fields.get("key").and_then(Value::as_str).map(str::to_owned),
        fields.get("sync").and_then(Value::as_bool).unwrap_or(true),
    )
}

/// `updateItem(db, id, { git: patch })`: `updated_at` stamped, and the git extension read,
/// patched and written back in one transaction, its row removed where nothing is left to say.
pub fn update_git(store: &Store, item_id: &str, patch: &[(&str, Value)]) -> Outcome<()> {
    let now = store.now();
    store.write(|connection| {
        connection.execute(
            "UPDATE items SET updated_at = ?1 WHERE items.id = ?2",
            rusqlite::params![now, item_id],
        )?;
        let stored: Option<String> = connection
            .query_row(
                "SELECT data FROM item_extensions WHERE (item_extensions.item_id = ?1 AND item_extensions.extension = 'git')",
                [item_id],
                |row| row.get(0),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })?;
        let parsed = stored.and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let mut next = read_git_state(parsed.as_ref());
        for (key, value) in patch {
            next.insert((*key).to_owned(), value.clone());
        }
        let default = GIT_FIELDS
            .iter()
            .all(|(key, default)| next.get(*key).is_none_or(|value| value == default));
        if default {
            connection.execute(
                "DELETE FROM item_extensions WHERE (item_extensions.item_id = ?1 AND item_extensions.extension = 'git')",
                [item_id],
            )?;
        } else {
            connection.execute(
                "INSERT INTO item_extensions (item_id, extension, data, updated_at) VALUES (?1, 'git', ?2, ?3) \
                 ON CONFLICT (item_id, extension) DO UPDATE SET data = ?2, updated_at = ?3",
                rusqlite::params![item_id, Value::Object(next).to_string(), now],
            )?;
        }
        Ok(())
    })
}

/// `enqueueOutbox(db, { itemId, workspaceId, channel: "jira", kind, payload })`.
pub fn enqueue_jira(
    store: &Store,
    item_id: &str,
    workspace_id: &str,
    kind: &str,
    payload: &Value,
) -> Outcome<()> {
    let now = store.now();
    let id = store.new_id();
    store.write(|connection| {
        connection.execute(
            "INSERT INTO outbox (id, item_id, workspace_id, channel, kind, payload, attempts, next_attempt_at, last_error, created_at) \
             VALUES (?1, ?2, ?3, 'jira', ?4, ?5, 0, ?6, NULL, ?6)",
            rusqlite::params![id, item_id, workspace_id, kind, payload.to_string(), now],
        )?;
        Ok(())
    })
}

/// `getItem(db, id)`.
pub fn get_item(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| eo_core::core::store::items::get_item(connection, id))
}

/// `getItemByKey(db, key)`.
pub fn get_item_by_key(store: &Store, key: &str) -> Outcome<Option<Value>> {
    store.read(|connection| eo_core::core::repo::items::get_item_by_key(connection, key))
}

/// `stepForItem(db, item)`.
pub fn step_for_item(store: &Store, item: &Value) -> Outcome<Option<Value>> {
    store.read(|connection| eo_core::core::repo::versions::step_for_item(connection, item))
}

/// `asGitWorkspace(workspace)`.
fn as_git(workspace: Option<Value>) -> Option<Value> {
    workspace.filter(|workspace| workspace["kind"] == GIT_WORKTREE_KIND)
}

/// `getGitWorkspace(db, id)`.
pub fn get_git_workspace(store: &Store, id: &str) -> Outcome<Option<Value>> {
    Ok(as_git(
        store.read(|connection| get_workspace(connection, id))?,
    ))
}

/// `listGitWorkspaces(db)`: by `created_at`, as `listWorkspaces` orders them.
pub fn list_git_workspaces(store: &Store) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        let mut statement =
            connection.prepare("SELECT id FROM workspaces ORDER BY workspaces.created_at ASC")?;
        let ids = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        let mut listed = Vec::new();
        for id in ids {
            if let Some(workspace) = as_git(get_workspace(connection, &id)?) {
                listed.push(workspace);
            }
        }
        Ok(listed)
    })
}

/// The git workspaces of a project, by position (`projectWorkspaceList` narrowed).
pub fn project_git_workspaces(store: &Store, project_id: &str) -> Outcome<Vec<Value>> {
    Ok(store
        .read(|connection| project_workspace_list(connection, project_id))?
        .into_iter()
        .filter(|workspace| workspace["kind"] == GIT_WORKTREE_KIND)
        .collect())
}

/// A workspace's configuration's text field.
pub fn config_text(workspace: &Value, key: &str) -> String {
    workspace["config"][key]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// What the core's workspace resolution reads, from the store.
pub fn with_deps<T>(store: &Store, work: impl FnOnce(Deps<'_>) -> Outcome<T>) -> Outcome<T> {
    let unported = StoreUnported::new(store, &Unwired);
    work(Deps::new(store, &unported))
}

/// `workspaceFor(db, item)`.
pub fn workspace_for(store: &Store, item: &Value) -> Outcome<Option<Value>> {
    with_deps(store, |deps| {
        eo_core::core::supervisor::workspace_resolution::workspace_for(deps, item)
    })
}

/// `stepPickedWorkspace(db, item)`.
pub fn step_picked_workspace(store: &Store, item: &Value) -> Outcome<Option<Value>> {
    with_deps(store, |deps| {
        eo_core::core::supervisor::workspace_resolution::step_picked_workspace(deps, item)
    })
}

/// `resolveItemWorkspace(db, item).mode`.
pub fn resolved_mode(store: &Store, item: &Value) -> Outcome<String> {
    let resolved = with_deps(store, |deps| {
        eo_core::core::supervisor::workspace_resolution::resolve_item_workspace(deps, item)
    })?;
    Ok(resolved["mode"].as_str().unwrap_or_default().to_owned())
}

/// `listActiveRuns(db)`.
pub fn active_runs(store: &Store) -> Outcome<Vec<Value>> {
    Ok(eo_core::core::store::runs::list_active_runs(store)?
        .as_array()
        .cloned()
        .unwrap_or_default())
}

/// `listItemsIncludingArchived(db)`.
pub fn items_including_archived(store: &Store) -> Outcome<Vec<Value>> {
    let listed = with_deps(store, |deps| {
        deps.ask("listItemsIncludingArchived", Vec::new())
    })?;
    Ok(listed.as_array().cloned().unwrap_or_default())
}

/// `postComment(db, { itemId, author: { type: "engine" }, kind: "note", body })`.
pub fn post_note(store: &Store, item_id: &str, body: &str) -> Outcome<()> {
    eo_core::core::store::comments::post_comment(
        store,
        &json!({ "itemId": item_id, "author": { "type": "engine" }, "kind": "note", "body": body }),
    )?;
    Ok(())
}

/// A throw in the TypeScript's words.
pub fn thrown(message: impl Into<String>) -> Thrown {
    Thrown(message.into())
}
