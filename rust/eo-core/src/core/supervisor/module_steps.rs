//! A `module` step's runner (`modules/registry.ts`, `createModuleRunnerLookup`, KAN-105) on the
//! core's own module host (rust/W7D.md, S8): the module a step runs, by the version the item's own
//! pipeline version pins (EO-770), refused unless approved or granted on this trial (EO-583),
//! rehearsed on a preview (EO-313), and otherwise run in the item's prepared workspace with what
//! it declared it needs checked first (EO-816), the step's inputs and time limit (EO-78, EO-162),
//! `ctx.answer()` (EO-183) and `ctx.run`/`ctx.workspace`/`ctx.project` (EO-711).
//!
//! The host is `jobs::run_module`, the launcher a watch job's check runs on, as a process tree of
//! the core's, so quitting EO ends it; cancelling the run kills it as the time limit does. The
//! trial grant's refusal, the run context and the comment and files a module posts are the core's
//! own since rust/W8.md R3 (`module_answers`), and an item it creates since LA-1, through the
//! creation door and the record that owns the item it ran on (`channels::making::creation`). A run
//! context whose arrival a pack's result key names is still the backend's.

use std::path::PathBuf;
use std::rc::{Rc, Weak};

use serde_json::{Value, json};

use super::builtin_steps::{RunnerContext, SupervisorBuiltins};
use super::run_supervisor::{Supervisor, opt_text, text};
use crate::core::jobs::module_host::ModuleOutcome;
use crate::core::jobs::readiness::{StepScope, readiness_refusal, resolve_module_run_on_step};
use crate::core::jobs::rows::Module;
use crate::core::jobs::run_module::{
    ModuleWrite, ModuleWrites, RunRequest, resolve_inputs, run_module,
};
use crate::core::store::{Outcome, Thrown};
use crate::core::unported::Deps;

#[allow(dead_code, unused, clippy::all, clippy::pedantic, clippy::unwrap_used)]
#[path = "../../../../../rust/desktop-preview-rs/src/port.rs"]
mod preview_port;

/// `wouldHaveSentLine(name, inputs)` (`preview.ts`, EO-313).
pub fn would_have_sent_line(name: &str, inputs: &Value) -> String {
    preview_port::would_have_sent_line(name.to_owned(), inputs.clone()).unwrap_or_else(|_| {
        format!(
            "Would have sent: {name}.\nNothing ran and nothing was sent: this item is a preview."
        )
    })
}

/// A module's outcome as a `BuiltinOutcome`.
pub fn outcome_json(outcome: ModuleOutcome) -> Value {
    match outcome {
        ModuleOutcome::Answered {
            result,
            detail,
            news,
            reason,
            ..
        } => {
            let mut answered = json!({ "ok": true, "result": result, "detail": detail });
            if let Some(news) = news {
                answered["news"] = news;
            }
            if let Some(reason) = reason {
                answered["reason"] = json!(reason);
            }
            answered
        }
        ModuleOutcome::Failed {
            reason,
            options,
            timed_out,
        } => {
            let mut failed = json!({ "ok": false, "reason": reason });
            if let Some(options) = options {
                failed["options"] = json!(options);
            }
            if timed_out {
                failed["timedOut"] = json!(true);
            }
            failed
        }
    }
}

impl Supervisor {
    /// `createModuleRunnerLookup(...)(action)`: the catalogued module a step may run, or none — an
    /// id that names nothing, an archived module, or one nobody ever approved or granted a trial.
    pub(crate) fn module_runner(&self, action: &str) -> Outcome<Option<Value>> {
        let Some(catalogued) = crate::core::roles::module_reads::get_module(&self.store, action)?
        else {
            return Ok(None);
        };
        if !catalogued["archivedAt"].is_null() {
            return Ok(None);
        }
        let granted = self.trial_grants_of(action)? > 0;
        let ever_approved = !catalogued["approvedAt"].is_null() || {
            let versions = self.ask("listModuleVersions", vec![json!(action)])?;
            versions
                .as_array()
                .is_some_and(|versions| versions.iter().any(|version| version["approved"] == true))
        };
        Ok((ever_approved || granted).then_some(catalogued))
    }

    /// `listTrialGrantsForModule(db, moduleId).length`.
    fn trial_grants_of(&self, module_id: &str) -> Outcome<i64> {
        self.store.read(|connection| {
            connection.query_row(
                "SELECT count(*) FROM module_trial_grants WHERE module_trial_grants.module_id = ?1",
                [module_id],
                |row| row.get(0),
            )
        })
    }

    /// `moduleAtVersion(db, module, version)`: the module as that version kept it.
    fn module_at_version(
        &self,
        module: &Value,
        version: Option<i64>,
    ) -> Outcome<Result<Value, String>> {
        let Some(version) = version else {
            return Ok(Ok(module.clone()));
        };
        let row: Option<(String, String, Option<i64>)> = self.store.read(|connection| {
            use rusqlite::OptionalExtension;
            connection
                .query_row(
                    "SELECT code, manifest, approved_at FROM module_versions WHERE module_versions.module_id = ?1 AND module_versions.number = ?2",
                    rusqlite::params![text(module, "id"), version],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
        })?;
        let name = text(module, "name");
        let Some((code, manifest, approved_at)) = row else {
            return Ok(Err(format!(
                "\"{name}\" v{version} is not kept any more, so this step has no code to run. Pin a version of \"{name}\" that Settings → Modules lists."
            )));
        };
        let mut pinned = module.clone();
        pinned["code"] = json!(code);
        pinned["manifest"] = serde_json::from_str(&manifest).unwrap_or(Value::Null);
        pinned["approvedAt"] = json!(approved_at);
        Ok(Ok(pinned))
    }
}

impl SupervisorBuiltins {
    /// The runner `createModuleRunnerLookup` returns, run: whatever it throws is an outcome.
    pub(crate) async fn run_module_step(
        &self,
        supervisor: &Rc<Supervisor>,
        catalogued: &Value,
        context: &RunnerContext,
    ) -> Value {
        match self.module_step(supervisor, catalogued, context).await {
            Ok(outcome) => outcome,
            Err(Thrown(reason)) => json!({ "ok": false, "reason": reason }),
        }
    }

    async fn module_step(
        &self,
        supervisor: &Rc<Supervisor>,
        catalogued: &Value,
        context: &RunnerContext,
    ) -> Outcome<Value> {
        let item = &context.item;
        let item_id = text(item, "id").to_owned();
        let module_id = text(catalogued, "id").to_owned();
        // The version this step pins as the item's own pipeline version defines it (EO-770); a
        // trial's test item runs the module as it stands.
        let pinned_step = if item["trialAt"].is_null() {
            supervisor.step_for_item(item)?
        } else {
            None
        };
        let pin = pinned_step
            .filter(|step| text(step, "type") == "module" && text(step, "entryAction") == module_id)
            .and_then(|step| step["moduleVersion"].as_i64());
        let module = match supervisor.module_at_version(catalogued, pin)? {
            Ok(module) => module,
            Err(reason) => return Ok(json!({ "ok": false, "reason": reason })),
        };
        let name = text(&module, "name").to_owned();
        let manifest = module["manifest"].clone();

        // Before anything else, the preview included: an unapproved version runs on its own
        // trial's items or not at all.
        if module["approvedAt"].is_null() {
            if supervisor.trial_grants_of(&module_id)? == 0 {
                let which = match pin {
                    Some(version) => format!("v{version} of \"{name}\""),
                    None => format!("\"{name}\""),
                };
                return Ok(json!({
                    "ok": false,
                    "reason": format!("{which} has not been approved, so this step does not run it. Approve it under Settings → Modules, or publish the pipeline pinning a version that was approved."),
                }));
            }
            // `trialGrantRefusal(db, module, item)`, the catalogued module on the item as it is.
            let current = supervisor
                .get_item(&item_id)?
                .unwrap_or_else(|| item.clone());
            if let Some(refusal) =
                super::module_answers::trial_grant_refusal(&supervisor.store, catalogued, &current)?
            {
                return Ok(json!({ "ok": false, "reason": refusal }));
            }
        }

        // A preview never runs the module (EO-313): the first declared result, so the item moves.
        if !item["previewAt"].is_null() {
            let step = supervisor.step_for_item(item)?;
            let inputs = step
                .as_ref()
                .map_or_else(|| json!({}), |step| step["inputs"].clone());
            let configured = if inputs.is_object() {
                inputs
            } else {
                json!({})
            };
            (context.report)(&would_have_sent_line(
                &name,
                &resolve_inputs(&manifest, &configured),
            ));
            let first = manifest["results"].get(0).cloned().unwrap_or(Value::Null);
            return Ok(json!({ "ok": true, "result": first, "detail": "" }));
        }

        // The same idempotent preparation an agent dispatch does, named by the module.
        let prepared = supervisor
            .prepare_workspace(item, &format!("\"{name}\""))
            .await?;
        if prepared["ok"] != true {
            let mut refused = json!({ "ok": false, "reason": prepared["reason"] });
            if let Some(options) = prepared.get("options").filter(|options| !options.is_null()) {
                refused["options"] = options.clone();
            }
            return Ok(refused);
        }
        let workspace = prepared["workspace"].clone();
        let cwd = text(&workspace, "cwd").to_owned();
        (context.on_prepared)(&cwd);

        // Everything it declared it needs, at dispatch (EO-816), scoped to the step (EO-584).
        let scope = {
            let answers = supervisor.answers();
            crate::core::trials::step_modes::step_scope_for(
                Deps::new(&supervisor.store, &answers),
                item,
                Some(&item["stepId"]),
            )?
        };
        let scope = StepScope {
            step_id: opt_text(&scope, "stepId").map(str::to_owned),
            trial_scope: opt_text(&scope, "trialScope").map(str::to_owned),
        };
        let Some(host) = &self.module_host else {
            return Ok(json!({
                "ok": false,
                "reason": "This build of EO has no module host, so no module can run here.",
            }));
        };
        let files = host.files_for(&manifest);
        let resolved = match resolve_module_run_on_step(
            &manifest,
            files.as_ref(),
            &PathBuf::from(&cwd),
            &scope,
        ) {
            Ok(resolved) => resolved,
            Err(reason) => return Ok(json!({ "ok": false, "reason": reason })),
        };
        if let Some(refusal) = readiness_refusal(&name, &resolved.readiness) {
            return Ok(json!({ "ok": false, "reason": refusal }));
        }

        // The step's inputs and time limit, by the item's own version (EO-78, EO-162, EO-327).
        let step = supervisor.step_for_item(item)?;
        let inputs = step
            .as_ref()
            .map(|step| step["inputs"].clone())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let timeout_ms = step.as_ref().and_then(|step| step["timeoutMs"].as_f64());
        // `ctx.run`, `ctx.workspace` and `ctx.project` (EO-711), read once the workspace is ready.
        // The backend's where the move into the step was a pack-claimed action's run.
        let snapshot = match super::module_answers::module_run_context(
            supervisor,
            &item_id,
            &context.run_id,
            &workspace,
        )
        .await?
        {
            Some(snapshot) => snapshot,
            None => supervisor
                .pack(
                    "modules",
                    "runContext",
                    json!({ "itemId": item_id, "runId": context.run_id, "workspace": workspace }),
                )
                .await?,
        };
        // What `ctx.answer()` hands the module (EO-183).
        let answer = crate::core::roles::answers::answer_to_last_ask(&supervisor.store, &item_id)?
            .unwrap_or(Value::Null);

        let ran = Module {
            id: module_id.clone(),
            name: name.clone(),
            archived: false,
            approved: !module["approvedAt"].is_null(),
            manifest: manifest.clone(),
            code: text(&module, "code").to_owned(),
        };
        let Some((store, writer)) = &self.reads else {
            return Ok(json!({
                "ok": false,
                "reason": "This build of EO has no module host, so no module can run here.",
            }));
        };
        let launcher = host.launcher(store, writer);
        let writes: Rc<dyn ModuleWrites> = Rc::new(StepWrites {
            supervisor: Rc::downgrade(supervisor),
            module_name: text(catalogued, "name").to_owned(),
            files: Rc::new(super::module_answers::attachments_at(host.user_data())),
            module_id,
            item_id: item_id.clone(),
            run_id: context.run_id.clone(),
            ensure_run: context.ensure_run.clone(),
        });
        // The run's own scope with its memory ceiling (EO-738), as every run's is had: a module
        // that runs out of memory is stopped there and said so (`module_ran_out_of_memory`). One
        // that cannot be had leaves the host started as it always was.
        let scope = supervisor
            .process_scope(&context.run_id)
            .await
            .ok()
            .and_then(|scope| {
                Some(eo_process::run_scope::RunProcessScope {
                    run_id: scope["runId"].as_str()?.to_owned(),
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    memory_max_mb: scope["memoryMaxMb"].as_f64()? as u64,
                })
            });
        let request = RunRequest {
            module: &ran,
            item_key: Some(text(item, "key").to_owned()),
            intake: None,
            project_id: opt_text(item, "projectId").map(str::to_owned),
            cwd: PathBuf::from(&cwd),
            inputs,
            env: resolved.env,
            variables: resolved.variables,
            timeout_ms,
            context: snapshot,
            entry: Value::Null,
            entering: Value::Null,
            answer,
            cancel: Some(context.signal.clone()),
            writes: Some(writes),
            scope,
        };
        let report = std::rc::Rc::clone(&context.report);
        let outcome = run_module(
            &launcher,
            &request,
            std::sync::Arc::clone(&supervisor.timers),
            &mut |line| report(line),
        )
        .await;
        Ok(outcome_json(outcome))
    }
}

/// `onComment`, `onAttach` and `onCreate` for one module step's run: each names the run, so a
/// check's row is made first (EO-456), then written by the backend.
struct StepWrites {
    supervisor: Weak<Supervisor>,
    /// The catalogued module's name, which signs what it says.
    module_name: String,
    /// Where a file it attaches is kept (EO-414).
    files: Rc<super::run_attachments::RunFileStore>,
    module_id: String,
    item_id: String,
    run_id: String,
    ensure_run: Option<Rc<dyn Fn() -> Outcome<()>>>,
}

impl StepWrites {
    /// The run's row made first, then `write` with the item the run is on, read again (R3: the
    /// core's own, where `call pack.modules.comment/attach` asked the backend until then).
    fn written(
        &self,
        write: impl FnOnce(&Supervisor, &super::module_answers::ModuleVoice<'_>) -> Outcome<Value>,
    ) -> ModuleWrite {
        let answered = (|| -> Result<Value, String> {
            if let Some(ensure) = &self.ensure_run {
                ensure().map_err(|Thrown(error)| error)?;
            }
            let supervisor = self
                .supervisor
                .upgrade()
                .ok_or_else(|| "EO is closing.".to_owned())?;
            let item = supervisor
                .get_item(&self.item_id)
                .map_err(|Thrown(error)| error)?
                .ok_or_else(|| format!("item {} not found", self.item_id))?;
            let voice = super::module_answers::ModuleVoice {
                module_name: &self.module_name,
                item: &item,
                run_id: &self.run_id,
            };
            write(&supervisor, &voice).map_err(|Thrown(error)| error)
        })();
        Box::pin(std::future::ready(answered))
    }
}

impl ModuleWrites for StepWrites {
    fn comment(&self, key: String, body: String) -> ModuleWrite {
        self.written(|supervisor, voice| {
            super::module_answers::post_module_comment(&supervisor.store, voice, &key, &body)
        })
    }

    fn attach(&self, paths: Value, caption: String, directory: String) -> ModuleWrite {
        let files = Rc::clone(&self.files);
        self.written(move |supervisor, voice| {
            let paths: Vec<String> = paths
                .as_array()
                .map(|paths| {
                    paths
                        .iter()
                        .map(|path| eo_js::Js::of(path).to_js_string())
                        .collect()
                })
                .unwrap_or_default();
            Ok(super::module_answers::post_module_attachment(
                &supervisor.store,
                Some(&files),
                voice,
                &paths,
                &caption,
                &directory,
            ))
        })
    }

    /// `onCreate`: asked of the record that owns the item, through the creation door, by the core
    /// (W8 LA-1, where `call pack.modules.create` asked the backend until then).
    fn create(&self, creation: Value, at_cap: bool) -> ModuleWrite {
        if let Some(ensure) = &self.ensure_run
            && let Err(Thrown(error)) = ensure()
        {
            return Box::pin(async move { Err(error) });
        }
        let supervisor = self.supervisor.upgrade();
        let module_id = self.module_id.clone();
        let module_name = self.module_name.clone();
        let item_id = self.item_id.clone();
        let run_id = self.run_id.clone();
        Box::pin(async move {
            let Some(supervisor) = supervisor else {
                return Err("EO is closing.".to_owned());
            };
            let item = supervisor
                .get_item(&item_id)
                .map_err(|Thrown(error)| error)?
                .ok_or_else(|| format!("item {item_id} not found"))?;
            let checker = creation_checker(&supervisor);
            let context = crate::core::channels::making::creation::ModuleRun {
                module_id: &module_id,
                module_name: &module_name,
                item: &item,
                run_id: Some(&run_id),
            };
            crate::core::channels::making::creation::create_item_from_module(
                &supervisor.store,
                checker.as_ref(),
                &context,
                &creation,
                at_cap,
            )
            .await
            .map_err(|Thrown(error)| error)
        })
    }
}

/// The creation door's module checks (W8 LA-1): on the module host module steps run on, reading as
/// a module step reads; none where this core has no module reads, and the door then answers as a
/// door with no host does.
pub(crate) fn creation_checker(
    supervisor: &Supervisor,
) -> Option<crate::core::jobs::entry::EntryChecker> {
    let core = supervisor.core.upgrade()?;
    let (reads, writer) = supervisor.seams.builtins.module_reads()?;
    Some(crate::core::jobs::entry::EntryChecker {
        host: supervisor.seams.builtins.module_host(),
        env: crate::core::jobs::module_host::CheckEnv {
            store: reads,
            writer,
            clock: std::sync::Arc::clone(&core.clock),
            timers: std::sync::Arc::clone(&core.timers),
        },
    })
}
