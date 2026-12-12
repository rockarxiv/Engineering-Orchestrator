//! `moduleReadinessCommand(db, deps, input)` (`ipc/moduleReadinessCommands.ts`, EO-816, EO-869):
//! whether this machine could run a module now — each binary its manifest declares found on the
//! search path, each variable and secret set — in the shared scope or one published step's, for
//! what is saved or for the manifest a chat's unapplied change proposes. Names and statuses only,
//! never a value.
//!
//! Over the core's own reads: the secret files of `jobs::readiness` (the module host's user data
//! and keychain; without a module host every declared name reads as unreadable, since there is
//! nothing to read it with), `eo-process`'s search directories, and the chats' change readers
//! W7c ported (`assistModuleChangeFor`, `scenarioChangeFor`).

use std::path::Path;

use serde_json::{Value, json};

use super::super::checks::{Checked, done};
use crate::core::jobs::module_host::ModuleHost;
use crate::core::jobs::readiness::{EnvStatus, StepScope, resolve_module_run_in};
use crate::core::repo::module_writes::module_row;
use crate::core::repo::{StoreUnported, Unwired};
use crate::core::store::{Outcome, Store, Thrown};
use crate::core::unported::Deps;
use crate::ported::{expected, object};

/// `modules:readiness`'s payload.
pub struct Input {
    pub module_id: String,
    pub step_id: Option<String>,
    /// `(conversationId, messageId)`.
    pub change: Option<(String, String)>,
}

/// `{ moduleId: z.string(), stepId: z.string().nullable().optional(),
/// change: z.object({ conversationId, messageId }).nullable().optional() }`.
pub fn input(payload: Option<&Value>) -> Checked<Input> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let module_id = match fields.get("moduleId") {
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let step_id = match fields.get("stepId") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(id)) => Some(Some(id.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let change = match fields.get("change") {
        None | Some(Value::Null) => Some(None),
        Some(Value::Object(change)) => {
            let mut text = |key: &str| match change.get(key) {
                Some(Value::String(text)) => Some(text.clone()),
                other => {
                    issues.push(expected("string", other));
                    None
                }
            };
            let conversation = text("conversationId");
            let message = text("messageId");
            conversation.zip(message).map(Some)
        }
        other => {
            issues.push(expected("object", other));
            None
        }
    };
    let input = match (module_id, step_id, change) {
        (Some(module_id), Some(step_id), Some(change)) => Some(Input {
            module_id,
            step_id,
            change,
        }),
        _ => None,
    };
    done(input, issues)
}

/// `stepsRunning(db, moduleId)`: each live pipeline's step that runs the module.
fn steps_running(store: &Store, module_id: &str) -> Outcome<Vec<Value>> {
    store.read(|connection| {
        let mut steps = Vec::new();
        for pipeline in crate::core::repo::pipelines::list_pipelines(connection, None, false)? {
            let pipeline_id = pipeline["id"].as_str().unwrap_or_default();
            for step in
                crate::core::repo::pipelines::list_steps_for_pipeline(connection, pipeline_id)?
            {
                if step["type"] == "module" && step["entryAction"].as_str() == Some(module_id) {
                    steps.push(json!({
                        "stepId": step["id"],
                        "name": step["name"],
                        "pipelineName": pipeline["name"],
                    }));
                }
            }
        }
        Ok(steps)
    })
}

/// `proposedManifest(db, moduleId, saved, at)`: the manifest the message's change proposes, or
/// why there is none.
fn proposed_manifest(
    store: &Store,
    module_id: &str,
    saved: &Value,
    (conversation_id, message_id): &(String, String),
) -> Outcome<Result<Value, String>> {
    let not_a_change = || Err("That message does not propose a change to this module.".to_owned());
    let Some(conversation) = store
        .read(|connection| crate::core::store::items::get_item(connection, conversation_id))?
    else {
        return Ok(not_a_change());
    };
    let unported = StoreUnported::new(store, &Unwired);
    let deps = Deps::new(store, &unported);
    let step = conversation["stepId"].as_str();
    let change = if step == Some(crate::core::roles::prompts::ASSIST_STEP) {
        match crate::core::roles::assist_drafts::assist_module_change_for(
            deps,
            &conversation,
            message_id,
        )? {
            Some(change) if change["moduleId"].as_str() == Some(module_id) => change,
            _ => return Ok(not_a_change()),
        }
    } else if step == Some(crate::core::roles::prompts::SCENARIO_STEP) {
        if crate::core::roles::scenario::scenario_module_id_of(&conversation).as_deref()
            != Some(module_id)
        {
            return Ok(not_a_change());
        }
        match crate::core::roles::scenario::scenario_change_for(deps, &conversation, message_id)? {
            Some(change) => change,
            None => return Ok(not_a_change()),
        }
    } else {
        return Ok(not_a_change());
    };
    Ok(Ok(match change.get("manifest") {
        None | Some(Value::Null) => saved.clone(),
        Some(manifest) => manifest.clone(),
    }))
}

/// `dependsOnRunDirectory(bin, platform)`: a path with a directory in it that is not absolute,
/// which only the directory a run starts in can say anything about.
fn depends_on_run_directory(bin: &str, windows: bool) -> bool {
    if windows {
        let named = bin.contains(['\\', '/']);
        let bytes = bin.as_bytes();
        let absolute = bin.starts_with(['\\', '/'])
            || (bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && (bytes[2] == b'\\' || bytes[2] == b'/'));
        named && !absolute
    } else {
        bin.contains('/') && !bin.starts_with('/')
    }
}

fn names(manifest: &Value, key: &str) -> Vec<String> {
    manifest["needs"][key]
        .as_array()
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// `ModuleEnvironmentReadiness`.
fn env_status(name: &str, status: &EnvStatus) -> Value {
    match status {
        EnvStatus::Set => json!({ "name": name, "status": "set" }),
        EnvStatus::Unset => json!({ "name": name, "status": "unset" }),
        EnvStatus::Unreadable => json!({ "name": name, "status": "unreadable" }),
        EnvStatus::Dangling(variable) => {
            json!({ "name": name, "status": "dangling", "variable": variable })
        }
        EnvStatus::Withheld => json!({ "name": name, "status": "withheld" }),
    }
}

/// `moduleReadinessCommand(db, { secrets, organisation, device: thisMachineName }, input)`.
pub fn readiness_command(
    store: &Store,
    host: Option<&ModuleHost>,
    input: &Input,
) -> Outcome<Value> {
    let refused = |problem: String| Ok(json!({ "check": null, "problem": problem }));
    let Some(module) = store.read(|connection| module_row(connection, &input.module_id))? else {
        return refused("That module no longer exists.".into());
    };
    if !module["archivedAt"].is_null() {
        return refused(format!(
            "{} has been deleted.",
            crate::core::roles::template(module.get("name"))
        ));
    }
    let saved = &module["manifest"];
    let manifest = match &input.change {
        None => saved.clone(),
        Some(change) => match proposed_manifest(store, &input.module_id, saved, change)? {
            Ok(manifest) => manifest,
            Err(problem) => return refused(problem),
        },
    };
    let steps = steps_running(store, &input.module_id)?;
    let step = match &input.step_id {
        None => None,
        Some(step_id) => match steps
            .iter()
            .find(|candidate| candidate["stepId"].as_str() == Some(step_id.as_str()))
        {
            Some(step) => Some(step.clone()),
            None => {
                return refused(
                    "That step does not run this module, or is no longer published.".into(),
                );
            }
        },
    };

    let platform = eo_process::Platform::current();
    let windows = platform == eo_process::Platform::Win32;
    let bins = names(&manifest, "bin");
    let (unknown_bins, known): (Vec<String>, Vec<String>) = bins
        .iter()
        .cloned()
        .partition(|bin| depends_on_run_directory(bin, windows));
    let directories = eo_process::search_path::search_directories(
        &eo_process::search_path::SearchPathOptions::default(),
    );
    let mut checked = manifest.clone();
    checked["needs"]["bin"] = json!(known);
    let files = host.map(ModuleHost::secret_files);
    let scope = StepScope {
        step_id: input.step_id.clone(),
        trial_scope: None,
    };
    let resolved = resolve_module_run_in(
        &checked,
        files.as_ref(),
        None::<&Path>,
        &scope,
        &directories,
    )
    .map_err(Thrown)?;
    let readiness = resolved.readiness;
    let bin: Vec<Value> = readiness
        .bin
        .iter()
        .map(|(name, found)| {
            json!({ "name": name, "status": if *found { "found" } else { "missing" } })
        })
        .collect();
    let env: Vec<Value> = readiness
        .env
        .iter()
        .map(|(name, status)| env_status(name, status))
        .collect();
    let ready = readiness.bin.iter().all(|(_, found)| *found)
        && readiness
            .env
            .iter()
            .all(|(_, status)| *status == EnvStatus::Set)
        && unknown_bins.is_empty();
    let introduced = if input.change.is_some() {
        let saved_bins = names(saved, "bin");
        let saved_env = names(saved, "env");
        json!({
            "bin": bins.iter().filter(|bin| !saved_bins.contains(bin)).collect::<Vec<_>>(),
            "env": names(&manifest, "env").into_iter().filter(|name| !saved_env.contains(name)).collect::<Vec<_>>(),
        })
    } else {
        json!({ "bin": [], "env": [] })
    };
    let scope = match step {
        None => json!({ "kind": "shared" }),
        Some(step) => json!({ "kind": "step", "step": step }),
    };
    Ok(json!({
        "check": {
            "device": crate::core::channels::identity::session::this_machine_name(),
            "platform": platform.name(),
            "scope": scope,
            "readiness": { "ready": ready, "bin": bin, "env": env },
            "unknownBins": unknown_bins,
            "introduced": introduced,
            "searched": directories,
            "steps": steps,
        },
        "problem": null,
    }))
}
