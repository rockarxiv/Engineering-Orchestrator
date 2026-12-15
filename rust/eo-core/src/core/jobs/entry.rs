//! A pipeline's `module` entry rules at a job's door (EO-736, ARCHITECTURE.md, "Entry rules"):
//! `modules/entryChecks.ts` (`withModuleEntryChecks`, `moduleEntryRefusal`, `judge`) and the
//! verdict half of `db/repos/entryRulesRepo.ts` (`moduleVerdict`, `entryCheckModule`,
//! `unfitModuleClause`).
//!
//! A door files in one synchronous transaction, and a module is a subprocess, so the door's
//! checks run first and the firing then reads their verdicts — `jobEntryVerdicts` before
//! `fireJob`, as the TypeScript's three job doors do (the scheduler's catch-up, a webhook's
//! release, a watch finding). A verdict is keyed by the arrival and by the rules and module
//! revisions it was reached under, so one whose rules or module changed while its check ran is
//! not found by the firing, which refuses saying so rather than letting the old answer stand.
//!
//! The item an entry check is shown (`ctx.item()`, `ctx.entry`, `ctx.run`, `ctx.workspace`,
//! `ctx.project`) is the item as it would enter, built as `moduleItemView` and `moduleRunContext`
//! build it; an item a job files is always one being created, so it has no id, key, comments,
//! relations or history yet. Its `git.targetBranch` is `pullRequestTargetBranch`'s answer for an
//! item with no dependencies — the base it names, else its repository's — which is every item a
//! job files.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::Jobs;
use super::context::{self, WorkspaceRow, js_number};
use super::fire::{self, FireOptions};
use super::item::{self, DataRules, ItemType, NewItem};
use super::module_host::{ModuleOutcome, node_tmpdir};
use super::readiness;
use super::rows::{self, Fallible, Job, Module, as_number, as_text, broken, one, text};
use super::run_module::{self, RunRequest};
use super::versions::json_column;

/// What each arrival's module rules said: the refusal, or `None` for "let it in".
pub type Verdicts = BTreeMap<String, Option<String>>;

/// `NOWHERE_WAITS`, `CHANGED_WHILE_RUNNING` (`entryRulesRepo.ts`).
pub(crate) const NOWHERE_WAITS: &str =
    "cannot run where this item is arriving from: nothing here waits for a module";
pub(crate) const CHANGED_WHILE_RUNNING: &str = "was asked under entry rules or a module that changed while it ran, so its answer no longer stands";

/// `NO_HOST`.
const NO_HOST: &str = "EO here has no module host to run it on";

/// `ENTRY_CHECK_PASS`, `ENTRY_CHECK_REFUSE`.
const PASS: &str = "pass";
const REFUSE: &str = "refuse";

/// The rounds a door is run before what it has is final (`MAX_ROUNDS`).
const MAX_ROUNDS: usize = 64;

/// The module a check runs (`entryCheckModule`): the version its rules pin, or the module as it
/// stands; `gone` where the pinned version is not kept.
#[derive(Debug, Clone)]
pub struct EntryModule {
    pub module: Module,
    pub gone: bool,
    /// `[updatedAt, approvedAt, archivedAt]`: what a verdict was reached under.
    revision: Value,
}

/// One arrival at a door with module rules, as the door met it.
pub struct Arrival {
    pub fingerprint: String,
    arrival_key: String,
    pub checks: Vec<Value>,
    pub modules: Vec<Option<EntryModule>>,
    pub pipeline_id: String,
    pub pipeline_name: String,
    pub input: NewItem,
    pub item_type_id: String,
    pub container: bool,
    /// The door it arrives at (`EntryDoor`): `job` for a firing, `creation` for an item filed by
    /// hand, by an agent or by a module (W8 LA-1).
    pub door: String,
    /// What a creation carries beyond a firing's item.
    pub creating: Creating,
}

/// What an item filed at the creation door carries that a job's never does (`itemAsItWouldEnter`):
/// the container it is filed under, its priority, and the Jira extension it is created with.
#[derive(Debug, Clone, Default)]
pub struct Creating {
    pub parent_id: Option<String>,
    /// `input.priority ?? 0`; `None` is 0.
    pub priority: Option<Value>,
    /// The `jira` extension as `itemAsItWouldEnter` builds it, where it is not the default.
    pub jira: Option<Value>,
}

/// `entryCheckModule(db, check)`.
pub(crate) fn entry_check_module(
    connection: &Connection,
    check: &Value,
) -> Fallible<Option<EntryModule>> {
    let id = check["module"].as_str().unwrap_or_default();
    if id.is_empty() {
        return Ok(None);
    }
    let Some(row) = one(
        connection,
        "SELECT updated_at, approved_at, archived_at FROM modules WHERE id = ?1",
        &[text(id)],
    )?
    else {
        return Ok(None);
    };
    let Some(mut module) = rows::module(connection, id)? else {
        return Ok(None);
    };
    let number = |value: &Sql| as_number(value).map_or(Value::Null, js_number);
    let mut revision = vec![number(&row[0]), number(&row[1]), number(&row[2])];
    let Some(version) = check["moduleVersion"].as_f64() else {
        return Ok(Some(EntryModule {
            module,
            gone: false,
            revision: Value::Array(revision),
        }));
    };
    let pinned = one(
        connection,
        "SELECT code, manifest, approved_at FROM module_versions WHERE module_id = ?1 AND number = ?2",
        &[text(id), rows::bind_number(version)],
    )?;
    let Some(pinned) = pinned else {
        return Ok(Some(EntryModule {
            module,
            gone: true,
            revision: Value::Array(revision),
        }));
    };
    module.code = as_text(&pinned[0]).unwrap_or_default();
    module.manifest = json_column(&pinned[1])?;
    module.approved = !matches!(pinned[2], Sql::Null);
    revision[1] = number(&pinned[2]);
    Ok(Some(EntryModule {
        module,
        gone: false,
        revision: Value::Array(revision),
    }))
}

/// `unfitModuleClause(check, module)`.
pub(crate) fn unfit_module_clause(
    check: &Value,
    module: Option<&EntryModule>,
) -> Fallible<Option<String>> {
    if check["module"].as_str().is_none_or(str::is_empty) {
        return Ok(Some("cannot run: the rule names no module".into()));
    }
    if let Some(entry) = module.filter(|entry| entry.gone) {
        let _ = entry;
        let version = check["moduleVersion"]
            .as_f64()
            .map_or_else(|| "?".to_owned(), |version| js_number(version).to_string());
        return Ok(Some(format!(
            "cannot run: the v{version} it pins is not kept any more"
        )));
    }
    let shape = module.map_or(Value::Null, |entry| {
        let module = &entry.module;
        json!({
            "id": module.id,
            "name": module.name,
            "manifest": module.manifest,
            "approvedAt": if module.approved { json!(0) } else { Value::Null },
            "archivedAt": if module.archived { json!(0) } else { Value::Null },
        })
    });
    let problem = if shape.is_null() {
        Some("is not a module this installation has".to_owned())
    } else {
        entryrules_rs::port::entry_check_module_problem(shape).map_err(broken)?
    };
    if problem.is_none() && module.is_some() {
        return Ok(None);
    }
    let subject = match (module, check["moduleVersion"].as_f64()) {
        (Some(entry), Some(version)) if !entry.module.archived => {
            format!("its v{}", js_number(version))
        }
        _ => "it".to_owned(),
    };
    Ok(Some(format!(
        "cannot run: {subject} {}",
        problem.unwrap_or_else(|| "is not a module this installation has".to_owned())
    )))
}

/// `entryRefusalSentence(pipelineName, [moduleRefusalWords(…)])` for the check at `index`.
fn refusing(arrival: &Arrival, index: usize, why: &str) -> String {
    refusing_of(
        &arrival.pipeline_name,
        &arrival.checks,
        &arrival.modules,
        index,
        why,
    )
}

/// The same, over the checks and their modules as a door met them.
pub(crate) fn refusing_of(
    pipeline_name: &str,
    checks: &[Value],
    modules: &[Option<EntryModule>],
    index: usize,
    why: &str,
) -> String {
    let check = &checks[index];
    let module = modules[index].as_ref().map(|entry| &entry.module);
    let words = item::module_refusal_words(
        &check["rules"][0],
        module,
        check["module"].as_str().unwrap_or_default(),
        why,
    );
    format!("\"{pipeline_name}\" needs these before work can enter it: {words}.")
}

/// `basisOf(checks, modules)`: the checks with their rules' words and limits, and each module's
/// revision — what a verdict was reached under.
pub(crate) fn basis_of(checks: &[Value], modules: &[Option<EntryModule>]) -> Value {
    Value::Array(
        checks
            .iter()
            .zip(modules)
            .map(|(check, module)| {
                json!({
                    "module": check["module"],
                    "moduleVersion": check["moduleVersion"],
                    "timeoutMs": check["timeoutMs"],
                    "rules": check["rules"].as_array().map(|rules| rules.iter().map(|rule| rule.get("message").cloned().unwrap_or(Value::Null)).collect::<Vec<_>>()),
                    "revision": module.as_ref().map_or(Value::Null, |entry| entry.revision.clone()),
                })
            })
            .collect(),
    )
}

/// The module rules this input meets, and what they are judged under; `None` where none apply.
pub fn arrival(
    connection: &Connection,
    input: &NewItem,
    item_type: &ItemType,
    rules: Vec<Value>,
    pipeline_name: String,
) -> Fallible<Option<Arrival>> {
    arrival_at(
        connection,
        "job",
        input,
        item_type,
        rules,
        pipeline_name,
        Creating::default(),
    )
}

/// [`arrival`] at `door`, with what a creation carries beyond a firing's item.
pub fn arrival_at(
    connection: &Connection,
    door: &str,
    input: &NewItem,
    item_type: &ItemType,
    rules: Vec<Value>,
    pipeline_name: String,
    creating: Creating,
) -> Fallible<Option<Arrival>> {
    if rules.is_empty() {
        return Ok(None);
    }
    let checks =
        entryrules_rs::port::module_entry_checks(Value::Array(rules), item_type.qualified.clone())
            .map_err(broken)?;
    let Some(checks) = checks
        .as_array()
        .filter(|checks| !checks.is_empty())
        .cloned()
    else {
        return Ok(None);
    };
    let mut modules = Vec::with_capacity(checks.len());
    for check in &checks {
        modules.push(entry_check_module(connection, check)?);
    }
    // `arrivalKeyOf`: what the item is, without what a creation mints afresh each time (its id,
    // its key and the container a plan mints again on each run).
    let mut facts = json!({
        "typeId": item_type.id,
        "title": input.title,
        "body": input.body,
        "spec": input.spec,
        "projectId": input.project_id,
        "workspaceId": input.workspace_id,
        "pipelineId": input.pipeline_id,
        "stepId": input.step_id,
        "createdBy": input.created_by,
        "git": input.git,
    });
    if door != "job" {
        facts["priority"] = creating.priority.clone().unwrap_or_else(|| json!(0));
        facts["jira"] = creating.jira.clone().unwrap_or(Value::Null);
    }
    let arrival_key = json!({
        "door": door,
        "creating": true,
        "fromStepId": null,
        "facts": facts,
    })
    .to_string();
    let basis = basis_of(&checks, &modules);
    Ok(Some(Arrival {
        fingerprint: format!("{arrival_key}\n{basis}"),
        arrival_key,
        checks,
        modules,
        pipeline_id: input.pipeline_id.clone(),
        pipeline_name,
        input: NewItem {
            type_name: input.type_name.clone(),
            title: input.title.clone(),
            body: input.body.clone(),
            spec: input.spec.clone(),
            project_id: input.project_id.clone(),
            workspace_id: input.workspace_id.clone(),
            pipeline_id: input.pipeline_id.clone(),
            step_id: input.step_id.clone(),
            created_by: input.created_by.clone(),
            git: input.git.clone(),
        },
        item_type_id: item_type.id.clone(),
        container: item_type.container,
        door: door.to_owned(),
        creating,
    }))
}

/// `moduleVerdict(db, item, creating, null)` at a door run for the last time (`final`): the
/// verdict reached for it, else a refusal saying the check could not run here.
pub fn module_verdict(arrival: &Arrival, verdicts: Option<&Verdicts>) -> Option<String> {
    // The modules as they are now: one deleted, unapproved or edited out of being an entry
    // check keeps the item out, in the listed order.
    let unfit = || -> Option<String> {
        for (index, check) in arrival.checks.iter().enumerate() {
            if let Ok(Some(why)) = unfit_module_clause(check, arrival.modules[index].as_ref()) {
                return Some(refusing(arrival, index, &why));
            }
        }
        None
    };
    let cannot_run_here = |why: &str| unfit().unwrap_or_else(|| refusing(arrival, 0, why));
    let Some(verdicts) = verdicts else {
        return Some(cannot_run_here(NOWHERE_WAITS));
    };
    if let Some(verdict) = verdicts.get(&arrival.fingerprint) {
        return verdict.clone().or_else(unfit);
    }
    let prefix = format!("{}\n", arrival.arrival_key);
    let changed = verdicts.keys().any(|key| key.starts_with(&prefix));
    Some(cannot_run_here(if changed {
        CHANGED_WHILE_RUNNING
    } else {
        NOWHERE_WAITS
    }))
}

/// `moduleVerdict` at a door being run (`atDoor`): `Some(verdict)` where the verdicts reached
/// so far answer this arrival or are all there will be (`last`), `None` where its check is still
/// to run (the door refuses it for now, and runs it).
pub fn door_verdict(arrival: &Arrival, verdicts: &Verdicts, last: bool) -> Option<Option<String>> {
    (last || verdicts.contains_key(&arrival.fingerprint))
        .then(|| module_verdict(arrival, Some(verdicts)))
}

/// `judge` where this process has no module host (`configured === null`): a module that cannot
/// judge anything says why, and every other cannot run here.
pub fn refusal_without_host(arrival: &Arrival) -> Option<String> {
    let check = arrival.checks.first()?;
    let why = match unfit_module_clause(check, arrival.modules[0].as_ref()) {
        Ok(Some(why)) => why,
        Ok(None) => format!("cannot run here: {NO_HOST}"),
        Err(error) => format!("failed: {error}"),
    };
    Some(refusing(arrival, 0, &why))
}

/// `clause(text)`: trimmed, with its closing stops and spaces dropped.
fn clause(text: &str) -> String {
    crate::ported::js_trim(text)
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_owned()
}

/// The person's name a module is told created the item (`getPerson(db, id)?.name`).
fn person_name(connection: &Connection, id: &str) -> Fallible<Value> {
    Ok(one(
        connection,
        "SELECT name FROM people WHERE id = ?1",
        &[text(id)],
    )?
    .and_then(|row| as_text(&row[0]))
    .map_or(Value::Null, Value::String))
}

/// The step an item would arrive on, as a module reads it.
fn step_view(connection: &Connection, step_id: &str) -> Fallible<Value> {
    let Some(step) = one(
        connection,
        "SELECT id, name, type, agent_id FROM pipeline_steps WHERE id = ?1",
        &[text(step_id)],
    )?
    else {
        return Ok(Value::Null);
    };
    let kind = as_text(&step[2]).unwrap_or_default();
    let agent = as_text(&step[3]).filter(|_| kind == "agent");
    let owner_role = match &agent {
        None => Value::Null,
        Some(agent) => one(
            connection,
            "SELECT role FROM agents WHERE id = ?1",
            &[text(agent)],
        )?
        .and_then(|row| as_text(&row[0]))
        .map_or(Value::Null, Value::String),
    };
    Ok(json!({
        "id": as_text(&step[0]),
        "name": as_text(&step[1]),
        "kind": kind,
        "ownerRole": owner_role,
        "agentId": agent,
    }))
}

impl Arrival {
    /// The workspace the item would carry.
    fn workspace(&self, connection: &Connection) -> Fallible<Option<WorkspaceRow>> {
        match &self.input.workspace_id {
            None => Ok(None),
            Some(id) => context::workspace_row(connection, id),
        }
    }

    /// `pullRequestTargetBranch(db, item)` for an item with no dependencies: the base it names,
    /// else its repository's; null off a repository.
    fn target_branch(&self, workspace: Option<&WorkspaceRow>) -> Value {
        let Some(workspace) = workspace.filter(|workspace| workspace.is_git()) else {
            return Value::Null;
        };
        let named = self
            .input
            .git
            .as_ref()
            .and_then(|git| git["baseBranch"].as_str());
        named
            .or_else(|| workspace.text("baseBranch"))
            .map_or(Value::Null, |branch| Value::String(branch.to_owned()))
    }

    /// `moduleItemView(db, item, targetBranch)` with `id`, `key`, `createdAt` and `updatedAt`
    /// null: the item as it would enter.
    fn entering_view(&self, connection: &Connection) -> Fallible<Value> {
        let type_row = one(
            connection,
            "SELECT slug, spec_shape FROM item_types WHERE id = ?1",
            &[text(&self.item_type_id)],
        )?;
        let (slug, fields) = match type_row {
            None => (Value::Null, Vec::new()),
            Some(row) => (
                as_text(&row[0]).map_or(Value::Null, Value::String),
                context::spec_fields(&json_column(&row[1])?),
            ),
        };
        let git = super::branch::git_extension_row(self.input.git.as_ref().unwrap_or(&Value::Null));
        let workspace = self.workspace(connection)?;
        // The container it is filed under, where that is an item here: a plan's feature is minted
        // afresh on each run of the door, and is not one once the run is taken back.
        let parent = match &self.creating.parent_id {
            None => None,
            Some(id) => crate::ported::items::module_relation(connection, id)
                .map_err(|error| broken(error.to_string()))?
                .map(|relation| (id.clone(), relation)),
        };
        // `effectiveReviewers`: its own, else its container's, else the repository's.
        let reviewers = match &workspace {
            Some(workspace) if workspace.is_git() => {
                let inherited = match &parent {
                    Some((id, _)) if git["reviewers"].is_null() => one(
                        connection,
                        "SELECT data FROM item_extensions WHERE item_id = ?1 AND extension = 'git'",
                        &[text(id)],
                    )?
                    .map(|row| json_column(&row[0]))
                    .transpose()?
                    .map_or(Value::Null, |data| {
                        crate::ported::items::git_state(Some(&data))["reviewers"].clone()
                    }),
                    _ => Value::Null,
                };
                if !git["reviewers"].is_null() {
                    git["reviewers"].clone()
                } else if !inherited.is_null() {
                    inherited
                } else {
                    workspace
                        .config
                        .get("forgeReviewers")
                        .cloned()
                        .unwrap_or_else(|| json!([]))
                }
            }
            _ => json!([]),
        };
        let mut extensions = serde_json::Map::new();
        if let Some(jira) = &self.creating.jira {
            extensions.insert("jira".into(), jira.clone());
        }
        if self.input.git.is_some() {
            extensions.insert("git".into(), git.clone());
        }
        let jira_key = self
            .creating
            .jira
            .as_ref()
            .map_or(Value::Null, |jira| jira["key"].clone());
        Ok(json!({
            "id": null,
            "key": null,
            "type": slug,
            "title": self.input.title,
            "body": self.input.body,
            "parentKey": parent.as_ref().map_or(Value::Null, |(_, relation)| relation["key"].clone()),
            "branch": git["branch"],
            "prUrl": git["pullRequest"],
            "jiraKey": jira_key,
            "createdAt": null,
            "updatedAt": null,
            "comments": [],
            "spec": self.input.spec.clone().unwrap_or_else(|| json!({})),
            "fields": fields,
            "priority": self.creating.priority.clone().unwrap_or_else(|| json!(0)),
            "heldAt": null,
            "archivedAt": null,
            "trial": false,
            "createdBy": person_name(connection, &self.input.created_by)?,
            "pipeline": context::pipeline_ref(connection, Some(&self.pipeline_id))?,
            "step": step_view(connection, &self.input.step_id)?,
            "pipelineVersion": null,
            "git": {
                "branch": git["branch"],
                "baseBranch": git["baseBranch"],
                "namedBranch": git["namedBranch"],
                "attachedAt": git["attachedAt"],
                "pullRequest": git["pullRequest"],
                "reference": git["reference"],
                "targetBranch": self.target_branch(workspace.as_ref()),
                "reviewers": git["reviewers"],
                "pullRequestReviewers": reviewers,
            },
            "extensions": extensions,
            "parent": parent.map_or(Value::Null, |(_, relation)| relation),
            "children": [],
            "dependsOn": [],
            "dependedOnBy": [],
            "attachments": [],
        }))
    }

    /// `moduleRunContext(db, { item, runId: "", workspace, now })` for the item as it would
    /// enter: on its entry step, a first attempt, from nowhere, watched by nothing yet.
    fn run_context(
        &self,
        connection: &Connection,
        cwd: &std::path::Path,
        workspace: Option<&WorkspaceRow>,
        guessed_forge: Option<&str>,
    ) -> Fallible<Value> {
        let step = one(
            connection,
            "SELECT id, name FROM pipeline_steps WHERE id = ?1",
            &[text(&self.input.step_id)],
        )?
        .map_or(
            Value::Null,
            |row| json!({ "id": as_text(&row[0]), "name": as_text(&row[1]) }),
        );
        let git = workspace
            .filter(|workspace| workspace.is_git())
            .map_or(Value::Null, |git| {
                let text = |key: &str| git.config.get(key).cloned().unwrap_or(Value::Null);
                let kind = match git.config.get("forgeKind") {
                    Some(Value::String(kind)) => Value::String(kind.clone()),
                    _ => guessed_forge.map_or(Value::Null, |kind| Value::String(kind.to_owned())),
                };
                json!({
                    "repositoryName": text("name"),
                    "mainCheckout": text("repoPath"),
                    "worktreePath": cwd.to_string_lossy(),
                    "baseBranch": text("baseBranch"),
                    "testCommand": text("testCommand"),
                    "lintCommand": text("lintCommand"),
                    "buildCommand": text("buildCommand"),
                    "forge": {
                        "kind": kind,
                        "remote": text("forgeRemote"),
                        "draft": text("forgeDraft"),
                        "opensPullRequests": text("forgeOpenPr"),
                    },
                })
            });
        Ok(json!({
            "run": {
                "step": step,
                "pipeline": context::pipeline_ref(connection, Some(&self.pipeline_id))?,
                "attempt": 1,
                "cameFrom": { "step": null, "result": null },
                "trial": false,
                "watch": null,
            },
            "workspace": {
                "kind": workspace.map_or("none", |workspace| workspace.kind.as_str()),
                "id": workspace.map(|workspace| workspace.id.clone()),
                "name": workspace.map(WorkspaceRow::label),
                "git": git,
            },
            "project": context::project_snapshot(connection, self.input.project_id.as_deref())?,
        }))
    }
}

impl Jobs {
    /// `jobEntryVerdicts(db, job, options)`: what the pipeline's module entry rules say of the
    /// item this firing would file, run before the firing. Empty where there is nothing to run.
    /// Each round reads the arrival in a transaction of its own, because reading the rules may
    /// bind the pipeline's current version, as the TypeScript's read does.
    pub(crate) async fn job_entry_verdicts(&self, job: &Job, options: &FireOptions) -> Verdicts {
        let mut verdicts = Verdicts::new();
        for _ in 0..MAX_ROUNDS {
            let met = self.write(|tx| -> Fallible<Option<Arrival>> {
                let Some(input) = fire::input_to_judge(tx.connection, job, options)? else {
                    return Ok(None);
                };
                let Ok(item_type) = item::resolve_item_type(
                    tx.connection,
                    input.project_id.as_deref(),
                    &input.type_name,
                )?
                else {
                    return Ok(None);
                };
                match item::data_rules(tx.connection, tx.ids, tx.now, &input, &item_type)? {
                    DataRules::Refused(_) => Ok(None),
                    DataRules::Pass {
                        rules,
                        pipeline_name,
                    } => arrival(tx.connection, &input, &item_type, rules, pipeline_name),
                }
            });
            let arrival = match met {
                Ok(Some(arrival)) => arrival,
                Ok(None) => return verdicts,
                Err(error) => {
                    eprintln!(
                        "[eo] the entry rules of \"{}\" could not be read: {error}",
                        job.name
                    );
                    return verdicts;
                }
            };
            if verdicts.contains_key(&arrival.fingerprint) {
                return verdicts;
            }
            let verdict = self.module_entry_refusal(&arrival).await;
            verdicts.insert(arrival.fingerprint.clone(), verdict);
        }
        verdicts
    }

    /// `jobMeetsModuleRules(db, job)`: whether the job files onto a pipeline with a `module`
    /// entry rule for what it files.
    pub(crate) fn meets_module_rules(&self, job: &Job) -> bool {
        let read = self.read(|c| -> Fallible<bool> {
            let (Some(template), Some(pipeline_id)) = (&job.template, &job.pipeline_id) else {
                return Ok(false);
            };
            let Some(pipeline) = rows::pipeline(c, pipeline_id)? else {
                return Ok(false);
            };
            let type_name = template["type"].as_str().unwrap_or_default();
            let Ok(item_type) = item::resolve_item_type(c, job.project_id.as_deref(), type_name)?
            else {
                return Ok(false);
            };
            let Some(stored) = one(
                c,
                "SELECT entry_rules FROM pipelines WHERE id = ?1",
                &[text(&pipeline.id)],
            )?
            else {
                return Ok(false);
            };
            let rules = super::versions::entry_rules_of(Some(&json_column(&stored[0])?))
                .unwrap_or_default();
            let checks =
                entryrules_rs::port::module_entry_checks(Value::Array(rules), item_type.qualified)
                    .map_err(broken)?;
            Ok(checks.as_array().is_some_and(|checks| !checks.is_empty()))
        });
        read.unwrap_or(false)
    }

    /// `moduleEntryRefusal(db, arrival)`: one run per module, in the order the rules list them,
    /// stopping at the first refusal.
    async fn module_entry_refusal(&self, arrival: &Arrival) -> Option<String> {
        self.entry_checker().refusal(arrival).await
    }

    /// What this subsystem's doors run their checks with.
    pub(crate) fn entry_checker(&self) -> EntryChecker {
        EntryChecker {
            host: self.deps.check.host(),
            env: self.check_env(),
        }
    }
}

/// What a door's module entry checks run with (`configureEntryChecks`): the module host, where
/// there is one, and the store, backend, clock and timers a run reads and waits with. One for the
/// job doors and one for the creation door of the channels (W8 LA-1).
#[derive(Clone)]
pub struct EntryChecker {
    pub host: Option<super::module_host::ModuleHost>,
    pub env: super::module_host::CheckEnv,
}

impl EntryChecker {
    fn read<T>(
        &self,
        read: impl FnOnce(&rusqlite::Connection) -> Fallible<T>,
    ) -> Result<T, String> {
        self.env.store.read(read)
    }

    /// `moduleEntryRefusal(db, arrival)`: one run per module, in the order the rules list them,
    /// stopping at the first refusal.
    pub async fn refusal(&self, arrival: &Arrival) -> Option<String> {
        for index in 0..arrival.checks.len() {
            if let Some(why) = self.judge(arrival, index).await {
                return Some(refusing(arrival, index, &why));
            }
        }
        None
    }

    /// `judge`: why one module keeps this arrival out, as a clause about it, or `None` on `pass`.
    async fn judge(&self, arrival: &Arrival, index: usize) -> Option<String> {
        let check = &arrival.checks[index];
        let entry = arrival.modules[index].as_ref();
        let unfit = unfit_module_clause(check, entry)
            .unwrap_or_else(|error| Some(format!("failed: {error}")));
        let Some(entry) = entry.filter(|_| unfit.is_none()) else {
            return Some(unfit.unwrap_or_else(|| {
                "cannot run: it is not a module this installation has".to_owned()
            }));
        };
        let module = &entry.module;
        let env = &self.env;
        let Some(host) = self.host.clone() else {
            return Some(format!("cannot run here: {NO_HOST}"));
        };
        let workspace = self.read(|c| arrival.workspace(c)).ok().flatten();
        let git = workspace.as_ref().filter(|workspace| workspace.is_git());
        let cwd = match git.and_then(|git| git.text("repoPath")) {
            Some(path) if std::path::Path::new(path).exists() => PathBuf::from(path),
            _ => node_tmpdir(),
        };
        let files = host.files_for(&module.manifest);
        let resolved = match readiness::resolve_module_run(&module.manifest, files.as_ref(), &cwd) {
            Ok(resolved) => resolved,
            Err(error) => return Some(format!("failed: {}", clause(&error))),
        };
        let problems = readiness::readiness_problems(&resolved.readiness);
        if !problems.is_empty() {
            return Some(format!("cannot run here: {}", problems.join("; ")));
        }
        let guessed = match git {
            Some(git) if !git.config.get("forgeKind").is_some_and(Value::is_string) => {
                match git.text("repoPath") {
                    Some(repo) => {
                        super::forge::guess_forge_from_remote(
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
        let views = self.read(|c| -> Fallible<(Value, Value)> {
            Ok((
                arrival.entering_view(c)?,
                arrival.run_context(c, &cwd, workspace.as_ref(), guessed)?,
            ))
        });
        let (entering, context) = match views {
            Ok(views) => views,
            Err(error) => return Some(format!("failed: {}", clause(&error))),
        };
        let timeout_ms = check["timeoutMs"]
            .as_f64()
            .unwrap_or(run_module::DEFAULT_MODULE_TIMEOUT_MS);
        let launcher = host.launcher(&env.store, &env.writer);
        let request = RunRequest {
            module,
            item_key: Some(String::new()),
            intake: None,
            project_id: arrival.input.project_id.clone(),
            cwd,
            inputs: Value::Object(Map::new()),
            env: resolved.env,
            variables: resolved.variables,
            timeout_ms: Some(timeout_ms),
            context,
            entry: json!({
                "door": arrival.door,
                "pipeline": { "id": arrival.pipeline_id, "name": arrival.pipeline_name },
                "fromStep": null,
            }),
            entering,
            answer: Value::Null,
            cancel: None,
            writes: None,
            scope: None,
        };
        let outcome =
            run_module::run_module(&launcher, &request, Arc::clone(&env.timers), &mut |_| {}).await;
        match outcome {
            ModuleOutcome::Failed {
                timed_out: true, ..
            } => Some(format!(
                "did not answer within {}",
                core_limits_rs::port::describe_duration(timeout_ms).unwrap_or_default()
            )),
            ModuleOutcome::Failed { reason, .. } => Some(format!("failed: {}", clause(&reason))),
            ModuleOutcome::Answered { result, .. } if result == PASS => None,
            ModuleOutcome::Answered { result, reason, .. } if result == REFUSE => {
                let reason = clause(reason.as_deref().unwrap_or_default());
                Some(if reason.is_empty() {
                    "refused it, without saying why".to_owned()
                } else {
                    format!("refused it: {reason}")
                })
            }
            ModuleOutcome::Answered { result, .. } => Some(format!(
                "answered \"{result}\", which is neither {PASS} nor {REFUSE}"
            )),
        }
    }
}

/// What an entry check on an item that exists asks of the running core rather than reads
/// (W8 LC-2, `modules.entryRefusal`): the branch the item's pull request would target, where
/// the store alone cannot say (the developer pack's `pullRequestTargetBranch`), and
/// `launcher.items.context` (`moduleRunContext` over the item read again).
pub trait ExistingSeams {
    /// `targetBranch(item)`: the branch, or null where it is unknown or could not be asked.
    fn target_branch<'a>(
        &'a self,
        item_id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Value> + 'a>>;
    /// `launcher.items.context({ item, runId: "", workspace })`.
    fn run_context<'a>(
        &'a self,
        item_id: &'a str,
        workspace: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + 'a>>;
}

/// One arrival of an item that exists at a door with module rules (`PendingEntryCheck` with
/// `creating: false`): a move, a decision, a run's hand-off or a record's transition.
pub struct ExistingArrival<'a> {
    pub door: &'a str,
    /// The item as it would enter (`enteringItem`: on the destination, bound to no version).
    pub item: &'a Value,
    pub from_step_id: &'a Value,
    pub checks: &'a [Value],
}

impl EntryChecker {
    /// `moduleEntryRefusal(db, { door, item, creating: false, fromStepId, checks })`: one run per
    /// module, in the order the rules list them, stopping at the first refusal (W8 LC-2, where
    /// `call pack.modules.entryRefusal` asked the backend until then).
    pub async fn existing_refusal(
        &self,
        arrival: &ExistingArrival<'_>,
        seams: &dyn ExistingSeams,
    ) -> Result<Option<String>, String> {
        let item = arrival.item;
        let Some(pipeline_id) = item["pipelineId"].as_str() else {
            return Ok(None);
        };
        let type_id = item["typeId"].as_str().unwrap_or_default();
        let typed = self.read(|c| {
            one(
                c,
                "SELECT 1 FROM item_types WHERE id = ?1",
                &[text(type_id)],
            )
        })?;
        if typed.is_none() || arrival.checks.is_empty() {
            return Ok(None);
        }
        let pipeline_name = self
            .read(|c| rows::pipeline(c, pipeline_id))?
            .map_or_else(|| "This pipeline".to_owned(), |pipeline| pipeline.name);
        let mut modules = Vec::with_capacity(arrival.checks.len());
        for check in arrival.checks {
            modules.push(self.read(|c| entry_check_module(c, check))?);
        }
        for index in 0..arrival.checks.len() {
            let why = self
                .judge_existing(arrival, &modules, index, pipeline_id, &pipeline_name, seams)
                .await;
            if let Some(why) = why {
                return Ok(Some(refusing_of(
                    &pipeline_name,
                    arrival.checks,
                    &modules,
                    index,
                    &why,
                )));
            }
        }
        Ok(None)
    }

    /// `judge` for an item that exists: why one module keeps it out, or `None` on `pass`.
    async fn judge_existing(
        &self,
        arrival: &ExistingArrival<'_>,
        modules: &[Option<EntryModule>],
        index: usize,
        pipeline_id: &str,
        pipeline_name: &str,
        seams: &dyn ExistingSeams,
    ) -> Option<String> {
        let check = &arrival.checks[index];
        let entry = modules[index].as_ref();
        let unfit = unfit_module_clause(check, entry)
            .unwrap_or_else(|error| Some(format!("failed: {error}")));
        let Some(entry) = entry.filter(|_| unfit.is_none()) else {
            return Some(unfit.unwrap_or_else(|| {
                "cannot run: it is not a module this installation has".to_owned()
            }));
        };
        let module = &entry.module;
        let Some(host) = self.host.clone() else {
            return Some(format!("cannot run here: {NO_HOST}"));
        };
        let item = arrival.item;
        let workspace = match item["workspaceId"].as_str() {
            None => None,
            Some(id) => self.read(|c| context::workspace_row(c, id)).ok().flatten(),
        };
        let git = workspace.as_ref().filter(|workspace| workspace.is_git());
        // The repository's own checkout where there is one: an entry check only reads, and the
        // item has no worktree before it is let in.
        let cwd = match git.and_then(|git| git.text("repoPath")) {
            Some(path) if std::path::Path::new(path).exists() => PathBuf::from(path),
            _ => node_tmpdir(),
        };
        let files = host.files_for(&module.manifest);
        let resolved = match readiness::resolve_module_run(&module.manifest, files.as_ref(), &cwd) {
            Ok(resolved) => resolved,
            Err(error) => return Some(format!("failed: {}", clause(&error))),
        };
        let problems = readiness::readiness_problems(&resolved.readiness);
        if !problems.is_empty() {
            return Some(format!("cannot run here: {}", problems.join("; ")));
        }
        let item_id = item["id"].as_str().unwrap_or_default();
        let key = item["key"].as_str().unwrap_or_default();
        // `moduleItemView(db, item, targetBranch)`: the item as the store holds it, on the
        // destination and bound to no version yet, as `enteringItem` puts it.
        let extras = self.read(|c| super::reads::pull_request_extras(c, item_id));
        let entering = match extras {
            Err(error) => return Some(format!("failed: {}", clause(&error))),
            Ok((target, reviewers)) => {
                let target = match target {
                    Some(target) => target,
                    None => seams.target_branch(item_id).await,
                };
                let to_step = item["stepId"].as_str().map(str::to_owned);
                self.read(|c| -> Fallible<Value> {
                    let view = crate::ported::items::module_item_view(c, key, |_, _| {
                        Ok(crate::ported::items::ModuleItemExtras {
                            target_branch: target.clone(),
                            pull_request_reviewers: reviewers.clone(),
                        })
                    })
                    .map_err(|error| broken(error.to_string()))?;
                    let Some(mut view) = view else {
                        return Ok(Value::Null);
                    };
                    view["pipeline"] = context::pipeline_ref(c, Some(pipeline_id))?;
                    view["step"] = match &to_step {
                        Some(step) => step_view(c, step)?,
                        None => Value::Null,
                    };
                    view["pipelineVersion"] = Value::Null;
                    Ok(view)
                })
            }
        };
        let entering = match entering {
            Ok(entering) => entering,
            Err(error) => return Some(format!("failed: {}", clause(&error))),
        };
        let from_step = match arrival.from_step_id.as_str() {
            None => Value::Null,
            Some(from) => {
                let name = self
                    .read(|c| {
                        one(
                            c,
                            "SELECT name FROM pipeline_steps WHERE id = ?1",
                            &[text(from)],
                        )
                    })
                    .ok()
                    .flatten()
                    .and_then(|row| as_text(&row[0]))
                    .map_or(Value::Null, Value::String);
                json!({ "id": from, "name": name })
            }
        };
        let context = seams
            .run_context(
                item_id,
                json!({
                    "cwd": cwd.to_string_lossy(),
                    "kind": workspace.as_ref().map_or("none", |workspace| workspace.kind.as_str()),
                    "workspaceId": workspace.as_ref().map(|workspace| workspace.id.clone()),
                }),
            )
            .await;
        let context = match context {
            Ok(context) => context,
            Err(error) => return Some(format!("failed: {}", clause(&error))),
        };
        let timeout_ms = check["timeoutMs"]
            .as_f64()
            .unwrap_or(run_module::DEFAULT_MODULE_TIMEOUT_MS);
        let env = &self.env;
        let launcher = host.launcher(&env.store, &env.writer);
        let request = RunRequest {
            module,
            item_key: Some(key.to_owned()),
            intake: None,
            project_id: item["projectId"].as_str().map(str::to_owned),
            cwd,
            inputs: Value::Object(Map::new()),
            env: resolved.env,
            variables: resolved.variables,
            timeout_ms: Some(timeout_ms),
            context,
            entry: json!({
                "door": arrival.door,
                "pipeline": { "id": pipeline_id, "name": pipeline_name },
                "fromStep": from_step,
            }),
            entering,
            answer: Value::Null,
            cancel: None,
            writes: None,
            scope: None,
        };
        let outcome =
            run_module::run_module(&launcher, &request, Arc::clone(&env.timers), &mut |_| {}).await;
        verdict_of(outcome, timeout_ms)
    }
}

/// What a check's run came to, as `judge` words it.
fn verdict_of(outcome: ModuleOutcome, timeout_ms: f64) -> Option<String> {
    match outcome {
        ModuleOutcome::Failed {
            timed_out: true, ..
        } => Some(format!(
            "did not answer within {}",
            core_limits_rs::port::describe_duration(timeout_ms).unwrap_or_default()
        )),
        ModuleOutcome::Failed { reason, .. } => Some(format!("failed: {}", clause(&reason))),
        ModuleOutcome::Answered { result, .. } if result == PASS => None,
        ModuleOutcome::Answered { result, reason, .. } if result == REFUSE => {
            let reason = clause(reason.as_deref().unwrap_or_default());
            Some(if reason.is_empty() {
                "refused it, without saying why".to_owned()
            } else {
                format!("refused it: {reason}")
            })
        }
        ModuleOutcome::Answered { result, .. } => Some(format!(
            "answered \"{result}\", which is neither {PASS} nor {REFUSE}"
        )),
    }
}
