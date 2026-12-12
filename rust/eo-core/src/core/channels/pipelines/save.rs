//! `savePipeline` and `validatePipelineCommand` (`ipc/configCommands.ts`): `pipeline:save` and
//! `pipeline:validate` on the core's store (W8 C4a), and a trial's save (`judgeActionsOnly`,
//! EO-832), which [`crate::core::trials::save`] makes through the same function.
//!
//! The graph is judged as a publish judges it — the steps and routes as `toDomainSteps` and
//! `toDomainRoutes` read them, the traversal limits, the validator over `validationInput` for the
//! project being edited in (B2's [`judge_graph`]), and the workspaces of another project — and
//! written with B2's `replacePipelineGraph`, the definitions it carries in the same transaction.
//! The steps go through `replacePipelineGraph` and nothing else: no item's `stepId` is written
//! here (invariant 1), and the graph is the rows it is handed (invariant 7).
//!
//! A module entry rule is judged here as `moduleRulesUnrunnableHere` judges it (W8 LA-2): no
//! module host in this process, or a binary its pinned version needs that is not on the search
//! path, refuses the save. One thing is the backend's still, and a save that reaches it is handed
//! back whole ([`Saved::HandBack`]): definitions the core cannot vouch for
//! (`withProposedActions`, where ajv would have to say whether their fields compile) — and a
//! module rule where the caller cannot say whether this process runs modules
//! ([`SaveOptions::module_host`] `None`, a trial's save).

use std::cell::RefCell;

use serde_json::{Map, Value, json};

use crate::core::boot::templates::graph::{
    GraphOptions, Holding, pin_entry_rules, replace_pipeline_graph_filing,
    unreachable_retired_steps,
};
use crate::core::boot::templates::judge::{Judged, Judgement, judge_graph};
use crate::core::repo::pipelines::{get_step, list_routes_for_pipeline, list_steps_for_pipeline};
use crate::core::repo::versions::{pipeline_version_by_number, version_snapshot};
use crate::core::store::sql::{all, bound, first, js, text};
use crate::core::store::{Outcome, Store, Thrown, refuse};

thread_local! {
    /// Whether this process runs modules, as the channels installed on this thread were told
    /// (`Channels::with_module_host`); `None` where none were.
    static MODULE_HOST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The channels on this thread are told whether this process runs modules (W8 LC-1), so a save
/// made beside them — a trial's, the assistant's publishes — judges a module entry rule as
/// `pipeline:save` does rather than handing it back.
pub fn set_installed_module_host(host: Option<bool>) {
    MODULE_HOST.with(|held| held.set(host));
}

/// What [`set_installed_module_host`] was told on this thread.
pub fn installed_module_host() -> Option<bool> {
    MODULE_HOST.with(std::cell::Cell::get)
}

/// What a save is told beyond its payload.
#[derive(Default)]
pub struct SaveOptions {
    /// `options.createdBy`: who the version is filed under; `None` is this machine's person.
    pub created_by: Option<Value>,
    /// `options.judgeActionsOnly` (EO-832): a trial's save, which judges with the definitions
    /// and writes none.
    pub judge_actions_only: bool,
    /// Whether this process runs modules (`configured !== null` in `modules/entryChecks.ts`),
    /// which a module entry rule is judged by (W8 LA-2); `None` hands a save naming a catalogued
    /// module back to the backend.
    pub module_host: Option<bool>,
}

/// What a save answers: `IpcResponse<"pipeline:save">`, or the part of the backend it needs,
/// named.
pub enum Saved {
    Answer(Value),
    HandBack(&'static str),
}

fn given<'v>(step: &'v Map<String, Value>, key: &str) -> Option<&'v Value> {
    step.get(key)
        .filter(|value| !crate::core::unported::is_undefined(value))
}

/// `settledWatch(watch)`: `neverGivesUp` kept only where it is true.
fn settled_watch(watch: &Value) -> Value {
    let Value::Object(fields) = watch else {
        return watch.clone();
    };
    let mut settled = fields.clone();
    let never = settled.shift_remove("neverGivesUp");
    if never == Some(Value::Bool(true)) {
        settled.insert("neverGivesUp".into(), Value::Bool(true));
    }
    Value::Object(settled)
}

/// `watchFor` and `briefFor`: what the caller sent, `null` included, or the step's own row's.
fn kept(
    connection: &rusqlite::Connection,
    pipeline_id: &str,
    step: &Map<String, Value>,
    key: &str,
) -> rusqlite::Result<Value> {
    if let Some(sent) = given(step, key) {
        return Ok(match (key, sent) {
            (_, Value::Null) => Value::Null,
            ("watch", watch) => settled_watch(watch),
            ("brief", Value::Array(parts)) if parts.is_empty() => Value::Null,
            (_, sent) => sent.clone(),
        });
    }
    let id = step.get("id").and_then(Value::as_str).unwrap_or_default();
    Ok(match get_step(connection, id)? {
        Some(stored) if stored["pipelineId"] == pipeline_id => stored[key].clone(),
        _ => Value::Null,
    })
}

/// `defaultModuleVersion`'s pin of a module step (`stepModuleVersion`).
fn step_module_version(
    connection: &rusqlite::Connection,
    step: &Map<String, Value>,
) -> rusqlite::Result<Value> {
    if step.get("type").and_then(Value::as_str) != Some("module") {
        return Ok(Value::Null);
    }
    let Some(Value::String(module)) = step.get("entryAction") else {
        return Ok(Value::Null);
    };
    if let Some(pinned) = given(step, "moduleVersion").filter(|pinned| !pinned.is_null()) {
        return Ok(pinned.clone());
    }
    let rows = all(
        connection,
        "SELECT number, approved_at FROM module_versions WHERE module_id = ?1 ORDER BY number ASC",
        &[bound(module)],
    )?;
    let chosen = rows
        .iter()
        .rev()
        .find(|row| row[1] != rusqlite::types::Value::Null)
        .or_else(|| rows.last());
    Ok(chosen.map_or(Value::Null, |row| js(&row[0])))
}

/// `toDomainSteps(db, pipelineId, steps)` short of the owners, which `forWriting` drops: a field
/// the caller left out stays out, as the object's `undefined` does.
fn domain_steps(
    connection: &rusqlite::Connection,
    pipeline_id: &str,
    steps: &[Value],
) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let mut domain = Vec::with_capacity(steps.len());
    for step in steps {
        let fields = step.as_object().cloned().unwrap_or_default();
        let mut out = Map::new();
        let copy = |out: &mut Map<String, Value>, key: &str| {
            if let Some(value) = given(&fields, key) {
                out.insert(key.into(), value.clone());
            }
        };
        copy(&mut out, "id");
        out.insert("pipelineId".into(), json!(pipeline_id));
        for key in ["position", "name", "type"] {
            copy(&mut out, key);
        }
        let agent = if fields.get("type").and_then(Value::as_str) == Some("agent") {
            given(&fields, "agentId").cloned()
        } else {
            Some(Value::Null)
        };
        if let Some(agent) = agent {
            out.insert("agentId".into(), agent);
        }
        for key in [
            "entryAction",
            "instructionsSummary",
            "isTerminal",
            "planMode",
            "workspaceMode",
            "workspaceId",
            "inputs",
            "timeoutMs",
        ] {
            copy(&mut out, key);
        }
        out.insert(
            "watch".into(),
            kept(connection, pipeline_id, &fields, "watch")?,
        );
        out.insert(
            "brief".into(),
            kept(connection, pipeline_id, &fields, "brief")?,
        );
        out.insert("offBoard".into(), Value::Bool(false));
        copy(&mut out, "results");
        out.insert(
            "moduleVersion".into(),
            step_module_version(connection, &fields)?,
        );
        domain.push(out);
    }
    Ok(domain)
}

/// `toDomainRoutes(db, pipelineId, routes)`: a limit left out keeps the stored route's.
fn domain_routes(
    connection: &rusqlite::Connection,
    pipeline_id: &str,
    routes: &[Value],
) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let stored = list_routes_for_pipeline(connection, pipeline_id)?;
    Ok(routes
        .iter()
        .map(|route| {
            let fields = route.as_object().cloned().unwrap_or_default();
            let mut out = Map::new();
            if let Some(value) = given(&fields, "id") {
                out.insert("id".into(), value.clone());
            }
            out.insert("pipelineId".into(), json!(pipeline_id));
            for key in [
                "fromStepId",
                "resultKey",
                "label",
                "tone",
                "target",
                "position",
            ] {
                if let Some(value) = given(&fields, key) {
                    out.insert(key.into(), value.clone());
                }
            }
            let limit = match given(&fields, "traversalLimit") {
                Some(limit) => limit.clone(),
                None => stored
                    .iter()
                    .find(|held| {
                        held["fromStepId"] == fields["fromStepId"]
                            && held["resultKey"] == fields["resultKey"]
                    })
                    .map_or(Value::Null, |held| held["traversalLimit"].clone()),
            };
            out.insert("traversalLimit".into(), limit);
            out
        })
        .collect())
}

/// `traversalLimitProblems(routes)` (EO-921).
fn traversal_limit_problems(routes: &[Map<String, Value>]) -> Vec<Value> {
    let routes: Vec<Value> = routes.iter().cloned().map(Value::Object).collect();
    crate::core::roles::pipeline_judgements::traversal_limit_problems(&routes)
}

fn error(state_id: Value, message: String) -> Value {
    json!({ "severity": "error", "stateId": state_id, "message": message })
}

/// `registryWith(db, actions)`: the roles' definitions with the proposals laid over them, and
/// the problems of any the save would refuse; `None` where the core cannot vouch for them.
fn registry_with(store: &Store, actions: &[Value]) -> Outcome<Option<(Value, Vec<Value>)>> {
    let answer = store.read(|connection| {
        crate::ported::agents_writes::with_proposed_actions(connection, actions).map_err(refuse)
    })?;
    let Some(answer) = answer else {
        return Ok(None);
    };
    let refused = answer["problems"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|message| {
            error(
                Value::Null,
                format!(
                    "The action definition cannot be saved — {}",
                    message.as_str().unwrap_or_default()
                ),
            )
        })
        .collect();
    Ok(Some((answer["roleActions"].clone(), refused)))
}

/// `proposedActionsLocked(db, actions)` (EO-426): the refusal of a publish carrying definitions
/// where the agents section is the organisation's.
fn proposed_actions_locked(store: &Store, actions: &[Value]) -> Outcome<Option<Value>> {
    if actions.is_empty() {
        return Ok(None);
    }
    let lock = crate::core::door::section_lock_for(store, "roleActions:save", None)?;
    if lock.is_null() {
        return Ok(None);
    }
    let by = match &lock["publishedBy"] {
        Value::Null => String::new(),
        name => format!(
            " {} published it.",
            crate::core::memory::js::to_string(name)
        ),
    };
    let one = actions.len() == 1;
    let named: Vec<String> = actions
        .iter()
        .map(|entry| {
            format!(
                "{}'s \"{}\"",
                entry["role"].as_str().unwrap_or_default(),
                entry["action"].as_str().unwrap_or_default()
            )
        })
        .collect();
    let (some, them) = if one {
        ("an action definition", "definition")
    } else {
        ("action definitions", "definitions")
    };
    Ok(Some(error(
        Value::Null,
        format!(
            "The {} section is managed by your organisation.{by} This pipeline comes with {some} ({}), and a role's actions are part of that section — so nothing was published: neither the {them} nor the pipeline. An administrator can add the {them}; the pipeline can be published once they exist.",
            lock["section"].as_str().unwrap_or_default(),
            named.join(", "),
        ),
    )))
}

/// `moduleRulesUnrunnableHere(db, rules)` (EO-736): why this installation could not run the
/// module rules being published, a sentence a module — no module host (`host` false), or a
/// binary the pinned version needs that is not on the search path here (EO-770).
pub fn module_rules_unrunnable_here(
    store: &Store,
    rules: &[Value],
    host: bool,
) -> Outcome<Vec<String>> {
    // One per module and pinned version, in the order each was first named.
    let mut pins: Vec<(String, Value)> = Vec::new();
    for rule in rules {
        let Some(module) = rule.get("module").and_then(Value::as_str) else {
            continue;
        };
        if rule["kind"] != "module" {
            continue;
        }
        let version = crate::core::memory::js::to_string(
            rule.get("moduleVersion")
                .filter(|version| !version.is_null())
                .unwrap_or(&json!("")),
        );
        let key = format!("{module}\u{0}{version}");
        match pins.iter_mut().find(|(held, _)| *held == key) {
            Some((_, held)) => *held = rule.clone(),
            None => pins.push((key, rule.clone())),
        }
    }
    let mut problems = Vec::new();
    for (_, rule) in &pins {
        let found = store.read(|connection| {
            crate::core::jobs::entry::entry_check_module(connection, rule)
                .map_err(|error| refuse(error.to_string()))
        })?;
        let Some(found) = found else {
            continue;
        };
        let name = &found.module.name;
        if !host {
            problems.push(format!(
                "The entry rule runs \"{name}\", which this record cannot run: EO here has no module host to run it on."
            ));
            continue;
        }
        let directories = eo_process::search_path::search_directories(
            &eo_process::search_path::SearchPathOptions::default(),
        );
        let missing: Vec<String> = found.module.manifest["needs"]["bin"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|bin| !crate::core::jobs::readiness::launchable_from(bin, &directories, None))
            .map(str::to_owned)
            .collect();
        if !missing.is_empty() {
            problems.push(format!(
                "The entry rule runs \"{name}\", which this record cannot run: {} {} not installed here.",
                missing.join(", "),
                if missing.len() == 1 { "is" } else { "are" }
            ));
        }
    }
    Ok(problems)
}

/// Whether a module rule names a module this installation catalogues, which
/// [`module_rules_unrunnable_here`] has something to say about.
fn module_rules_named(store: &Store, rules: &[Value]) -> Outcome<bool> {
    for rule in rules {
        let Some(module) = rule.get("module").and_then(Value::as_str) else {
            continue;
        };
        if rule["kind"] != "module" {
            continue;
        }
        let catalogued = store.read(|connection| {
            first(
                connection,
                "SELECT id FROM modules WHERE modules.id = ?1",
                &[bound(module)],
            )
        })?;
        if catalogued.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A graph judged as `validationInput` judges it, with the definitions laid over the roles'.
struct Judging<'a> {
    pipeline_id: &'a str,
    steps: &'a [Map<String, Value>],
    routes: &'a [Map<String, Value>],
    entry_step_id: &'a Value,
    entry_rules: Option<Vec<Value>>,
    role_actions: Value,
    active: &'a Value,
}

fn judge(store: &Store, judging: Judging<'_>) -> Outcome<Judgement> {
    // The validator keeps the full row: the owners `forWriting` drops are null for it.
    let steps: Vec<Value> = judging
        .steps
        .iter()
        .map(|step| {
            let mut judged = step.clone();
            judged.insert("ownerPersonId".into(), Value::Null);
            judged.insert("ownerGroupId".into(), Value::Null);
            Value::Object(judged)
        })
        .collect();
    let routes: Vec<Value> = judging.routes.iter().cloned().map(Value::Object).collect();
    judge_graph(
        store,
        judging.pipeline_id,
        &steps,
        &routes,
        judging.entry_step_id,
        &Vec::new(),
        &Judged {
            role_actions: Some(judging.role_actions),
            editing: Some(judging.active.clone()),
            entry_rules: judging.entry_rules,
        },
    )
}

/// `WorkflowProblemSchema`: its keys in its order, any other dropped.
fn held_problem(problem: &Value) -> Value {
    let mut held = Map::new();
    for key in ["severity", "stateId", "resultKey", "message", "holdsItems"] {
        if let Some(value) = problem.get(key) {
            held.insert(key.into(), value.clone());
        }
    }
    Value::Object(held)
}

fn refused_answer(problems: &[Value]) -> Value {
    json!({
        "saved": false,
        "problems": problems.iter().map(held_problem).collect::<Vec<_>>(),
        "version": null,
        "watchTurnedOff": [],
    })
}

fn has_blocking_problem(problems: &[Value]) -> bool {
    problems
        .iter()
        .any(|problem| problem["severity"] == "error")
}

/// `restoredOwners(db, pipelineId, number, steps)` (EO-359): who each human step of the version
/// waited on, by step id — `None` where the pipeline no longer keeps that version.
fn restored_owners(
    connection: &rusqlite::Connection,
    pipeline_id: &str,
    number: &Value,
    steps: &[Map<String, Value>],
) -> rusqlite::Result<Option<Vec<(Value, Value, Value)>>> {
    let snapshot = match pipeline_version_by_number(connection, pipeline_id, number)? {
        Some(version) => version_snapshot(connection, version["id"].as_str().unwrap_or_default())?,
        None => None,
    };
    let Some(snapshot) = snapshot else {
        return Ok(None);
    };
    let human: Vec<&Value> = steps
        .iter()
        .filter(|step| step.get("type").and_then(Value::as_str) == Some("user"))
        .filter_map(|step| step.get("id"))
        .collect();
    let exists = |table: &str, id: &Value| -> rusqlite::Result<bool> {
        Ok(match id.as_str() {
            Some(id) => first(
                connection,
                &format!("SELECT id FROM {table} WHERE {table}.id = ?1"),
                &[bound(id)],
            )?
            .is_some(),
            None => false,
        })
    };
    let mut owners: Vec<(Value, Value, Value)> = Vec::new();
    for step in snapshot["steps"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        if step["type"] != "user" || !human.contains(&&step["id"]) {
            continue;
        }
        let person = &step["ownerPersonId"];
        let person_id = if !person.is_null() && exists("people", person)? {
            person.clone()
        } else {
            Value::Null
        };
        let group = &step["ownerGroupId"];
        let group_id = if person_id.is_null() && !group.is_null() && exists("groups", group)? {
            group.clone()
        } else {
            Value::Null
        };
        // `owners.set(step.id, …)`: a later step of the same id keeps the first one's place.
        match owners.iter_mut().find(|(id, _, _)| *id == step["id"]) {
            Some(entry) => *entry = (step["id"].clone(), person_id, group_id),
            None => owners.push((step["id"].clone(), person_id, group_id)),
        }
    }
    Ok(Some(owners))
}

/// `watchTurnedOff(before, after)` (EO-506).
fn watch_turned_off(before: &[Value], after: &[Map<String, Value>]) -> Vec<Value> {
    after
        .iter()
        .filter(|step| step.get("watch").is_none_or(Value::is_null))
        .filter(|step| {
            before
                .iter()
                .rev()
                .find(|was| Some(&was["id"]) == step.get("id"))
                .is_some_and(|was| !was["watch"].is_null())
        })
        .map(|step| json!({ "stepId": step.get("id"), "name": step.get("name") }))
        .collect()
}

/// `unreachableRetiredSteps(db, pipelineId)`.
fn unreachable_retired(
    connection: &rusqlite::Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Vec<String>> {
    let retired: Vec<String> = all(
        connection,
        "SELECT id FROM pipeline_steps WHERE pipeline_steps.pipeline_id = ?1 AND pipeline_steps.retired_version IS NOT NULL \
         ORDER BY pipeline_steps.position ASC",
        &[bound(pipeline_id)],
    )?
    .iter()
    .filter_map(|row| text(&row[0]))
    .collect();
    unreachable_retired_steps(connection, &retired)
}

fn list(input: &Value, key: &str) -> Vec<Value> {
    input
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// `savePipeline(db, engine, input, onStepsRemoved, options)`, `input` as the contract parsed it
/// and `active` the project being edited in (`activeProjectId(db)`). The engine is told by the
/// caller where the answer says it saved; `removed` is handed the retired steps nothing can
/// reach any more, for their secrets to go (`onStepsRemoved`), where the caller asks.
pub fn save_pipeline(
    store: &Store,
    active: &Value,
    input: &Value,
    options: &SaveOptions,
    removed: Option<&dyn Fn(Vec<String>)>,
) -> Outcome<Saved> {
    let pipeline_id = input["pipelineId"].as_str().unwrap_or_default();
    let steps =
        store.read(|connection| domain_steps(connection, pipeline_id, &list(input, "steps")))?;
    let routes =
        store.read(|connection| domain_routes(connection, pipeline_id, &list(input, "routes")))?;
    let actions = list(input, "actions");
    let written_actions: &[Value] = if options.judge_actions_only {
        &[]
    } else {
        &actions
    };

    if let Some(locked) = proposed_actions_locked(store, written_actions)? {
        return Ok(Saved::Answer(refused_answer(&[locked])));
    }

    // A restored version brings its entry rules back with it (EO-610).
    let restored_from = input.get("restoredFrom").filter(|number| !number.is_null());
    let told: Option<Vec<Value>> = match input.get("entryRules") {
        Some(Value::Array(rules)) => Some(rules.clone()),
        _ => match restored_from {
            None => None,
            Some(number) => store.read(|connection| {
                Ok(
                    match pipeline_version_by_number(connection, pipeline_id, number)? {
                        Some(version) => version_snapshot(
                            connection,
                            version["id"].as_str().unwrap_or_default(),
                        )?
                        .and_then(|snapshot| snapshot["entryRules"].as_array().cloned()),
                        None => None,
                    },
                )
            })?,
        },
    };
    let entry_rules = match told {
        None => None,
        Some(rules) => Some(store.read(|connection| pin_entry_rules(connection, &rules))?),
    };

    let Some((role_actions, refused)) = registry_with(store, &actions)? else {
        return Ok(Saved::HandBack("withProposedActions"));
    };
    let entry_step_id = input.get("entryStepId").cloned().unwrap_or(Value::Null);
    let judgement = judge(
        store,
        Judging {
            pipeline_id,
            steps: &steps,
            routes: &routes,
            entry_step_id: &entry_step_id,
            entry_rules: entry_rules.clone(),
            role_actions,
            active,
        },
    )?;
    let unrunnable = match options.module_host {
        Some(host) => {
            module_rules_unrunnable_here(store, entry_rules.as_deref().unwrap_or_default(), host)?
        }
        // Whether this process runs modules is not the caller's to say: the backend's.
        None if module_rules_named(store, entry_rules.as_deref().unwrap_or_default())? => {
            return Ok(Saved::HandBack("moduleRulesUnrunnableHere"));
        }
        None => Vec::new(),
    };
    let mut problems = refused;
    problems.extend(traversal_limit_problems(&routes));
    problems.extend(judgement.problems);
    problems.extend(
        unrunnable
            .into_iter()
            .map(|message| error(Value::Null, message)),
    );
    problems.extend(judgement.foreign);
    if has_blocking_problem(&problems) {
        return Ok(Saved::Answer(refused_answer(&problems)));
    }

    let restored = match restored_from {
        None => Vec::new(),
        Some(number) => {
            match store
                .read(|connection| restored_owners(connection, pipeline_id, number, &steps))?
            {
                Some(owners) => owners,
                None => {
                    problems.push(error(
                        Value::Null,
                        format!(
                            "v{} is no longer kept, so who its steps waited on cannot be restored with it. Cancel, and restore a version History still lists.",
                            crate::core::memory::js::to_string(number)
                        ),
                    ));
                    return Ok(Saved::Answer(refused_answer(&problems)));
                }
            }
        }
    };

    // Off-dashboard steps are not on the wire and survive the save, their owners where they are.
    let before = store.read(|connection| list_steps_for_pipeline(connection, pipeline_id))?;
    let mut written: Vec<Map<String, Value>> = steps.clone();
    written.extend(
        before
            .iter()
            .filter(|step| step["offBoard"] == Value::Bool(true))
            .filter_map(|step| match step {
                Value::Object(fields) => {
                    let mut fields = fields.clone();
                    fields.shift_remove("ownerPersonId");
                    fields.shift_remove("ownerGroupId");
                    Some(fields)
                }
                _ => None,
            }),
    );
    for step in &mut written {
        let owner = step
            .get("id")
            .and_then(|id| restored.iter().find(|(known, _, _)| known == id));
        if let Some((_, person, group)) = owner {
            step.insert("pipelineId".into(), json!(pipeline_id));
            step.insert("ownerPersonId".into(), person.clone());
            step.insert("ownerGroupId".into(), group.clone());
        } else {
            step.insert("pipelineId".into(), json!(pipeline_id));
        }
    }

    let created_by = match &options.created_by {
        Some(Value::String(by)) => Some(by.clone()),
        Some(_) => None,
        None => Some(store.read(crate::core::channels::identity::people::signed_in_person_id)?),
    };
    let diverged =
        store.read(|connection| super::suggestions::is_diverged(connection, pipeline_id))?;
    let graph = GraphOptions {
        entry_step_id: Some(entry_step_id.clone()),
        entry_rules,
        created_by,
        ..GraphOptions::default()
    };
    let writer = std::sync::Arc::clone(store.writer());
    let now = writer.now();
    let holding_problems =
        |holding: &[Holding]| holding.iter().map(Holding::problem).collect::<Vec<_>>();

    // Definitions first, inside one transaction with the graph: a definition the save refuses,
    // or a graph the repository will not replace, takes back the other half.
    let rolled_back: RefCell<Option<Vec<Value>>> = RefCell::new(None);
    let replaced = store.write(|connection| {
        for action in written_actions {
            let saved = crate::ported::agents_writes::save_proposed_definition(
                connection,
                writer.as_ref(),
                action,
                now,
            )?;
            match saved {
                Some(Ok(())) => {}
                Some(Err(messages)) => {
                    *rolled_back.borrow_mut() = Some(
                        messages
                            .iter()
                            .map(|message| {
                                error(
                                    Value::Null,
                                    format!(
                                        "The action definition cannot be saved — {}'s \"{}\": {message}",
                                        action["role"].as_str().unwrap_or_default(),
                                        action["action"].as_str().unwrap_or_default(),
                                    ),
                                )
                            })
                            .collect(),
                    );
                    return Err(refuse("publish refused"));
                }
                None => return Err(refuse("a definition zod would not have parsed")),
            }
        }
        let graph = replace_pipeline_graph_filing(
            connection,
            &writer,
            pipeline_id,
            &written,
            &routes,
            &graph,
            !diverged,
        )?;
        if let Err(holding) = &graph
            && !written_actions.is_empty()
        {
            *rolled_back.borrow_mut() = Some(holding_problems(holding));
            return Err(refuse("publish refused"));
        }
        Ok(graph)
    });
    if let Some(problems) = rolled_back.into_inner() {
        return Ok(Saved::Answer(refused_answer(&problems)));
    }
    let version = match replaced? {
        Ok(version) => version,
        Err(holding) => return Ok(Saved::Answer(refused_answer(&holding_problems(&holding)))),
    };

    if let Some(removed) = removed {
        let unreachable = store.read(|connection| unreachable_retired(connection, pipeline_id))?;
        if !unreachable.is_empty() {
            removed(unreachable);
        }
    }
    let turned_off = watch_turned_off(&before, &steps);
    Ok(Saved::Answer(json!({
        "saved": true,
        "problems": problems.iter().map(held_problem).collect::<Vec<_>>(),
        "version": version,
        "watchTurnedOff": turned_off,
    })))
}

/// `validatePipelineCommand(db, input)`: what a save of this graph would be refused for, and
/// what each step reaches outside EO (EO-584); `None` where the core cannot vouch for the
/// definitions it carries.
pub fn validate_pipeline(store: &Store, active: &Value, input: &Value) -> Outcome<Option<Value>> {
    let pipeline_id = input["pipelineId"].as_str().unwrap_or_default();
    let steps =
        store.read(|connection| domain_steps(connection, pipeline_id, &list(input, "steps")))?;
    let routes =
        store.read(|connection| domain_routes(connection, pipeline_id, &list(input, "routes")))?;
    let Some((role_actions, refused)) = registry_with(store, &list(input, "actions"))? else {
        return Ok(None);
    };
    let entry_rules = match input.get("entryRules") {
        Some(Value::Array(rules)) => {
            Some(store.read(|connection| pin_entry_rules(connection, rules))?)
        }
        _ => None,
    };
    let entry_step_id = input.get("entryStepId").cloned().unwrap_or(Value::Null);
    let judgement = judge(
        store,
        Judging {
            pipeline_id,
            steps: &steps,
            routes: &routes,
            entry_step_id: &entry_step_id,
            entry_rules,
            role_actions,
            active,
        },
    )?;
    let outside_reach =
        eo_engine::pipeline_validation::outside_reach_by_step(&judgement.input).map_err(Thrown)?;
    let mut problems = refused;
    problems.extend(traversal_limit_problems(&routes));
    problems.extend(judgement.problems);
    problems.extend(judgement.foreign);
    Ok(Some(json!({
        "problems": problems.iter().map(held_problem).collect::<Vec<_>>(),
        "outsideReach": outside_reach,
    })))
}

/// `clearStepSecrets(moduleSecrets, stepId)` for each step: its directory under
/// `<userData>/module-secrets/steps/`, and its trial-only one's (EO-584).
pub fn clear_step_secrets(root: &std::path::Path, step_ids: &[String]) {
    use sha2::Digest;
    for step_id in step_ids {
        for scope in [step_id.clone(), format!("trial:{step_id}")] {
            let digest = sha2::Sha256::digest(scope.as_bytes());
            let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            let _ = std::fs::remove_dir_all(root.join("steps").join(hex));
        }
    }
}
