//! What a module step's run asked of the backend until rust/W8.md R3, answered by the core:
//! `trialGrantRefusal` (`modules/registry.ts`, EO-583), `ctx.run`/`ctx.workspace`/`ctx.project`
//! (`moduleRunContext`, `modules/moduleItemRead.ts`'s `context`, EO-711), and the comment and the
//! files a module posts (`modules/moduleComments.ts`, EO-75, EO-414).
//!
//! A module's new item (`moduleCreations.ts`, EO-433) is the core's since rust/W8.md LA-1
//! (`channels::making::creation`, `module_steps`' `StepWrites::create`).
//!
//! Still the backend's, asked as before (`call pack.modules.*`, `shell/coreModuleSteps.ts`):
//! - `ctx.run.cameFrom.result` where the run that moved the item there ran an action a pack claims
//!   (a builtin of its, or one its roles' schemas answer): which declared result that run produced
//!   is the pack's reading of its answer (`createRunResultKey`, P5), so that context is the
//!   backend's to build until then.

use std::path::PathBuf;

use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use super::run_attachments::{RunFileStore, check_run_file, read_run_file};
use super::run_supervisor::{Supervisor, opt_text, text};
use crate::core::jobs::context;
use crate::core::store::{Outcome, Store, Thrown, comments};

/// `trialGrantNeedsOf(manifest)`'s lists, a list absent read as empty.
fn needed(manifest: &Value, key: &str) -> Vec<String> {
    manifest["needs"][key]
        .as_array()
        .map(|names| {
            names
                .iter()
                .map(|name| eo_js::Js::of(name).to_js_string())
                .collect()
        })
        .unwrap_or_default()
}

/// `needsBeyondGrant(manifest, granted)`: what the module now needs that the grant does not cover.
pub fn needs_beyond_grant(manifest: &Value, granted: &Value) -> Vec<String> {
    let granted_list = |key: &str| -> Vec<String> {
        granted[key]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let truthy = |value: &Value| eo_js::Js::of(value).truthy();
    let mut beyond = Vec::new();
    let bins = granted_list("bin");
    for bin in needed(manifest, "bin") {
        if !bins.contains(&bin) {
            beyond.push(format!("the binary {bin}"));
        }
    }
    let names = granted_list("env");
    for name in needed(manifest, "env") {
        if !names.contains(&name) {
            beyond.push(format!("the variable or secret {name}"));
        }
    }
    if truthy(&manifest["needs"]["network"]) && !truthy(&granted["network"]) {
        beyond.push("network access".to_owned());
    }
    if manifest["sideEffects"] == true && !truthy(&granted["sideEffects"]) {
        beyond.push("outside effects".to_owned());
    }
    if truthy(&manifest["needs"]["create"]) && !truthy(&granted["create"]) {
        beyond.push("creating items".to_owned());
    }
    beyond
}

/// A grant as `module_trial_grants` keeps it: the trial's pipeline, what it covers, and whether it
/// was withdrawn.
struct Grant {
    pipeline_id: String,
    needs: Value,
    withdrawn: bool,
}

fn grants_of(store: &Store, module_id: &str) -> Outcome<Vec<Grant>> {
    store.read(|connection| {
        let mut statement = connection.prepare(
            "SELECT trial_pipeline_id, needs, withdrawn_at FROM module_trial_grants WHERE module_trial_grants.module_id = ?1 ORDER BY module_trial_grants.granted_at ASC, module_trial_grants.id ASC",
        )?;
        let rows = statement.query_map([module_id], |row| {
            Ok(Grant {
                pipeline_id: row.get(0)?,
                needs: serde_json::from_str(&row.get::<_, String>(1)?).unwrap_or(Value::Null),
                withdrawn: row.get::<_, Option<i64>>(2)?.is_some(),
            })
        })?;
        rows.collect()
    })
}

/// `trialGrantRefusal(db, module, item)` (EO-583): why an unapproved module may not run on this
/// item under a trial grant, or `None` where it may. `module` is the catalogued module.
pub fn trial_grant_refusal(store: &Store, module: &Value, item: &Value) -> Outcome<Option<String>> {
    let not_approved = format!(
        "\"{}\" has not been approved",
        eo_js::Js::of(&module["name"]).to_js_string()
    );
    let (Some(pipeline_id), false) = (opt_text(item, "pipelineId"), item["trialAt"].is_null())
    else {
        return Ok(Some(format!(
            "{not_approved}, so it runs only on the test items of a trial it was granted for, and this is not a test item. Approve it under Settings → Modules before live work runs it."
        )));
    };
    let grants = grants_of(store, text(module, "id"))?;
    let manifest = &module["manifest"];
    let Some(grant) = grants
        .iter()
        .find(|grant| !grant.withdrawn && grant.pipeline_id == pipeline_id)
    else {
        // `latestTrialGrant`: the newest on this trial, withdrawn as it must be here.
        if let Some(withdrawn) = grants
            .iter()
            .rev()
            .find(|grant| grant.pipeline_id == pipeline_id)
        {
            let beyond = needs_beyond_grant(manifest, &withdrawn.needs);
            let now = if beyond.is_empty() {
                String::new()
            } else {
                format!(" (it now needs {})", beyond.join(", "))
            };
            return Ok(Some(format!(
                "{not_approved}, and its trial grant on this trial was withdrawn when its declared needs grew past what was granted{now}. The person has to grant it again before it runs here."
            )));
        }
        return Ok(Some(format!(
            "{not_approved}, and its trial grant is for another trial, not this one, so it does not run on this item."
        )));
    };
    let beyond = needs_beyond_grant(manifest, &grant.needs);
    if beyond.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "{not_approved}, and it now needs {}, which its trial grant does not cover. The person has to grant it again before it runs.",
        beyond.join(", ")
    )))
}

/// Whether a pack claims `action` (`claimedActions`): a builtin of its, or an action one of its
/// roles declares a schema for. Which result such a run produced is the pack's reading.
fn pack_claims(action: &str) -> bool {
    use crate::ported::registry;
    (registry::builtin(action).is_some() && !registry::is_core_builtin(action))
        || registry::roles()
            .iter()
            .any(|role| role.schemas.contains(&action))
}

/// `reportedRunResultKey(run)`: the `result` the run answered with, or null.
fn reported_result_key(result: &Value) -> Value {
    let parsed = match result.get("parsed") {
        Some(parsed) if result.is_object() => parsed,
        _ => result,
    };
    match parsed.get("result") {
        Some(Value::String(key)) => Value::String(key.clone()),
        _ => Value::Null,
    }
}

/// `launcher.items.context({ item, runId, workspace })` (EO-711): `moduleRunContext` over the item
/// read again once the forge is guessed, or `None` where it is the backend's to build (the move
/// into the step was a pack-claimed action's run, whose result key is the pack's).
pub async fn module_run_context(
    supervisor: &Supervisor,
    item_id: &str,
    run_id: &str,
    workspace: &Value,
) -> Outcome<Option<Value>> {
    let workspace_id = opt_text(workspace, "workspaceId").map(str::to_owned);
    let row = match &workspace_id {
        None => None,
        Some(id) => supervisor
            .store
            .read(|connection| context::workspace_row(connection, id))?,
    };
    let git = row.as_ref().filter(|row| row.is_git());
    // `options.forgeKind(repoPath, forgeRemote)`, asked where the repository names no forge; a
    // remote that could not be read leaves it unknown.
    let guessed = match git {
        Some(git) if !git.config.get("forgeKind").is_some_and(Value::is_string) => {
            match git.text("repoPath") {
                Some(repo) => {
                    crate::core::jobs::forge::guess_forge_from_remote(
                        repo,
                        git.text("forgeRemote").unwrap_or("origin"),
                    )
                    .await
                }
                None => None,
            }
        }
        _ => None,
    };
    // Read again after the wait, as `read` does.
    let Some(item) = supervisor.get_item(item_id)? else {
        return Err(Thrown(format!("item {item_id} not found")));
    };
    let step = supervisor.step_for_item(&item)?;
    let step_id = opt_text(&item, "stepId").map(str::to_owned);
    // The move that put the item where it stands: the newest one into its step.
    let arrival: Option<(Option<String>, Option<String>)> = match &step_id {
        None => None,
        Some(step_id) => supervisor.store.read(|connection| {
            connection
                .query_row(
                    "SELECT from_step_id, run_id FROM transitions WHERE transitions.item_id = ?1 AND transitions.to_step_id = ?2 ORDER BY transitions.ts DESC, transitions.id DESC LIMIT 1",
                    [item_id, step_id.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
        })?,
    };
    let routed_by = match arrival.as_ref().and_then(|(_, run)| run.as_deref()) {
        None => None,
        Some(run_id) => supervisor.get_run(run_id)?,
    };
    let result = match &routed_by {
        Some(run) if !run["result"].is_null() => {
            if pack_claims(text(run, "action")) {
                return Ok(None);
            }
            reported_result_key(&run["result"])
        }
        _ => Value::Null,
    };
    let watch = match &step {
        Some(step) if !step["watch"].is_null() => {
            let (answers, store) = supervisor.deps();
            match super::watches::current_watch(
                crate::core::unported::Deps::new(store, &answers),
                &item,
                text(step, "id"),
            )? {
                None => Value::Null,
                Some(watching) => {
                    let started = watching["startedAt"].as_f64().unwrap_or(0.0);
                    let now = supervisor.store.now() as f64;
                    let interval =
                        watch_rs::port::watch_interval_ms(step["watch"].clone()).map_err(Thrown)?;
                    json!({
                        "startedAt": watching["startedAt"],
                        "waitingMs": context::js_number((now - started).max(0.0)),
                        "intervalMs": context::js_number(interval),
                    })
                }
            }
        }
        _ => Value::Null,
    };
    let attempt = supervisor
        .get_run(run_id)?
        .and_then(|run| run.get("attempt").cloned())
        .filter(|attempt| !attempt.is_null())
        .unwrap_or_else(|| json!(1));
    let (pipeline, came_from_step, project) = supervisor.store.read(|connection| {
        let pipeline = context::pipeline_ref(connection, opt_text(&item, "pipelineId"))?;
        let came_from = match arrival.as_ref().and_then(|(from, _)| from.as_deref()) {
            None => Value::Null,
            Some(from) => {
                let keyed = crate::core::jobs::reads::Keyed {
                    id: item_id.to_owned(),
                    pipeline_id: opt_text(&item, "pipelineId").map(str::to_owned),
                    version_id: opt_text(&item, "pipelineVersionId").map(str::to_owned),
                };
                crate::core::jobs::reads::step_namer(connection, &keyed)?(connection, from)?
            }
        };
        let project = context::project_snapshot(connection, opt_text(&item, "projectId"))?;
        Ok((pipeline, came_from, project))
    })?;
    let git = git.map_or(Value::Null, |git| {
        let field = |key: &str| git.config.get(key).cloned().unwrap_or(Value::Null);
        let kind = match git.config.get("forgeKind") {
            Some(Value::String(kind)) => Value::String(kind.clone()),
            _ => guessed.map_or(Value::Null, |kind| Value::String(kind.to_owned())),
        };
        json!({
            "repositoryName": field("name"),
            "mainCheckout": field("repoPath"),
            "worktreePath": workspace["cwd"],
            "baseBranch": field("baseBranch"),
            "testCommand": field("testCommand"),
            "lintCommand": field("lintCommand"),
            "buildCommand": field("buildCommand"),
            "forge": {
                "kind": kind,
                "remote": field("forgeRemote"),
                "draft": field("forgeDraft"),
                "opensPullRequests": field("forgeOpenPr"),
            },
        })
    });
    Ok(Some(json!({
        "run": {
            "step": step.as_ref().map_or(Value::Null, |step| json!({ "id": step["id"], "name": step["name"] })),
            "pipeline": pipeline,
            "attempt": attempt,
            "cameFrom": { "step": came_from_step, "result": result },
            "trial": !item["trialAt"].is_null(),
            "watch": watch,
        },
        "workspace": {
            "kind": workspace["kind"],
            "id": row.as_ref().map_or(Value::Null, |row| json!(row.id)),
            "name": row.as_ref().map_or(Value::Null, |row| json!(row.label())),
            "git": git,
        },
        "project": project,
    })))
}

/// `attribute(context, target, body)`: how a module signs what it says, above what it said.
fn attribute(module_name: &str, run_item: &Value, target: &Value, body: &str) -> String {
    let signature = if text(target, "id") == text(run_item, "id") {
        format!("**{module_name}** (module)")
    } else {
        format!(
            "**{module_name}** (module, from its run on {})",
            eo_js::Js::of(&run_item["key"]).to_js_string()
        )
    };
    if body.is_empty() {
        signature
    } else {
        format!("{signature}\n\n{body}")
    }
}

/// Who a module's comment or file is from, and the run it came from.
pub struct ModuleVoice<'a> {
    pub module_name: &'a str,
    /// The item the run is on, read again.
    pub item: &'a Value,
    pub run_id: &'a str,
}

/// `postModuleComment(db, context, { key, body })`: null when posted, else the sentence.
pub fn post_module_comment(
    store: &Store,
    voice: &ModuleVoice<'_>,
    key: &str,
    body: &str,
) -> Outcome<Value> {
    let target = crate::core::roles::item_create::get_item_by_key(store, key)?;
    let Some(target) = target else {
        return Ok(json!(format!("no ticket has the key \"{key}\".")));
    };
    comments::post_comment(
        store,
        &json!({
            "itemId": target["id"],
            "author": { "type": "module" },
            "body": attribute(voice.module_name, voice.item, &target, body),
            "runId": voice.run_id,
            "parseBodyMentions": false,
        }),
    )?;
    Ok(Value::Null)
}

/// `postModuleAttachment(db, store, context, { paths, caption, directory })` (EO-414): null when
/// attached, else the sentence. All or nothing: a refused path refuses the call, and what was
/// already copied is taken back.
pub fn post_module_attachment(
    store: &Store,
    files: Option<&RunFileStore>,
    voice: &ModuleVoice<'_>,
    paths: &[String],
    caption: &str,
    directory: &str,
) -> Value {
    let refusals: Vec<String> = paths
        .iter()
        .filter_map(|path| check_run_file(directory, path).err())
        .collect();
    if !refusals.is_empty() {
        return json!(refusals.join(" "));
    }
    let Some(files) = files else {
        return json!("this installation has nowhere to keep a file.");
    };
    let mut records: Vec<Value> = Vec::new();
    for path in paths {
        let data = match read_run_file(directory, path) {
            Ok(data) => data,
            Err(reason) => {
                files.rollback(&records);
                return json!(reason);
            }
        };
        let media_type = super::folder_kind::media_type_for(path);
        let given = (media_type != "application/octet-stream").then_some(media_type);
        match files.store_imported(store, path, given, &data) {
            Ok(record) => records.push(record),
            Err(error) => {
                files.rollback(&records);
                return json!(format!("\"{path}\" could not be stored: {error}"));
            }
        }
    }
    let posted = comments::post_comment(
        store,
        &json!({
            "itemId": voice.item["id"],
            "author": { "type": "module" },
            "body": attribute(voice.module_name, voice.item, voice.item, caption),
            "runId": voice.run_id,
            "attachmentRecords": records,
            "parseBodyMentions": false,
        }),
    );
    match posted {
        Ok(_) => Value::Null,
        Err(Thrown(error)) => {
            files.rollback(&records);
            json!(format!("the comment could not be written: {error}"))
        }
    }
}

/// Where a module's files are kept (EO-414): `<userData>/attachments`.
pub fn attachments_at(user_data: &std::path::Path) -> RunFileStore {
    RunFileStore {
        root: PathBuf::from(user_data).join("attachments"),
    }
}

/// What an entry check on an item that exists asks of the running core (W8 LC-2): the developer
/// pack's `pullRequestTargetBranch` through the pack the supervisor asks (`forge.targetBranch`),
/// and `launcher.items.context` as a module step's run builds it.
pub struct EntrySeams(pub std::rc::Rc<Supervisor>);

impl crate::core::jobs::entry::ExistingSeams for EntrySeams {
    fn target_branch<'a>(
        &'a self,
        item_id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Value> + 'a>> {
        Box::pin(async move {
            // Unknown is null, and the module decides what null means.
            match self
                .0
                .seams
                .pack
                .call("forge", "targetBranch", json!({ "itemId": item_id }), None)
                .await
            {
                Ok(Value::String(branch)) => Value::String(branch),
                _ => Value::Null,
            }
        })
    }

    fn run_context<'a>(
        &'a self,
        item_id: &'a str,
        workspace: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + 'a>> {
        Box::pin(async move {
            match module_run_context(&self.0, item_id, "", &workspace)
                .await
                .map_err(|Thrown(error)| error)?
            {
                Some(context) => Ok(context),
                // The move into the step was a pack-claimed action's run, whose result key is
                // the pack's.
                None => self
                    .0
                    .pack(
                        "modules",
                        "runContext",
                        json!({ "itemId": item_id, "runId": "", "workspace": workspace }),
                    )
                    .await
                    .map_err(|Thrown(error)| error),
            }
        })
    }
}

/// `moduleEntryRefusal(db, { door, item, creating: false, fromStepId, checks })` on this core's
/// module host (W8 LC-2), or with none where it has none, every fit module then refused as one that
/// cannot run here (`NO_HOST`).
pub async fn entry_refusal(
    supervisor: &std::rc::Rc<Supervisor>,
    arrival: &crate::core::jobs::entry::ExistingArrival<'_>,
) -> Result<Option<String>, String> {
    let Some(checker) = super::module_steps::creation_checker(supervisor) else {
        return Err("EO is closing.".to_owned());
    };
    checker
        .existing_refusal(arrival, &EntrySeams(std::rc::Rc::clone(supervisor)))
        .await
}
