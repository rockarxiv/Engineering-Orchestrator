//! What answers a module's reads on fd 6 (`modules/moduleItemRead.ts`'s `moduleItemReader`),
//! from the store, with the views `ipc/domainQueries.ts` builds: `ctx.runs()`
//! (`moduleRunsView`), `ctx.transitions()` (`moduleTransitionsView`), `ctx.readAttachment()`
//! and `ctx.commentOn()`'s check that a key names an item.
//!
//! `ctx.itemByKey()` (`moduleItemView`) and `ctx.items()` (`moduleItemSummaries`) are built in
//! `ported::items` beside the board and item reads they share. What `moduleItemView` is handed
//! rather than reads is worked out here: who the pull request asks to review
//! (`pullRequestReviewersOf`) and the branch it targets — the developer pack's
//! `pullRequestTargetBranch`. Where the item would stack on a dependency, that answer asks the
//! forge or git whether the dependency merged, which is the developer pack's to do, so it is
//! asked of the pack the supervisor asks (`forge.targetBranch`, rust/W8.md P2b), or of the backend
//! where no supervisor is installed (`ask pullRequestTargetBranch`, `ipc/shellAnswers.ts`). A run's
//! `resultKey` is the installed pack's reading of its own actions' answers (a review's verdict,
//! `createRunResultKey`), else the result it reported (`crate::pack::run_result_key`, rust/W8.md
//! LE-2).

use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine as _;
use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Value, json};

use super::context::js_number;
use super::rows::{Fallible, all, as_number, as_text, one, text};
use super::run_module::{ItemRead, ItemReads};
use super::versions::{json_column, stored_snapshot};
use crate::ported::store::Store;
use crate::ported::write::Writer;

/// `moduleItemReader(db, { targetBranch })`: the store, and the backend to ask what the
/// developer pack says a pull request targets.
pub struct StoreReads {
    store: Arc<Store>,
    backend: Option<Arc<Writer>>,
}

impl StoreReads {
    pub fn new(store: Arc<Store>, backend: Option<Arc<Writer>>) -> Self {
        Self { store, backend }
    }

    /// `pullRequestTargetBranch(db, item)`, asked of the backend, which runs the developer pack's
    /// stacking decision (the forge, or git, says whether a dependency merged). Null where it
    /// cannot be asked or the answer is not a branch, as the TypeScript's own failure reads.
    ///
    /// Where the core's supervisor is installed on this thread, the pack it asks answers instead
    /// (`forge.targetBranch`, rust/W8.md P2b): the Rust developer pack where the core owns it,
    /// Node's pack where it does not. The backend is asked only where no supervisor is.
    async fn asked_target_branch(&self, item_id: &str) -> Value {
        let asked = match crate::pack::supervisor_pack() {
            Some(pack) => {
                pack.call("forge", "targetBranch", json!({ "itemId": item_id }), None)
                    .await
            }
            None => {
                let Some(backend) = &self.backend else {
                    return Value::Null;
                };
                backend
                    .ask("pullRequestTargetBranch", json!({ "itemId": item_id }))
                    .await
            }
        };
        match asked {
            Ok(Value::String(branch)) => Value::String(branch),
            Ok(_) => Value::Null,
            Err(error) => {
                eprintln!(
                    "[eo-core] a module's read could not ask for a pull request's target: {error}"
                );
                Value::Null
            }
        }
    }
}

/// The item a key names: its id, pipeline and version (`getItemByKey`).
pub(crate) struct Keyed {
    pub(crate) id: String,
    pub(crate) pipeline_id: Option<String>,
    pub(crate) version_id: Option<String>,
}

fn by_key(connection: &Connection, key: &str) -> Fallible<Option<Keyed>> {
    Ok(one(
        connection,
        "SELECT id, pipeline_id, pipeline_version_id FROM items WHERE key = ?1",
        &[text(key)],
    )?
    .map(|row| Keyed {
        id: as_text(&row[0]).unwrap_or_default(),
        pipeline_id: as_text(&row[1]),
        version_id: as_text(&row[2]),
    }))
}

/// `agentIndex(db)`: every agent's name by id.
fn agent_names(connection: &Connection) -> Fallible<HashMap<String, String>> {
    Ok(all(connection, "SELECT id, name FROM agents", &[])?
        .into_iter()
        .filter_map(|row| Some((as_text(&row[0])?, as_text(&row[1])?)))
        .collect())
}

/// `moduleStepNamer(db, item)`: a step id named as the item's own version names it, else as
/// the live row does, else null.
/// `moduleStepNamer(db, item)`: a step id named as the item's own version names it (EO-327), and
/// as the live row where that version has no such step.
pub(crate) fn step_namer(
    connection: &Connection,
    item: &Keyed,
) -> Fallible<impl Fn(&Connection, &str) -> Fallible<Value>> {
    let mut bound: Option<Vec<serde_json::Map<String, Value>>> = None;
    if let (Some(pipeline), Some(version)) = (&item.pipeline_id, &item.version_id) {
        let current = one(
            connection,
            "SELECT current_version_id FROM pipelines WHERE id = ?1",
            &[text(pipeline)],
        )?
        .and_then(|row| as_text(&row[0]));
        if current.as_deref() != Some(version.as_str()) {
            bound = stored_snapshot(connection, &Sql::Text(version.clone()))?
                .map(|snapshot| snapshot.steps);
        }
    }
    Ok(
        move |connection: &Connection, id: &str| -> Fallible<Value> {
            let from_version = bound.as_ref().and_then(|steps| {
                steps
                    .iter()
                    .find(|step| step.get("id").and_then(Value::as_str) == Some(id))
                    .map(|step| step.get("name").cloned().unwrap_or(Value::Null))
            });
            let name = match from_version {
                Some(name) => name,
                None => one(
                    connection,
                    "SELECT name FROM pipeline_steps WHERE id = ?1",
                    &[text(id)],
                )?
                .and_then(|row| as_text(&row[0]))
                .map_or(Value::Null, Value::String),
            };
            Ok(json!({ "id": id, "name": name }))
        },
    )
}

fn number_or_null(value: &Sql) -> Value {
    as_number(value).map_or(Value::Null, js_number)
}

/// What `moduleItemView` is handed for the item `id`: `pullRequestReviewersOf`, and
/// `pullRequestTargetBranch` where the store alone answers it — `None` where the item would
/// stack on a dependency, whose answer is the developer pack's to give (`asked_target_branch`).
pub(crate) fn pull_request_extras(
    connection: &Connection,
    id: &str,
) -> Fallible<(Option<Value>, Value)> {
    let none = || (Some(Value::Null), json!([]));
    let Some(row) = one(
        connection,
        "SELECT workspace_id, parent_id FROM items WHERE id = ?1",
        &[text(id)],
    )?
    else {
        return Ok(none());
    };
    let workspace = match as_text(&row[0]) {
        None => None,
        Some(workspace) => super::context::workspace_row(connection, &workspace)?,
    };
    let Some(workspace) = workspace.filter(super::context::WorkspaceRow::is_git) else {
        return Ok(none());
    };
    let git_of = |item: &str| -> Fallible<Value> {
        let data = match one(
            connection,
            "SELECT data FROM item_extensions WHERE item_id = ?1 AND extension = 'git'",
            &[text(item)],
        )? {
            None => None,
            Some(row) => Some(json_column(&row[0])?),
        };
        Ok(crate::ported::items::git_state(data.as_ref()))
    };
    let own = git_of(id)?;
    let parent = as_text(&row[1]);
    // `effectiveReviewers`: its own, else its container's, else the repository's.
    let reviewers = if !own["reviewers"].is_null() {
        own["reviewers"].clone()
    } else {
        let inherited = match &parent {
            Some(parent)
                if one(
                    connection,
                    "SELECT 1 FROM items WHERE id = ?1",
                    &[text(parent)],
                )?
                .is_some() =>
            {
                git_of(parent)?["reviewers"].clone()
            }
            _ => Value::Null,
        };
        if inherited.is_null() {
            workspace
                .config
                .get("forgeReviewers")
                .cloned()
                .unwrap_or_else(|| json!([]))
        } else {
            inherited
        }
    };
    // `stackDecisionFor`: a base the item names wins; a branch it names, or no dependency it
    // would stack on, opens against the repository's base.
    let base = || {
        workspace
            .config
            .get("baseBranch")
            .cloned()
            .unwrap_or(Value::Null)
    };
    let target = if own["baseBranch"].is_string() {
        Some(own["baseBranch"].clone())
    } else if own["namedBranch"] == true || !stacks_on_anything(connection, id, &row)? {
        Some(base())
    } else {
        None
    };
    Ok((target, reviewers))
}

/// Whether any dependency of the item is one its pull request would stack on (`stacksOn`):
/// `reached` in the same repository, `finished` under the same container, never `none`.
fn stacks_on_anything(connection: &Connection, id: &str, item: &[Sql]) -> Fallible<bool> {
    let workspace = as_text(&item[0]);
    let parent = as_text(&item[1]);
    for edge in all(
        connection,
        "SELECT item_deps.wait, items.workspace_id, items.parent_id FROM item_deps \
         INNER JOIN items ON items.id = item_deps.depends_on_id WHERE item_deps.item_id = ?1",
        &[text(id)],
    )? {
        let stacks = match as_text(&edge[0]).as_deref() {
            Some("none") => false,
            Some("reached") => as_text(&edge[1]).is_some() && as_text(&edge[1]) == workspace,
            _ => as_text(&edge[2]).is_some() && as_text(&edge[2]) == parent,
        };
        if stacks {
            return Ok(true);
        }
    }
    Ok(false)
}

impl ItemReads for StoreReads {
    fn read<'a>(&'a self, key: &'a str) -> ItemRead<'a> {
        Box::pin(async move {
            // `read`: the item, what the pack says its pull request targets, then the item again
            // as it is after the wait.
            let found = self.store.read(|c| {
                let Some(item) = by_key(c, key)? else {
                    return Ok(None);
                };
                pull_request_extras(c, &item.id).map(|extras| Some((item.id, extras)))
            })?;
            let Some((id, (target, reviewers))) = found else {
                return Ok(Value::Null);
            };
            let target = match target {
                Some(target) => target,
                None => self.asked_target_branch(&id).await,
            };
            self.store.read(|c| {
                crate::ported::items::module_item_view(c, key, |_, _| {
                    Ok(crate::ported::items::ModuleItemExtras {
                        target_branch: target.clone(),
                        pull_request_reviewers: reviewers.clone(),
                    })
                })
                .map(|view| view.unwrap_or(Value::Null))
                .map_err(super::rows::broken)
            })
        })
    }

    fn exists(&self, key: &str) -> Result<bool, String> {
        self.store
            .read(|c| by_key(c, key).map(|item| item.is_some()))
    }

    fn runs(&self, key: &str) -> Result<Value, String> {
        self.store.read(|c| {
            let Some(item) = by_key(c, key)? else {
                return Ok(Value::Null);
            };
            let agents = agent_names(c)?;
            let name_step = step_namer(c, &item)?;
            let whole = crate::core::store::items::get_item(c, &item.id)?.unwrap_or(Value::Null);
            let mut runs = Vec::new();
            for row in all(
                c,
                "SELECT id, step_id, action, agent_id, status, result, error, attempt, started_at, ended_at, cost_cents \
                 FROM runs WHERE item_id = ?1 ORDER BY id ASC",
                &[text(&item.id)],
            )? {
                let result = match &row[5] {
                    Sql::Null => Value::Null,
                    stored => json_column(stored)?,
                };
                // `parsedResultOf(run.result)`.
                let parsed = match &result {
                    Value::Object(fields) if fields.contains_key("parsed") => fields["parsed"].clone(),
                    other => other.clone(),
                };
                // `resultKey(run, item)`: the pack's reading, else the key it reported.
                let result_key = if result.is_null() {
                    Value::Null
                } else {
                    let run = json!({
                        "id": as_text(&row[0]),
                        "stepId": as_text(&row[1]),
                        "action": as_text(&row[2]),
                        "agentId": as_text(&row[3]),
                        "result": result,
                    });
                    crate::pack::run_result_key(c, &run, &whole).map_err(super::rows::broken)?
                };
                runs.push(json!({
                    "id": as_text(&row[0]),
                    "step": match as_text(&row[1]) { None => Value::Null, Some(step) => name_step(c, &step)? },
                    "action": as_text(&row[2]),
                    "agentName": match as_text(&row[3]) {
                        None => "EO".to_owned(),
                        Some(agent) => agents.get(&agent).cloned().unwrap_or_else(|| "unknown agent".to_owned()),
                    },
                    "status": as_text(&row[4]),
                    "resultKey": result_key,
                    "answer": parsed,
                    "error": as_text(&row[6]),
                    "attempt": number_or_null(&row[7]),
                    "startedAt": number_or_null(&row[8]),
                    "endedAt": number_or_null(&row[9]),
                    "costCents": number_or_null(&row[10]),
                }));
            }
            Ok(Value::Array(runs))
        })
    }

    fn transitions(&self, key: &str) -> Result<Value, String> {
        self.store.read(|c| {
            let Some(item) = by_key(c, key)? else {
                return Ok(Value::Null);
            };
            let agents = agent_names(c)?;
            let name_step = step_namer(c, &item)?;
            let mut moves = Vec::new();
            for row in all(
                c,
                "SELECT from_step_id, to_step_id, actor, reason, ts FROM transitions WHERE item_id = ?1 ORDER BY ts ASC, id ASC",
                &[text(&item.id)],
            )? {
                let actor = as_text(&row[2]).unwrap_or_default();
                moves.push(json!({
                    "from": match as_text(&row[0]) { None => Value::Null, Some(step) => name_step(c, &step)? },
                    "to": name_step(c, &as_text(&row[1]).unwrap_or_default())?,
                    "actor": agents.get(&actor).cloned().unwrap_or(actor),
                    "reason": as_text(&row[3]),
                    "at": number_or_null(&row[4]),
                }));
            }
            Ok(Value::Array(moves))
        })
    }

    fn items(&self, project: Option<&str>, filter: &Value) -> Result<Value, String> {
        self.store.read(|c| {
            crate::ported::items::module_item_page(c, project, filter).map_err(super::rows::broken)
        })
    }

    fn attachment(&self, id: &str) -> Result<Value, String> {
        let found = self.store.read(|c| {
            one(
                c,
                "SELECT id, storage_path, name, mime_type FROM attachments WHERE id = ?1",
                &[text(id)],
            )
        })?;
        let Some(row) = found else {
            return Ok(json!({ "attachment": null }));
        };
        let name = as_text(&row[2]).unwrap_or_default();
        let Ok(content) = std::fs::read(as_text(&row[1]).unwrap_or_default()) else {
            return Ok(
                json!({ "refused": format!("{name} can no longer be read from this machine.") }),
            );
        };
        Ok(json!({
            "attachment": {
                "id": as_text(&row[0]),
                "name": name,
                "mimeType": as_text(&row[3]),
                "size": content.len(),
                "content": base64::engine::general_purpose::STANDARD.encode(&content),
            },
        }))
    }
}
