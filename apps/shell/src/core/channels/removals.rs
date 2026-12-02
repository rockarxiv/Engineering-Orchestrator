//! `items:delete` and `projects:delete` (`ipc/deleteItemCommand.ts`'s `deleteItemCommand`, KAN-30,
//! and `ipc/deleteProjectCommand.ts`'s `deleteProjectCommand`, EO-346): an item and everything
//! written about it removed, or a project and every item on it, each item the way one goes
//! (`removeItemsAndTheirWork`).
//!
//! Invariant 3: this is the one place `run_events` loses rows. Removing the item entirely is a
//! person asking for it to be gone, not a rewrite of what happened while it existed; nothing else
//! may delete one, and archiving deletes none.
//!
//! What only the developer pack and Jira can do — the checkouts a doomed item holds, removing
//! one, the reference checkouts it was lent (EO-632), deleting a mirrored issue — is asked of the
//! backend over the link's `call pack.items.*` (`ItemWorkDoors`, `shell/coreLoop.ts`), as W5's
//! seam stays until W8. The rows, the files and the runs are the core's.

use std::rc::Rc;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use super::commands::{
    ACTIVE_PROJECT_KEY, active_project_id, field, items_on, list_projects, text, unfinished_count,
};
use super::live::LiveSupervisor;
use crate::core::repo;
use crate::core::store::sql::{all, bind, bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, items};
use crate::core::supervisor::seams::{LocalFuture, Pack};

/// `items:delete`'s payload.
pub struct DeleteItem {
    pub item_id: String,
    pub cancel_active_run: bool,
    pub delete_in_jira: bool,
    pub discard_uncommitted: bool,
}

/// What a delete needs, held for as long as its answer is awaited.
#[derive(Clone)]
pub struct Removal {
    pub store: Rc<Store>,
    pub supervisor: Rc<dyn LiveSupervisor>,
    pub pack: Rc<dyn Pack>,
}

impl Removal {
    /// `call pack.items.<method>(args)`, its throw the handler's.
    async fn ask(&self, method: &str, args: Value) -> Outcome<Value> {
        self.pack
            .call("items", method, args, None)
            .await
            .map_err(Thrown)
    }
}

/// A checkout a doomed item holds (`HeldWorktree`): `{ key, path, config, uncommittedChanges }`,
/// as the pack answered it and as it is handed back to be removed.
fn changes(held: &Value) -> f64 {
    field(held, "uncommittedChanges").as_f64().unwrap_or(0.0)
}

fn in_list(ids: &[String]) -> (String, Vec<Sql>) {
    let marks = (1..=ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    (marks, ids.iter().map(|id| bound(id)).collect())
}

/// `itemWithDescendants(db, id)`: the item, then each child's tree in the order the database
/// answers them.
fn item_with_descendants(connection: &Connection, id: &str) -> rusqlite::Result<Vec<String>> {
    let children = all(
        connection,
        "SELECT \"id\" FROM \"items\" WHERE \"items\".\"parent_id\" = ?1",
        &[bound(id)],
    )?;
    let mut ids = vec![id.to_owned()];
    for child in children {
        ids.extend(item_with_descendants(connection, &text(&js(&child[0])))?);
    }
    Ok(ids)
}

fn ids_of(connection: &Connection, query: &str, ids: &[String]) -> rusqlite::Result<Vec<String>> {
    let (marks, params) = in_list(ids);
    Ok(all(connection, &query.replace("{ids}", &marks), &params)?
        .iter()
        .map(|row| text(&js(&row[0])))
        .collect())
}

fn delete_where(connection: &Connection, statement: &str, ids: &[String]) -> rusqlite::Result<()> {
    let (marks, params) = in_list(ids);
    connection.execute(
        &statement.replace("{ids}", &marks),
        rusqlite::params_from_iter(params),
    )?;
    Ok(())
}

/// `deleteItem(db, id)` (KAN-30): the item, its stories, and everything written about them — the
/// one statement that deletes `run_events` (invariant 3's exception). Inside the caller's
/// transaction.
/// `replica` and `now` are read before the transaction: the store's replica question reads the
/// database itself, on the connection this runs on.
fn delete_item_rows(
    connection: &Connection,
    replica: bool,
    now: i64,
    id: &str,
) -> rusqlite::Result<Vec<String>> {
    let ids = item_with_descendants(connection, id)?;
    let run_ids = ids_of(
        connection,
        "SELECT \"id\" FROM \"runs\" WHERE \"runs\".\"item_id\" IN ({ids})",
        &ids,
    )?;
    let comment_ids = ids_of(
        connection,
        "SELECT \"id\" FROM \"comments\" WHERE \"comments\".\"item_id\" IN ({ids})",
        &ids,
    )?;
    delete_where(
        connection,
        "DELETE FROM attachments WHERE item_id IN ({ids})",
        &ids,
    )?;
    delete_where(
        connection,
        "DELETE FROM attachment_removals WHERE item_id IN ({ids})",
        &ids,
    )?;
    if !comment_ids.is_empty() {
        delete_where(
            connection,
            "DELETE FROM comment_mentions WHERE comment_id IN ({ids})",
            &comment_ids,
        )?;
        delete_where(
            connection,
            "DELETE FROM comments WHERE item_id IN ({ids})",
            &ids,
        )?;
    }
    if !run_ids.is_empty() {
        delete_where(
            connection,
            "DELETE FROM run_events WHERE run_id IN ({ids})",
            &run_ids,
        )?;
        // A comment one of these runs left on an item that stays (EO-433): it keeps the comment
        // and loses its pointer to a transcript about to stop existing.
        let (runs, mut params) = in_list(&run_ids);
        let kept = (run_ids.len() + 1..=run_ids.len() + ids.len())
            .map(|index| format!("?{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        params.extend(ids.iter().map(|id| bound(id)));
        connection.execute(
            &format!("UPDATE comments SET run_id = NULL WHERE run_id IN ({runs}) AND item_id NOT IN ({kept})"),
            rusqlite::params_from_iter(params),
        )?;
    }
    delete_where(
        connection,
        "DELETE FROM transitions WHERE item_id IN ({ids})",
        &ids,
    )?;
    delete_where(
        connection,
        "DELETE FROM side_calls WHERE item_id IN ({ids})",
        &ids,
    )?;
    if !run_ids.is_empty() {
        delete_where(
            connection,
            "DELETE FROM side_calls WHERE run_id IN ({ids})",
            &run_ids,
        )?;
    }
    delete_where(
        connection,
        "DELETE FROM runs WHERE item_id IN ({ids})",
        &ids,
    )?;
    delete_where(
        connection,
        "DELETE FROM outbox WHERE item_id IN ({ids})",
        &ids,
    )?;
    delete_where(
        connection,
        "DELETE FROM item_deps WHERE item_id IN ({ids})",
        &ids,
    )?;
    delete_where(
        connection,
        "DELETE FROM item_deps WHERE depends_on_id IN ({ids})",
        &ids,
    )?;
    // A `from-discussion` job one of these conversations made (EO-304), its occurrences by cascade.
    delete_where(
        connection,
        "DELETE FROM jobs WHERE json_extract(\"trigger\", '$.kind') = 'from-discussion' AND json_extract(\"trigger\", '$.conversationId') IN ({ids})",
        &ids,
    )?;
    // `dropWebhookWaiversWithoutEntry(tx)` (EO-405).
    let published = first(
        connection,
        "SELECT section FROM published_sections WHERE published_sections.section = 'pipelines'",
        &[],
    )?
    .is_some();
    if !(replica && published) {
        connection.execute(
            "UPDATE pipelines SET webhook_unattended = 0, updated_at = ?1 WHERE pipelines.webhook_unattended = 1 AND NOT EXISTS (\
               SELECT 1 FROM jobs WHERE jobs.pipeline_id = pipelines.id AND jobs.deleted_at IS NULL \
               AND json_extract(jobs.\"trigger\", '$.kind') = 'webhook')",
            [now],
        )?;
    }
    delete_where(connection, "DELETE FROM items WHERE id IN ({ids})", &ids)?;
    Ok(ids)
}

/// `deleteProject(db, id)`: its own agents archived and detached (EO-476), then the row; the
/// schema takes what hangs off it.
fn delete_project_row(store: &Store, project_id: &str) -> Outcome<()> {
    let at = store.now();
    store.write(|connection| {
        connection.execute(
            "UPDATE agents SET archived_at = coalesce(agents.archived_at, ?1), project_id = NULL, updated_at = ?1, revision = agents.revision + 1 \
             WHERE agents.project_id = ?2",
            rusqlite::params![at, project_id],
        )?;
        connection.execute("DELETE FROM projects WHERE id = ?1", [project_id])?;
        Ok(())
    })
}

/// What a removal is handed.
struct Work {
    root_ids: Vec<String>,
    doomed: Vec<Value>,
    active_runs: Vec<Value>,
    held: Vec<Value>,
    discard_uncommitted: bool,
}

/// `listAttachmentsForItem(db, id)`: every file on the item, its comments' included, oldest
/// first, as `{ managed, path }`.
fn attachments_of(store: &Store, item_id: &Value) -> Outcome<Vec<(bool, String)>> {
    let rows = store.read(|connection| {
        all(
            connection,
            "SELECT managed, storage_path FROM attachments WHERE attachments.item_id = ?1 ORDER BY attachments.created_at, attachments.id",
            &[bind(item_id)],
        )
    })?;
    Ok(rows
        .iter()
        .map(|row| (js(&row[0]) == json!(1), text(&js(&row[1]))))
        .collect())
}

/// `removeItemsAndTheirWork(db, engine, attachmentStorage, work, afterRows?)`: the runs stopped,
/// the worktrees released (each one that would not go named, issue #131), the reference
/// checkouts let go, the rows deleted in one transaction with `after_rows`, then the files.
async fn remove_items_and_their_work(
    removal: &Removal,
    work: &Work,
    after_rows: &dyn Fn(&Store) -> Outcome<()>,
) -> Outcome<(Vec<String>, Vec<Value>)> {
    for run in &work.active_runs {
        removal
            .supervisor
            .cancel_run(&text(field(run, "id")), Some("superseded"));
    }
    let mut leftover = Vec::new();
    for entry in &work.held {
        let released = removal
            .ask(
                "removeWorktree",
                json!({ "entry": entry, "force": work.discard_uncommitted }),
            )
            .await?;
        if field(&released, "removed") != &json!(true) {
            leftover.push(json!({
                "itemKey": field(entry, "key"),
                "path": field(entry, "path"),
                "problem": field(&released, "reason"),
            }));
        }
    }
    for entry in &work.doomed {
        removal
            .ask(
                "releaseReferenceCheckouts",
                json!({ "item": { "id": field(entry, "id"), "key": field(entry, "key") } }),
            )
            .await?;
    }
    let mut files = Vec::new();
    for entry in &work.doomed {
        files.extend(attachments_of(&removal.store, field(entry, "id"))?);
    }
    // One transaction for every root and whatever the caller adds, so a project is never left
    // half-emptied by a delete that failed partway.
    let store = &removal.store;
    let (replica, now) = (store.is_replica(None), store.now());
    store.begin()?;
    let written = store
        .write(|connection| {
            let mut gone = Vec::new();
            for root in &work.root_ids {
                gone.extend(delete_item_rows(connection, replica, now, root)?);
            }
            Ok(gone)
        })
        .and_then(|gone| after_rows(store).map(|()| gone));
    store.end(written.is_ok())?;
    let deleted = written?;
    for (managed, path) in files {
        if !managed {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(Thrown(format!("{path}: {error}"))),
        }
    }
    Ok((deleted, leftover))
}

/// `listRunsForItem(db, id)`'s running and queued ones, for each item in turn.
fn active_runs_of(store: &Store, item_ids: &[String]) -> Outcome<Vec<Value>> {
    let mut found = Vec::new();
    for id in item_ids {
        let runs = store.read(|connection| repo::runs::list_runs_for_item(connection, id, None))?;
        found.extend(
            runs.into_iter()
                .filter(|run| matches!(field(run, "status").as_str(), Some("running" | "queued"))),
        );
    }
    Ok(found)
}

/// What the pack is handed of a doomed item to find its checkout: its key and workspace.
fn doomed_for_pack(doomed: &[Value]) -> Value {
    Value::Array(
        doomed
            .iter()
            .map(|item| json!({ "key": field(item, "key"), "workspaceId": field(item, "workspaceId") }))
            .collect(),
    )
}

async fn held_worktrees(removal: &Removal, doomed: &[Value]) -> Outcome<Vec<Value>> {
    let held = removal
        .ask(
            "heldWorktrees",
            json!({ "doomed": doomed_for_pack(doomed) }),
        )
        .await?;
    Ok(held.as_array().cloned().unwrap_or_default())
}

// ── items:delete ────────────────────────────────────────────────────

fn refused(problem: String, active_run: bool, uncommitted: bool) -> Value {
    json!({
        "deleted": false,
        "deletedCount": 0,
        "blockedByActiveRun": active_run,
        "blockedByUncommittedWork": uncommitted,
        "problem": problem,
        "jira": null,
        "leftoverWorktrees": [],
    })
}

/// `deleteJiraIssues(doors, doomed)`: the mirrored issues deleted, children first, each sync
/// switched off named and left alone (EO-122).
async fn delete_jira_issues(removal: &Removal, doomed: &[Value]) -> Outcome<Value> {
    let linked: Vec<(&Value, String, bool)> = doomed
        .iter()
        .filter_map(|item| {
            let (key, sync) = crate::core::roles::discussion_apply::jira_state_of(item);
            match (key, field(item, "projectId")) {
                (Some(key), Value::String(_)) => Some((item, key, sync)),
                _ => None,
            }
        })
        .collect();
    let silenced: Vec<String> = linked
        .iter()
        .filter(|(_, _, sync)| !sync)
        .map(|(item, key, _)| format!("{} ({key})", text(field(item, "key"))))
        .collect();
    let with_keys: Vec<&(&Value, String, bool)> =
        linked.iter().filter(|(_, _, sync)| *sync).rev().collect();
    let skipped = (!silenced.is_empty()).then(|| {
        format!(
            "Jira sync is off for {}, so {} left alone.",
            silenced.join(", "),
            if silenced.len() == 1 {
                "that issue was"
            } else {
                "those issues were"
            }
        )
    });
    if with_keys.is_empty() {
        return Ok(json!({
            "attempted": 0,
            "deleted": 0,
            "problem": skipped.unwrap_or_else(|| "None of these tickets is linked to a Jira issue.".into()),
        }));
    }
    let mut deleted = 0;
    let mut problems: Vec<String> = skipped.into_iter().collect();
    for (item, key, _) in &with_keys {
        let outcome = removal
            .ask(
                "deleteJiraIssue",
                json!({ "projectId": field(item, "projectId"), "jiraKey": key }),
            )
            .await?;
        match field(&outcome, "outcome").as_str() {
            Some("deleted") => deleted += 1,
            Some("unconnected") => problems.push(format!(
                "{}: {}",
                text(field(item, "key")),
                text(field(&outcome, "problem"))
            )),
            _ => problems.push(format!("{key}: {}", text(field(&outcome, "problem")))),
        }
    }
    Ok(json!({
        "attempted": with_keys.len(),
        "deleted": deleted,
        "problem": if problems.is_empty() { Value::Null } else { json!(problems.join("\n")) },
    }))
}

/// `deleteItemCommand` (KAN-30), with its registration's pushes.
pub fn delete_item(removal: Removal, input: DeleteItem) -> LocalFuture<Outcome<Value>> {
    Box::pin(async move {
        let store = &removal.store;
        let item_id = input.item_id.as_str();
        let Some(item) = store.read(|connection| items::get_item(connection, item_id))? else {
            return Ok(refused(
                "That ticket no longer exists.".into(),
                false,
                false,
            ));
        };
        let ids = store.read(|connection| item_with_descendants(connection, item_id))?;
        let live = store.read(|connection| {
            repo::items::items_where(connection, "items.archived_at IS NULL", &[])
        })?;
        let by_id = |id: &Value| live.iter().find(|entry| field(entry, "id") == id);
        let doomed: Vec<Value> = ids
            .iter()
            .filter_map(|id| by_id(&json!(id)).cloned())
            .collect();
        let active_runs = active_runs_of(store, &ids)?;
        if let Some(first_run) = active_runs.first()
            && !input.cancel_active_run
        {
            let owner = by_id(field(first_run, "itemId"));
            let problem = if active_runs.len() == 1
                && owner.is_some_and(|owner| field(owner, "id") == field(&item, "id"))
            {
                format!(
                    "An agent is working on {} right now.",
                    text(field(&item, "key"))
                )
            } else {
                format!(
                    "An agent is working on {}.",
                    owner.map_or_else(
                        || "a story under this feature".into(),
                        |owner| text(field(owner, "key"))
                    )
                )
            };
            return Ok(refused(problem, true, false));
        }
        let held = held_worktrees(&removal, &doomed).await?;
        let dirty: Vec<String> = held
            .iter()
            .filter(|entry| changes(entry) > 0.0)
            .map(|entry| {
                let count = changes(entry);
                format!(
                    "{} ({} uncommitted {})",
                    text(field(entry, "key")),
                    text(field(entry, "uncommittedChanges")),
                    if (count - 1.0).abs() < f64::EPSILON {
                        "change"
                    } else {
                        "changes"
                    }
                )
            })
            .collect();
        if !dirty.is_empty() && !input.discard_uncommitted {
            return Ok(refused(
                format!(
                    "There is uncommitted work in {}. It exists nowhere else \u{2014} deleting the ticket would be the last chance to look at it.",
                    dirty.join(", ")
                ),
                false,
                true,
            ));
        }
        let work = Work {
            root_ids: vec![item_id.to_owned()],
            doomed,
            active_runs,
            held,
            discard_uncommitted: input.discard_uncommitted,
        };
        let (deleted, leftover) = remove_items_and_their_work(&removal, &work, &|_| Ok(())).await?;
        removal.supervisor.notify_state_change(None);
        let jira = if input.delete_in_jira {
            delete_jira_issues(&removal, &work.doomed).await?
        } else {
            Value::Null
        };
        store.push("items:changed", json!({ "itemId": item_id }));
        store.push("config:changed", json!({}));
        Ok(json!({
            "deleted": true,
            "deletedCount": deleted.len(),
            "blockedByActiveRun": false,
            "blockedByUncommittedWork": false,
            "problem": null,
            "jira": jira,
            "leftoverWorktrees": leftover,
        }))
    })
}

// ── projects:delete ─────────────────────────────────────────────────

/// `managedProjectRefusal(name)`.
fn managed_project_refusal(name: &str) -> String {
    format!(
        "\"{name}\" is on your organisation's record, and the record owns it \u{2014} it cannot be deleted from this machine."
    )
}

fn nothing(problem: Value, name: Value, active_project_id: Value) -> Value {
    json!({
        "deleted": false,
        "problem": problem,
        "name": name,
        "itemCount": 0,
        "unfinishedCount": 0,
        "running": [],
        "uncommitted": [],
        "deletedCount": 0,
        "leftoverWorktrees": [],
        "activeProjectId": active_project_id,
    })
}

/// `deleteProjectCommand` (EO-346), with its registration's pushes: refuse first, confirm second.
pub fn delete_project(
    removal: Removal,
    project_id: String,
    confirm: bool,
) -> LocalFuture<Outcome<Value>> {
    Box::pin(async move {
        let store = &removal.store;
        let Some(project) =
            store.read(|connection| repo::projects::get_project(connection, &project_id))?
        else {
            return Ok(nothing(
                json!("That project no longer exists."),
                Value::Null,
                active_project_id(store)?,
            ));
        };
        let name = text(field(&project, "name"));
        let refuse = |problem: String| -> Outcome<Value> {
            Ok(nothing(
                json!(problem),
                json!(name),
                active_project_id(store)?,
            ))
        };
        if !field(&project, "managedAt").is_null() {
            return refuse(managed_project_refusal(&name));
        }
        if !field(&project, "adoptingAt").is_null() {
            return refuse(format!(
                "\"{name}\" is being moved to your organisation's record. Wait for the move to finish, then decide."
            ));
        }
        let doomed = items_on(store, field(&project, "id"))?;
        let doomed_ids: Vec<&Value> = doomed.iter().map(|item| field(item, "id")).collect();
        let root_ids: Vec<String> = doomed
            .iter()
            .filter(|item| {
                let parent = field(item, "parentId");
                parent.is_null() || !doomed_ids.contains(&parent)
            })
            .map(|item| text(field(item, "id")))
            .collect();
        let every_id: Vec<String> = doomed.iter().map(|item| text(field(item, "id"))).collect();
        let active_runs = active_runs_of(store, &every_id)?;
        let held = held_worktrees(&removal, &doomed).await?;
        let mut running_ids: Vec<&Value> = Vec::new();
        for run in &active_runs {
            let item_id = field(run, "itemId");
            if !running_ids.contains(&item_id) {
                running_ids.push(item_id);
            }
        }
        let running: Vec<Value> = running_ids
            .iter()
            .filter_map(|id| doomed.iter().find(|item| field(item, "id") == *id))
            .map(|item| json!({ "itemKey": field(item, "key"), "title": field(item, "title") }))
            .collect();
        let uncommitted: Vec<Value> = held
            .iter()
            .filter(|entry| changes(entry) > 0.0)
            .map(|entry| {
                let title = doomed
                    .iter()
                    .find(|item| field(item, "key") == field(entry, "key"))
                    .map_or_else(|| json!(""), |item| field(item, "title").clone());
                json!({ "itemKey": field(entry, "key"), "title": title, "changes": field(entry, "uncommittedChanges") })
            })
            .collect();
        let unfinished = unfinished_count(store, &doomed)?;
        let mut answer = nothing(Value::Null, json!(name), Value::Null);
        answer["itemCount"] = json!(doomed.len());
        answer["unfinishedCount"] = json!(unfinished);
        answer["running"] = Value::Array(running);
        answer["uncommitted"] = Value::Array(uncommitted);
        if !confirm {
            answer["activeProjectId"] = active_project_id(store)?;
            return Ok(answer);
        }
        let work = Work {
            root_ids,
            doomed,
            active_runs,
            held,
            discard_uncommitted: true,
        };
        let after_rows = |store: &Store| -> Outcome<()> {
            // The window moves off it in the same write the project goes in: whichever project is
            // left first, as `activeProjectId` would fall back to.
            let stored = store.read(|connection| {
                repo::settings::get_setting(connection, ACTIVE_PROJECT_KEY, &Value::Null)
            })?;
            if stored == json!(project_id) {
                let next = list_projects(store)?.into_iter().find(|candidate| {
                    field(candidate, "id") != &stored && field(candidate, "archivedAt").is_null()
                });
                match next {
                    Some(next) => {
                        repo::settings::set_setting(store, ACTIVE_PROJECT_KEY, field(&next, "id"))?
                    }
                    None => repo::settings::clear_setting(store, ACTIVE_PROJECT_KEY)?,
                }
            }
            delete_project_row(store, &project_id)
        };
        let (deleted, leftover) = remove_items_and_their_work(&removal, &work, &after_rows).await?;
        removal.supervisor.notify_state_change(None);
        answer["deleted"] = json!(true);
        answer["deletedCount"] = json!(deleted.len());
        answer["leftoverWorktrees"] = Value::Array(leftover);
        answer["activeProjectId"] = active_project_id(store)?;
        store.push("config:changed", json!({}));
        store.push("items:changed", json!({}));
        Ok(answer)
    })
}
