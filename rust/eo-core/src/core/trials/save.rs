//! `savePipeline(db, engine, input, undefined, { judgeActionsOnly: true })` (`ipc/configCommands.ts`)
//! as a trial's save calls it (W8 C8b): the graph a trial is materialised with, or a revised draft
//! applied to it, judged as a publish judges one and written with the version that freezes it.
//!
//! Only the part of `pipeline:save` a trial reaches. A trial's save writes no action definition
//! (EO-832: it judges with the draft's, laid over the installation's, and keeps them on the trial's
//! row), restores no version, and reports no removed step's secrets — so there is no section lock
//! to ask, no owner to bring back and no `onStepsRemoved`. The rest is the publish's own: the steps
//! and routes as `toDomainSteps` and `toDomainRoutes` read them, the traversal limits, the
//! validator over `validationInput` for the person's active project (B2's
//! [`graph_problems`](crate::core::boot::templates::judge::graph_problems)), the module rules this
//! installation could not run, the workspaces of another project, and B2's `replacePipelineGraph`.
//! `pipeline:save` itself is C4a's.

use serde_json::{Map, Value, json};

use crate::core::boot::templates::graph::{GraphOptions, pin_entry_rules, replace_pipeline_graph};
use crate::core::boot::templates::judge::{Judged, graph_problems};
use crate::core::repo::pipelines::{get_step, list_routes_for_pipeline, list_steps_for_pipeline};
use crate::core::store::{Outcome, Store, Thrown, refuse};
use crate::core::unported::Deps;

/// What a trial's save is handed: `IpcPayload<"pipeline:save">` short of what a trial never sends.
pub struct TrialSave<'a> {
    pub pipeline_id: &'a str,
    pub steps: &'a [Value],
    pub routes: &'a [Value],
    pub entry_step_id: &'a Value,
    /// `input.entryRules`, absent where the draft set none.
    pub entry_rules: Option<&'a [Value]>,
    /// `input.actions`: judged with, never written.
    pub actions: &'a [Value],
}

/// What the save answered: the version it filed, or the problems that refused it.
pub type Saved = Result<Value, Vec<Value>>;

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
    let rows = crate::core::store::sql::all(
        connection,
        "SELECT number, approved_at FROM module_versions WHERE module_id = ?1 ORDER BY number ASC",
        &[crate::core::store::sql::bound(module)],
    )?;
    let chosen = rows
        .iter()
        .rev()
        .find(|row| row[1] != rusqlite::types::Value::Null)
        .or_else(|| rows.last());
    Ok(chosen.map_or(Value::Null, |row| crate::core::store::sql::js(&row[0])))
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
            for key in ["id"] {
                if let Some(value) = given(&fields, key) {
                    out.insert(key.into(), value.clone());
                }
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
    routes
        .iter()
        .filter_map(|route| {
            let limit = route.get("traversalLimit")?.as_f64()?;
            if limit.fract() == 0.0 && limit >= 1.0 {
                return None;
            }
            let shown = crate::ported::js::number(limit);
            Some(json!({
                "severity": "error",
                "stateId": route.get("fromStepId").cloned().unwrap_or(Value::Null),
                "message": format!(
                    "**{}** (`{}`) has a traversal limit of {}. A route's limit is how many times it may be taken since a person last commented, a whole number of 1 or more; leave it empty for none.",
                    route.get("label").and_then(Value::as_str).unwrap_or_default(),
                    route.get("resultKey").and_then(Value::as_str).unwrap_or_default(),
                    crate::core::memory::js::to_string(&shown),
                ),
            }))
        })
        .collect()
}

/// `registryWith(db, actions)`: the roles' definitions with the proposals laid over them, and
/// the problems of any the save would refuse.
fn registry_with(store: &Store, actions: &[Value]) -> Outcome<(Value, Vec<Value>)> {
    let answer = store.read(|connection| {
        crate::ported::agents_writes::with_proposed_actions(connection, actions).map_err(refuse)
    })?;
    let Some(answer) = answer else {
        return Err(Thrown(
            "the action definitions this trial is judged with are not ones the core can vouch for, so its graph cannot be judged here"
                .into(),
        ));
    };
    let refused = answer["problems"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|message| {
            json!({
                "severity": "error",
                "stateId": null,
                "message": format!(
                    "The action definition cannot be saved — {}",
                    message.as_str().unwrap_or_default()
                ),
            })
        })
        .collect();
    Ok((answer["roleActions"].clone(), refused))
}

/// `savePipeline(db, engine, input, undefined, { judgeActionsOnly: true })`. The engine is told
/// by the caller, once the save has written (`notified`).
pub fn save_trial_graph(
    deps: Deps<'_>,
    save: &TrialSave<'_>,
    notified: &dyn Fn(),
) -> Outcome<Saved> {
    let store = deps.store;
    let pipeline_id = save.pipeline_id;
    let steps = store.read(|connection| domain_steps(connection, pipeline_id, save.steps))?;
    let routes = store.read(|connection| domain_routes(connection, pipeline_id, save.routes))?;
    let entry_rules = match save.entry_rules {
        None => None,
        Some(rules) => Some(store.read(|connection| pin_entry_rules(connection, rules))?),
    };

    let (role_actions, refused) = registry_with(store, save.actions)?;
    let active = crate::core::roles::pipeline_judgements::active_project_id(deps)?;
    let judged_steps: Vec<Value> = steps
        .iter()
        .map(|step| {
            let mut judged = step.clone();
            judged.insert("ownerPersonId".into(), Value::Null);
            judged.insert("ownerGroupId".into(), Value::Null);
            Value::Object(judged)
        })
        .collect();
    let judged_routes: Vec<Value> = routes.iter().cloned().map(Value::Object).collect();
    let mut problems = refused;
    problems.extend(traversal_limit_problems(&routes));
    problems.extend(graph_problems(
        store,
        pipeline_id,
        &judged_steps,
        &judged_routes,
        save.entry_step_id,
        &Vec::new(),
        &Judged {
            role_actions: Some(role_actions),
            elsewhere_for: Some(vec![active]),
            entry_rules: entry_rules.clone(),
        },
    )?);
    // `moduleRulesUnrunnableHere(db, entryRules)`, where a rule runs a module: the module host's
    // binaries are not the core's to look for yet, so such a trial is refused as a throw naming it.
    let module_rules: Vec<Value> = entry_rules
        .iter()
        .flatten()
        .filter(|rule| rule["kind"] == "module" && rule.get("module").is_some())
        .cloned()
        .collect();
    if !module_rules.is_empty() {
        return Err(super::making::not_ported_yet("moduleRulesUnrunnableHere"));
    }
    if problems
        .iter()
        .any(|problem| problem["severity"] == "error")
    {
        return Ok(Err(problems));
    }

    // Off-dashboard steps are not on the wire and survive the save.
    let preserved: Vec<Map<String, Value>> = store
        .read(|connection| list_steps_for_pipeline(connection, pipeline_id))?
        .into_iter()
        .filter(|step| step["offBoard"] == Value::Bool(true))
        .filter_map(|step| match step {
            Value::Object(mut fields) => {
                fields.shift_remove("ownerPersonId");
                fields.shift_remove("ownerGroupId");
                Some(fields)
            }
            _ => None,
        })
        .collect();
    let mut written = steps.clone();
    written.extend(preserved);
    let created_by = store.read(crate::core::channels::identity::people::signed_in_person_id)?;
    let options = GraphOptions {
        entry_step_id: Some(save.entry_step_id.clone()),
        entry_rules,
        created_by: Some(created_by),
        release_notes: None,
    };
    let writer = std::sync::Arc::clone(store.writer());
    let replaced = store.write(|connection| {
        replace_pipeline_graph(
            connection,
            &writer,
            pipeline_id,
            &written,
            &routes,
            &options,
        )
    })?;
    match replaced {
        Ok(version) => {
            notified();
            Ok(Ok(version))
        }
        Err(holding) => Ok(Err(holding
            .iter()
            .map(|held| {
                let lead = if held.count == 1 {
                    format!(
                        "{} has 1 item on it. Move it before removing the step.",
                        held.step_name
                    )
                } else {
                    format!(
                        "{} has {} items on it. Move them before removing the step.",
                        held.step_name, held.count
                    )
                };
                json!({ "severity": "error", "stateId": held.step_id, "message": lead })
            })
            .collect())),
    }
}

/// The problems a refused save is said with: its errors' messages, joined.
pub fn refusal_of(problems: &[Value]) -> String {
    problems
        .iter()
        .filter(|problem| problem["severity"] == "error")
        .map(|problem| problem["message"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>()
        .join(" ")
}
