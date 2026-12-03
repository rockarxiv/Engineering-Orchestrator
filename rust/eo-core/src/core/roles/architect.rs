//! `roles/architect.ts`: validating and rendering a pipeline draft, and which agent answers a
//! conversation.
//!
//! What the assistant proposes when somebody asks it to change a pipeline: the same validator a
//! publish uses (`validateDraft`, `validatePipeline` from the native engine, `rust/eo-engine`),
//! the card a person reads (`renderDraft`), and the helpers Publish reads a draft through, so the
//! card and the button cannot disagree about what a draft does to a step (`withoutDraftSettings`,
//! `settledStepSettings`, `publishedStepInputs`, `draftStepResults`, `draftAgentBinder`,
//! `draftStepBrief`, `settledTraversalLimit`). A draft is never applied here: nothing in this
//! module writes. A graph the publish path would refuse is refused here with the publish path's
//! own words, so no card is offered that cannot be applied (invariant 8: the refusal is the
//! reason the caller posts). The pipeline graph is data (invariant 7): a step is judged as any
//! step is, by its type and the routes out of it, and nothing here names a step.
//!
//! The registry a draft is judged against is the backend's folded registry with the draft's
//! proposed action definitions laid over it (`withProposedActions(registryForProject(db, null),
//! actions)`). The packs' part of it — the roles' shipped actions, the builtins and the entry rule
//! kinds — is data `crate::ported::registry` reproduces; the part that is rows and judgement (the
//! roles' own definitions, compiled, and whether each proposal is one the save would write) is
//! held in the backend's memory with schemas compiled by ajv, so it is asked through
//! [`crate::core::unported::Unported`] as `withProposedActions`, answered with `ok`, `problems` or
//! `definitions`, and the `roleActions` the validator holds an agent step's routes to. The other
//! questions are the ones the assistant's drafts already ask: `activeProjectId`,
//! `pipelineHasWebhookEntry` and `getWorkspace`.
//!
//! Beside them, `architectAgent`, `itemCounts` and `holdingPhrase`, which the conversation rooms
//! read without a draft.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::core::store::sql::all;
use crate::core::store::{Outcome, Store, guards};
use crate::core::unported::{Deps, is_undefined};

use super::assist_output::{list_modules, list_steps_for_pipeline};
use super::pipeline_judgements::{
    action_used_by, active_project_id, describe_action_use, get_action_definition, get_pipeline,
    item_count_by_step, item_types_judged, list_incoming_hand_offs, list_routes_for_pipeline,
    list_steps_elsewhere, side_effecting_servers_by_step, step_agents_for_pipeline,
    traversal_limit_problems,
};
use super::reads::list_agents;
use super::{SYSTEM_ROLE, field, same, template, text};

// A gated port's error as the TypeScript would have thrown it: what a caller reads is its
// `message` (`TypeError: ` and its kin left off).
use crate::core::memory::js::thrown;

// recorded-literal: the constant DEFAULT_TIME_LIMIT from @eo/core
const DEFAULT_TIME_LIMIT: &str = "default";
// recorded-literal: the constant RUNS_ONCE from @eo/core
const RUNS_ONCE: &str = "off";
// recorded-literal: the constant ITEM_WORKSPACE from @eo/core
const ITEM_WORKSPACE: &str = "item";
// recorded-literal: the constant NO_TRAVERSAL_LIMIT from @eo/core
const NO_TRAVERSAL_LIMIT: &str = "none";
// recorded-literal: the constant DEFAULT_WORKSPACE_MODE from @eo/core
const DEFAULT_WORKSPACE_MODE: &str = "isolated";
// recorded-literal: the constant USER_ATTENTION_TARGET from @eo/core
const USER_ATTENTION_TARGET: &str = "user_attention";
// recorded-literal: the constant TERMINAL_TARGET from @eo/core
const TERMINAL_TARGET: &str = "terminal";
// recorded-literal: the constant PROPOSED_MODULE_NEEDS_TESTS from @eo/core
const PROPOSED_MODULE_NEEDS_TESTS: &str = concat!(
    "A proposed module must come with its test cases: at least one entry in `tests`, each { description, source }, where source is ",
    "an ES module whose default export is an async function taking the harness and driving the module with harness.run. ",
    "A module with no tests cannot be approved, so a pipeline naming it could never be published — write the cases and propose it again."
);

/// The keys of `DraftStepSettings`, which `withoutDraftSettings` takes off a step.
const DRAFT_SETTING_KEYS: [&str; 5] = [
    "timeoutMs",
    "inputs",
    "watch",
    "workspaceId",
    "workspaceMode",
];

// ── Reading a draft's values as the TypeScript reads them ───────────

/// `obj[key]`, where it is there and not `undefined`.
fn given<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    field(value, key).filter(|held| !is_undefined(held))
}

/// `a ?? b`: whether `a` is `null` or `undefined`.
fn nullish(value: Option<&Value>) -> bool {
    value.is_none_or(|held| held.is_null() || is_undefined(held))
}

/// `value ?? fallback`, cloned.
fn or(value: Option<&Value>, fallback: impl FnOnce() -> Value) -> Value {
    if nullish(value) {
        fallback()
    } else {
        value.cloned().unwrap_or(Value::Null)
    }
}

/// `value === "word"`.
fn is(value: Option<&Value>, word: &str) -> bool {
    value.and_then(Value::as_str) == Some(word)
}

/// A list field, `[]` where it is none.
fn list<'v>(value: &'v Value, key: &str) -> &'v [Value] {
    field(value, key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// `JSON.stringify(value)`, `None` for `undefined`.
fn stringify(value: Option<&Value>) -> Option<String> {
    value
        .filter(|held| !is_undefined(held))
        .map(crate::ported::agents_writes::js_stringify)
}

/// `Object.keys(value)` of an object, in the order JavaScript gives them.
fn object_keys(value: &Value) -> Vec<String> {
    match value {
        Value::Object(fields) => crate::ported::agents_writes::js_keys(fields)
            .into_iter()
            .map(|(key, _)| key.clone())
            .collect(),
        Value::Array(items) => (0..items.len()).map(|index| index.to_string()).collect(),
        _ => Vec::new(),
    }
}

/// An element as `Array.prototype.join` writes it: `null` and `undefined` as nothing.
fn joined_element(value: &Value) -> String {
    if nullish(Some(value)) {
        String::new()
    } else {
        template(Some(value))
    }
}

/// `string.trimEnd()`.
fn trim_end(text: &str) -> String {
    text.trim_end_matches(crate::ported::is_js_space).to_owned()
}

/// `String(x)` of a number.
fn number(x: f64) -> String {
    super::number(x)
}

// ── Publish's reading of a draft step ──────────────────────────────

/// `withoutDraftSettings(step)`: a draft step without the settings it may carry, so what is
/// published is `settledStepSettings`' answer and never the draft's own value spread in.
pub fn without_draft_settings(step: &Value) -> Value {
    let mut rest = match step {
        Value::Object(fields) => fields.clone(),
        _ => Map::new(),
    };
    for key in DRAFT_SETTING_KEYS {
        rest.shift_remove(key);
    }
    Value::Object(rest)
}

/// `settledStepSettings(step, existing)` (EO-520): what the draft says, or else what the step
/// already has, or else what a new step gets — a step no longer a module step losing its time
/// limit, and one that runs nothing of its own losing keep checking, unless the draft said one.
pub fn settled_step_settings(step: &Value, existing: Option<&Value>) -> Outcome<Value> {
    let kind = field(step, "type");
    let runs_something = is(kind, "builtin") || is(kind, "module");
    let was = |key: &str| existing.and_then(|existing| field(existing, key));

    let timeout = given(step, "timeoutMs");
    let timeout_ms = if is(timeout, DEFAULT_TIME_LIMIT) {
        Value::Null
    } else if let Some(said) = timeout {
        said.clone()
    } else if is(kind, "module") {
        or(was("timeoutMs"), || Value::Null)
    } else {
        Value::Null
    };

    let inputs = or(given(step, "inputs"), || or(was("inputs"), || json!({})));

    let watch = given(step, "watch");
    let watch = if is(watch, RUNS_ONCE) {
        Value::Null
    } else if let Some(said) = watch {
        core_watch_rs::port::settled_watch(said.clone()).map_err(thrown)?
    } else if runs_something {
        or(was("watch"), || Value::Null)
    } else {
        Value::Null
    };

    let workspace = given(step, "workspaceId");
    let workspace_id = if is(workspace, ITEM_WORKSPACE) {
        Value::Null
    } else {
        or(workspace, || or(was("workspaceId"), || Value::Null))
    };

    let workspace_mode = or(given(step, "workspaceMode"), || {
        or(was("workspaceMode"), || json!(DEFAULT_WORKSPACE_MODE))
    });

    let mut settled = Map::new();
    settled.insert("timeoutMs".into(), timeout_ms);
    settled.insert("inputs".into(), inputs);
    settled.insert("watch".into(), watch);
    settled.insert("workspaceId".into(), workspace_id);
    settled.insert("workspaceMode".into(), workspace_mode);
    Ok(Value::Object(settled))
}

/// `builtinInputs(registry, action)`: what a builtin declares, `{}` for one declaring nothing, or
/// `None` for an action no builtin is.
fn builtin_inputs(action: Option<&Value>) -> Option<Value> {
    let action = action?.as_str()?;
    crate::ported::registry::builtins_view()
        .into_iter()
        .find(|builtin| text(builtin, "action") == Some(action))
        .map(|builtin| {
            field(&builtin, "inputs")
                .cloned()
                .unwrap_or_else(|| json!({}))
        })
}

/// `publishedStepInputs(step, settled, catalog, proposed)` (EO-78, EO-516, EO-520): the settled
/// values minus every one the module or builtin the step now runs does not declare, and none at
/// all on a step that runs neither. A module named by the slug of one the same reply proposes is
/// found by that slug, in the catalog where it has been saved and in the proposal where not yet.
pub fn published_step_inputs(
    step: &Value,
    settled: &Value,
    catalog: &[Value],
    proposed: &[Value],
) -> Outcome<Value> {
    let action = given(step, "entryAction");
    if action.is_some_and(Value::is_null) {
        return Ok(json!({}));
    }
    let kind = field(step, "type");
    let declares = if is(kind, "module") {
        let offered = proposed
            .iter()
            .find(|module| same(field(module, "slug"), action));
        let module = match offered {
            Some(offered) => Some(
                catalog
                    .iter()
                    .find(|candidate| {
                        same(field(candidate, "slug"), action)
                            && field(candidate, "archivedAt") == Some(&Value::Null)
                    })
                    .unwrap_or(offered),
            ),
            None => catalog
                .iter()
                .find(|candidate| same(field(candidate, "id"), action)),
        };
        module
            .and_then(|module| field(module, "manifest"))
            .and_then(|manifest| field(manifest, "inputs"))
            .filter(|inputs| !inputs.is_null() && !is_undefined(inputs))
            .cloned()
    } else if is(kind, "builtin") {
        builtin_inputs(action)
    } else {
        None
    };
    match declares {
        None => Ok(json!({})),
        Some(declares) => core_schemas_modules_rs::port::declared_step_inputs(
            json!({ "inputs": declares }),
            settled.clone(),
        )
        .map_err(thrown),
    }
}

/// `draftStepResults(step, routes, declared)` (EO-310, EO-520): what a person may decide on a
/// human step, from the branches the draft drew out of it, keeping what the step already declared
/// on every key it still routes, and "Needs a reason" wherever the draft's branch says it.
pub fn draft_step_results(step: &Value, routes: &[Value], declared: &Value) -> Outcome<Value> {
    let subject = json!({
        "id": field(step, "id").cloned().unwrap_or_else(eo_js::undefined_value),
        "type": field(step, "type").cloned().unwrap_or_else(eo_js::undefined_value),
        "results": declared,
    });
    let derived = core_domain_rs::port::results_from_routes(subject, Value::Array(routes.to_vec()))
        .map_err(thrown)?;
    let results = derived.as_array().cloned().unwrap_or_default();
    Ok(Value::Array(
        results
            .into_iter()
            .map(|result| {
                let said = routes
                    .iter()
                    .find(|route| {
                        same(field(route, "fromStepId"), field(step, "id"))
                            && same(field(route, "resultKey"), field(&result, "key"))
                    })
                    .and_then(|route| given(route, "requiresComment"));
                match (said, result) {
                    (Some(said), Value::Object(mut fields)) => {
                        fields.insert("requiresComment".into(), said.clone());
                        Value::Object(fields)
                    }
                    (_, result) => result,
                }
            })
            .collect(),
    ))
}

/// The agent a draft's agent step names once published (EO-876), bound as
/// `draftAgentBinder(db, pipelineId)` binds it: by name, as the Agents screen shows it.
pub struct AgentBinder {
    agents: Value,
    project_id: Value,
}

impl AgentBinder {
    /// The binder's answer for one step: `agentNamed(agents, step.agent, projectId)` on an agent
    /// step, else `null`.
    pub fn agent_for(&self, step_type: Option<&Value>, agent: Option<&Value>) -> Outcome<Value> {
        if !is(step_type, "agent") {
            return Ok(Value::Null);
        }
        desktop_stepagents_rs::port::agent_named(
            self.agents.clone(),
            agent.cloned().unwrap_or_else(eo_js::undefined_value),
            self.project_id.clone(),
        )
        .map_err(thrown)
    }
}

/// `draftAgentBinder(db, pipelineId)`: the agents a step may name, and the project the graph is
/// judged in, as `stepAgentsForPipeline` answers the publish path.
pub fn draft_agent_binder(store: &Store, pipeline_id: &str) -> Outcome<AgentBinder> {
    let (agents, project_id) = step_agents_for_pipeline(store, pipeline_id)?;
    Ok(AgentBinder {
        agents: Value::Array(agents),
        project_id,
    })
}

/// `draftStepBrief(step, existing)` (EO-827): left out keeps the step's own, `[]` puts back the
/// default, and a list declares it.
pub fn draft_step_brief(step: &Value, existing: Option<&Value>) -> Outcome<Value> {
    match given(step, "brief") {
        None => Ok(or(
            existing.and_then(|existing| field(existing, "brief")),
            || Value::Null,
        )),
        Some(Value::Array(parts)) if parts.is_empty() => Ok(Value::Null),
        Some(Value::Null) => Err(thrown(
            "Cannot read properties of null (reading 'length')".into(),
        )),
        Some(brief) => Ok(brief.clone()),
    }
}

/// `agentFor(step)`: the agent a step names, given its `type` and its `agent`.
pub type AgentFor<'a> = &'a dyn Fn(Option<&Value>, Option<&Value>) -> Outcome<Value>;

/// `toDomainSteps(pipelineId, draft, existingSteps, agentFor)`: the draft's steps as the engine
/// sees them, each setting what Publish would save.
pub fn to_domain_steps(
    pipeline_id: &str,
    draft: &Value,
    existing_steps: &HashMap<String, Value>,
    agent_for: AgentFor<'_>,
) -> Outcome<Vec<Value>> {
    let routes = list(draft, "routes");
    let mut steps = Vec::new();
    for draft_step in list(draft, "steps") {
        let Value::Object(mut step) = without_draft_settings(draft_step) else {
            continue;
        };
        let agent = step.shift_remove("agent");
        let existing = existing_steps.get(&template(step.get("id")));
        let agent_id = agent_for(step.get("type"), agent.as_ref())?;
        let as_step = Value::Object(step.clone());
        let mut domain = step;
        domain.insert("agentId".into(), agent_id);
        domain.insert("pipelineId".into(), json!(pipeline_id));
        domain.insert("offBoard".into(), Value::Bool(false));
        if let Value::Object(settled) = settled_step_settings(draft_step, existing)? {
            for (key, value) in settled {
                domain.insert(key, value);
            }
        }
        domain.insert("ownerPersonId".into(), Value::Null);
        domain.insert("ownerGroupId".into(), Value::Null);
        domain.insert("moduleVersion".into(), Value::Null);
        let declared = or(
            existing.and_then(|existing| field(existing, "results")),
            || json!([]),
        );
        domain.insert(
            "results".into(),
            draft_step_results(&as_step, routes, &declared)?,
        );
        domain.insert("brief".into(), draft_step_brief(draft_step, existing)?);
        steps.push(Value::Object(domain));
    }
    Ok(steps)
}

/// `toDomainRoutes(pipelineId, draft)`: the draft's routes as the engine sees them, with ids no
/// save keeps and no traversal limit (nothing a graph is judged by reads one).
pub fn to_domain_routes(pipeline_id: &str, routes: &[Value]) -> Vec<Value> {
    routes
        .iter()
        .enumerate()
        .map(|(index, route)| {
            let mut domain = match route {
                Value::Object(fields) => fields.clone(),
                _ => Map::new(),
            };
            domain.insert("id".into(), json!(format!("draft-route-{index}")));
            domain.insert("pipelineId".into(), json!(pipeline_id));
            domain.insert("traversalLimit".into(), Value::Null);
            Value::Object(domain)
        })
        .collect()
}

/// `settledTraversalLimit(route, stored)` (EO-921): the number the draft's route says, none where
/// it says `"none"`, and where it says nothing the stored route's.
pub fn settled_traversal_limit(route: &Value, stored: Option<&Value>) -> Value {
    let limit = given(route, "traversalLimit");
    if is(limit, NO_TRAVERSAL_LIMIT) {
        return Value::Null;
    }
    match limit {
        Some(limit) => limit.clone(),
        None => or(stored, || Value::Null),
    }
}

// ── The registry a draft is judged against ─────────────────────────

/// `withProposedActions(registryForProject(db, null), actions)`, as the backend's folded registry
/// answers it.
pub struct ProposedActions {
    /// Whether every proposal is one the save would write.
    pub ok: bool,
    /// What the save's rules refuse, each naming its role and action.
    pub problems: Vec<String>,
    /// The definitions as they would be written (`ProposedDefinition`).
    pub definitions: Vec<Value>,
    /// The roles' own definitions as `validatePipeline` reads them: the proposals laid over the
    /// installation's where every one may be written, the installation's alone where not.
    pub role_actions: Value,
}

/// Asks the folded registry for the proposals laid over the installation's definitions.
pub fn with_proposed_actions(deps: Deps<'_>, actions: &[Value]) -> Outcome<ProposedActions> {
    let answer = deps.ask("withProposedActions", vec![Value::Array(actions.to_vec())])?;
    let ok = field(&answer, "ok") == Some(&Value::Bool(true));
    Ok(ProposedActions {
        ok,
        problems: list(&answer, "problems")
            .iter()
            .map(|problem| template(Some(problem)))
            .collect(),
        definitions: list(&answer, "definitions").to_vec(),
        role_actions: field(&answer, "roleActions")
            .cloned()
            .unwrap_or_else(|| json!({ "$map": [] })),
    })
}

/// `registry.entryRuleKinds` as a `Map`.
fn entry_rule_kinds() -> Value {
    let entries: Vec<Value> = crate::ported::registry::entry_rule_kinds_view()
        .into_iter()
        .map(|kind| json!([field(&kind, "kind").cloned().unwrap_or(Value::Null), kind]))
        .collect();
    json!({ "$map": entries })
}

/// The registry `validatePipeline` is handed, `Map`s as JSON carries them: the packs' roles with
/// their shipped actions, the builtins and the entry rule kinds, with the roles' own definitions.
fn judged_registry(role_actions: &Value) -> Value {
    let roles: Vec<Value> = crate::ported::registry::ROLES
        .iter()
        .map(|role| {
            let actions: Vec<Value> = role
                .actions
                .iter()
                .map(|facts| {
                    let mut view = crate::ported::registry::pack_action_view(facts);
                    if let Value::Object(fields) = &mut view {
                        fields.shift_remove("action");
                    }
                    json!([facts.action, view])
                })
                .collect();
            json!([role.slug, { "slug": role.slug, "actions": { "$map": actions } }])
        })
        .collect();
    let builtins: Vec<Value> = crate::ported::registry::builtins_view()
        .into_iter()
        .map(|builtin| {
            json!([
                field(&builtin, "action").cloned().unwrap_or(Value::Null),
                builtin
            ])
        })
        .collect();
    json!({
        "roles": { "$map": roles },
        "builtins": { "$map": builtins },
        "roleActions": role_actions,
        "entryRuleKinds": entry_rule_kinds(),
    })
}

// ── Validation ──────────────────────────────────────────────────────

/// What `validateDraft` is told about the surface asking.
#[derive(Default)]
pub struct ValidateDraftOptions<'a> {
    /// The action definitions proposed beside the draft (EO-426), judged as if saved.
    pub actions: &'a [Value],
    /// Judge the graph as if every module waiting for approval had been approved (EO-399).
    pub unapproved_modules_as_present: bool,
}

/// `validateDraft(db, pipelineId, draft, proposedModules, options)`: the draft turned into the
/// domain shapes and judged by the validator a publish uses, with the inputs `savePipeline`
/// reads, the catalog as it will be once the turn is accepted, and the proposed definitions laid
/// over the installation's.
pub fn validate_draft(
    deps: Deps<'_>,
    pipeline_id: &str,
    draft: &Value,
    proposed_modules: &[Value],
    options: &ValidateDraftOptions<'_>,
) -> Outcome<Vec<Value>> {
    let store = deps.store;
    let item_count_by_step = item_count_by_step(store)?;
    let proposed = with_proposed_actions(deps, options.actions)?;
    let existing = list_steps_for_pipeline(store, pipeline_id)?;
    let mut existing_by_id = HashMap::new();
    for step in &existing {
        existing_by_id.insert(template(field(step, "id")), step.clone());
    }
    let binder = draft_agent_binder(store, pipeline_id)?;
    let domain_steps = to_domain_steps(pipeline_id, draft, &existing_by_id, &|kind, agent| {
        binder.agent_for(kind, agent)
    })?;
    let refused: Vec<Value> = if proposed.ok {
        Vec::new()
    } else {
        proposed
            .problems
            .iter()
            .map(|message| {
                json!({
                    "severity": "error",
                    "stateId": null,
                    "message": format!("The proposed action definition cannot be saved — {message}"),
                })
            })
            .collect()
    };
    let routes = list(draft, "routes");
    let limits = traversal_limit_problems(routes);

    let mut modules: Vec<Value> = list_modules(store)?
        .into_iter()
        .map(|module| match module {
            Value::Object(mut fields)
                if options.unapproved_modules_as_present
                    && fields.get("archivedAt") == Some(&Value::Null)
                    && fields.get("approvedAt") == Some(&Value::Null) =>
            {
                fields.insert("approvedAt".into(), json!(0));
                Value::Object(fields)
            }
            other => other,
        })
        .collect();
    for offered in proposed_modules {
        let mut module = Map::new();
        module.insert(
            "id".into(),
            field(offered, "slug").cloned().unwrap_or(Value::Null),
        );
        for key in [
            "slug",
            "name",
            "description",
            "code",
            "manifest",
            "originalScript",
        ] {
            if let Some(value) = given(offered, key) {
                module.insert(key.into(), value.clone());
            }
        }
        module.insert("source".into(), json!("architect"));
        module.insert("approvedAt".into(), json!(0));
        module.insert("createdAt".into(), json!(0));
        module.insert("updatedAt".into(), json!(0));
        module.insert("archivedAt".into(), Value::Null);
        modules.push(Value::Object(module));
    }

    let mut input = Map::new();
    input.insert("registry".into(), judged_registry(&proposed.role_actions));
    input.insert("modules".into(), Value::Array(modules));
    input.insert("steps".into(), Value::Array(domain_steps.clone()));
    input.insert(
        "routes".into(),
        Value::Array(to_domain_routes(pipeline_id, routes)),
    );
    if let Some(entry) = given(draft, "entryStepId") {
        input.insert("entryStepId".into(), entry.clone());
    }
    let (agents, project_id) = step_agents_for_pipeline(store, pipeline_id)?;
    input.insert("agents".into(), Value::Array(agents));
    input.insert("projectId".into(), project_id);
    input.insert("itemCountByStep".into(), item_count_by_step);
    input.insert(
        "existingSteps".into(),
        Value::Array(
            existing
                .iter()
                .filter(|step| !field(step, "offBoard").is_some_and(crate::ported::js::truthy))
                .map(|step| {
                    json!({
                        "id": field(step, "id").cloned().unwrap_or(Value::Null),
                        "name": field(step, "name").cloned().unwrap_or(Value::Null),
                    })
                })
                .collect(),
        ),
    );
    let editing = active_project_id(deps)?;
    input.insert(
        "stepsElsewhere".into(),
        Value::Array(list_steps_elsewhere(store, pipeline_id, &editing)?),
    );
    input.insert(
        "incomingHandOffs".into(),
        Value::Array(list_incoming_hand_offs(store, pipeline_id)?),
    );
    let reached = deps.ask("pipelineHasWebhookEntry", vec![json!(pipeline_id)])?;
    if !is_undefined(&reached) {
        input.insert(
            "entryReachedByWebhook".into(),
            Value::Bool(crate::ported::js::truthy(&reached)),
        );
    }
    input.insert(
        "sideEffectingServersByStep".into(),
        side_effecting_servers_by_step(store, &domain_steps)?,
    );
    let unattended = get_pipeline(store, pipeline_id)?
        .and_then(|pipeline| field(&pipeline, "webhookUnattended").cloned())
        .unwrap_or(Value::Bool(false));
    input.insert("webhookUnattended".into(), unattended);
    let guards = guards::read_guards(store)?;
    if let Some(timeout) = field(&guards, "wallClockTimeoutMs") {
        input.insert("runTimeoutMs".into(), timeout.clone());
    }
    if let Some(rules) = given(draft, "entryRules") {
        input.insert("entryRules".into(), rules.clone());
    }
    input.insert("itemTypes".into(), item_types_judged(store, pipeline_id)?);

    let judged: eo_engine::pipeline_validation::ValidatePipelineInput =
        serde_json::from_value(Value::Object(input)).map_err(|error| thrown(error.to_string()))?;
    let problems = eo_engine::pipeline_validation::validate_pipeline(&judged).map_err(thrown)?;
    let mut all_problems = refused;
    all_problems.extend(limits);
    for problem in problems {
        all_problems
            .push(serde_json::to_value(problem).map_err(|error| thrown(error.to_string()))?);
    }
    Ok(all_problems)
}

// ── Rendering ───────────────────────────────────────────────────────

/// How a draft is rendered when it is not about a pipeline that exists.
#[derive(Default)]
pub struct RenderDraftOptions {
    /// The draft creates a pipeline of this name on Publish (EO-381): every step is added, and
    /// the pipeline id is a placeholder no row holds.
    pub new_pipeline_name: Option<String>,
    /// Offer a draft that runs a module nobody has approved yet, for a card that waits on it
    /// (EO-399).
    pub unapproved_modules_as_present: bool,
}

/// A step's agent named, as `named` and `before` read it on the card.
struct Card<'a> {
    deps: Deps<'a>,
    agents: Vec<Value>,
    binder: AgentBinder,
    step_names: Value,
    routes: &'a [Value],
}

impl Card<'_> {
    /// `agentName(id)`: the agent's name, or `null`.
    fn agent_name(&self, id: &Value) -> Value {
        if id.is_null() || is_undefined(id) {
            return Value::Null;
        }
        self.agents
            .iter()
            .find(|agent| same(field(agent, "id"), Some(id)))
            .and_then(|agent| field(agent, "name").cloned())
            .unwrap_or(Value::Null)
    }

    /// `named(step)`: the step with the agent its name binds to, by that agent's name.
    fn named(&self, step: &Value) -> Outcome<Value> {
        let bound = self
            .binder
            .agent_for(field(step, "type"), field(step, "agent"))?;
        let mut named = match step {
            Value::Object(fields) => fields.clone(),
            _ => Map::new(),
        };
        named.insert("agent".into(), self.agent_name(&bound));
        Ok(Value::Object(named))
    }

    /// `workspaceName(id)`: "Works on", as the step editor said it.
    fn workspace_name(&self, id: &Value) -> Outcome<String> {
        workspace_words(self.deps, id)
    }

    /// `settingsOf(step, was)`: each setting the draft changes on a step that exists.
    fn settings_of(
        &self,
        step: &Value,
        was: &Value,
        catalog: &[Value],
        proposed: &[Value],
    ) -> Outcome<Vec<String>> {
        let settled = settled_step_settings(step, Some(was))?;
        let inputs = published_step_inputs(
            step,
            field(&settled, "inputs").unwrap_or(&Value::Null),
            catalog,
            proposed,
        )?;
        let mut now = match settled {
            Value::Object(fields) => fields,
            _ => Map::new(),
        };
        now.insert("inputs".into(), inputs);
        now.insert(
            "results".into(),
            draft_step_results(
                step,
                self.routes,
                field(was, "results").unwrap_or(&Value::Null),
            )?,
        );
        now.insert("brief".into(), draft_step_brief(step, Some(was))?);
        self.setting_changes(was, &Value::Object(now))
    }

    /// `settingChanges(was, now, routes, workspaceName, stepNames)` (EO-520): each setting as
    /// "what → what it becomes", an input by name.
    fn setting_changes(&self, was: &Value, now: &Value) -> Outcome<Vec<String>> {
        let mut changes = Vec::new();
        let limit = |ms: Option<&Value>| -> Outcome<String> {
            match ms {
                None | Some(Value::Null) => Ok("EO's default".to_owned()),
                Some(ms) => {
                    core_limits_rs::port::describe_duration(crate::ported::js::to_number(ms))
                        .map_err(thrown)
                }
            }
        };
        if !same(field(was, "timeoutMs"), field(now, "timeoutMs")) {
            changes.push(format!(
                "Time limit: {} → {}",
                limit(field(was, "timeoutMs"))?,
                limit(field(now, "timeoutMs"))?
            ));
        }

        let shown = |value: Option<&Value>| stringify(value).unwrap_or_else(|| "unset".into());
        let was_inputs = field(was, "inputs").cloned().unwrap_or(Value::Null);
        let now_inputs = field(now, "inputs").cloned().unwrap_or(Value::Null);
        let mut names: Vec<String> = Vec::new();
        for name in object_keys(&was_inputs)
            .into_iter()
            .chain(object_keys(&now_inputs))
        {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        for name in names {
            let before = field(&was_inputs, &name);
            let after = field(&now_inputs, &name);
            if stringify(before) != stringify(after) {
                changes.push(format!("`{name}`: {} → {}", shown(before), shown(after)));
            }
        }

        let checking = |watch: Option<&Value>| -> Outcome<String> {
            match watch {
                Some(Value::Null) => Ok("runs once".to_owned()),
                watch => {
                    let line = core_watch_rs::port::watch_line(json!({
                        "watch": watch.cloned().unwrap_or_else(eo_js::undefined_value)
                    }))
                    .map_err(thrown)?;
                    match line {
                        Value::String(line) => Ok(line.to_lowercase()),
                        _ => Err(thrown(
                            "Cannot read properties of null (reading 'toLowerCase')".into(),
                        )),
                    }
                }
            }
        };
        if stringify(field(was, "watch")) != stringify(field(now, "watch")) {
            changes.push(format!(
                "Keep checking: {} → {}",
                checking(field(was, "watch"))?,
                checking(field(now, "watch"))?
            ));
        }
        if !same(field(was, "workspaceId"), field(now, "workspaceId")) {
            changes.push(format!(
                "Works on: {} → {}",
                self.workspace_name(
                    field(was, "workspaceId").unwrap_or(&eo_js::undefined_value())
                )?,
                self.workspace_name(
                    field(now, "workspaceId").unwrap_or(&eo_js::undefined_value())
                )?
            ));
        }
        if !same(field(was, "workspaceMode"), field(now, "workspaceMode")) {
            changes.push(format!(
                "Repository: {} → {}",
                mode_words(field(was, "workspaceMode")),
                mode_words(field(now, "workspaceMode"))
            ));
        }
        if stringify(field(was, "brief")) != stringify(field(now, "brief")) {
            changes.push(format!(
                "Details show: {} → {}",
                self.brief_words(field(was, "brief"))?,
                self.brief_words(field(now, "brief"))?
            ));
        }

        let yes = |value: Option<&Value>| {
            if value.is_some_and(crate::ported::js::truthy) {
                "yes"
            } else {
                "no"
            }
        };
        let declared = list(was, "results");
        for result in list(now, "results") {
            let before = declared
                .iter()
                .find(|declared| same(field(declared, "key"), field(result, "key")));
            match before {
                Some(before)
                    if !same(
                        field(before, "requiresComment"),
                        field(result, "requiresComment"),
                    ) =>
                {
                    changes.push(format!(
                        "**{}** needs a reason: {} → {}",
                        template(field(result, "label")),
                        yes(field(before, "requiresComment")),
                        yes(field(result, "requiresComment"))
                    ));
                }
                Some(_) => {}
                None => {
                    let said = self.routes.iter().any(|route| {
                        same(field(route, "fromStepId"), field(was, "id"))
                            && same(field(route, "resultKey"), field(result, "key"))
                            && given(route, "requiresComment").is_some()
                    });
                    if said {
                        changes.push(format!(
                            "**{}** needs a reason: {}",
                            template(field(result, "label")),
                            yes(field(result, "requiresComment"))
                        ));
                    }
                }
            }
        }
        Ok(changes)
    }

    /// `briefWords(brief, stepNames)`.
    fn brief_words(&self, brief: Option<&Value>) -> Outcome<String> {
        core_stepbrief_rs::port::brief_words(brief.cloned(), Some(self.step_names.clone()))
            .map_err(thrown)
    }

    /// `limitsOf(step, routes, workspaceName, stepNames)` (EO-381): what a step the draft creates
    /// sets for itself, as a clause.
    fn limits_of(&self, step: &Value) -> Outcome<String> {
        let mut parts: Vec<String> = Vec::new();
        if let Some(timeout) =
            given(step, "timeoutMs").filter(|timeout| !is(Some(timeout), DEFAULT_TIME_LIMIT))
        {
            let ms = crate::ported::js::to_number(timeout);
            let minutes = ms / 60_000.0;
            parts.push(if minutes.is_finite() && minutes.fract() == 0.0 {
                format!("may run {} min", number(minutes))
            } else {
                format!("may run {} ms", template(Some(timeout)))
            });
        }
        let inputs = or(given(step, "inputs"), || json!({}));
        let names = object_keys(&inputs);
        if !names.is_empty() {
            parts.push(format!(
                "sets {}",
                names
                    .iter()
                    .map(|name| format!(
                        "`{name}` = {}",
                        stringify(field(&inputs, name)).unwrap_or_else(|| "undefined".into())
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let watch = given(step, "watch");
        if let Some(watch) = watch.filter(|watch| !is(Some(watch), RUNS_ONCE)) {
            let line =
                core_watch_rs::port::watch_line(json!({ "watch": watch })).map_err(thrown)?;
            if let Value::String(line) = line {
                let mut chars = line.chars();
                let first = chars.next().map(|c| c.to_lowercase().collect::<String>());
                parts.push(format!("{}{}", first.unwrap_or_default(), chars.as_str()));
            }
        }
        if let Some(workspace) =
            given(step, "workspaceId").filter(|workspace| !is(Some(workspace), ITEM_WORKSPACE))
        {
            parts.push(format!("works on {}", self.workspace_name(workspace)?));
        }
        if let Some(mode) = given(step, "workspaceMode") {
            parts.push(mode_words(Some(mode)).to_owned());
        }
        for route in self.routes {
            if same(field(route, "fromStepId"), field(step, "id"))
                && field(route, "requiresComment") == Some(&Value::Bool(true))
            {
                parts.push(format!(
                    "**{}** needs a reason",
                    template(field(route, "label"))
                ));
            }
        }
        if let Some(brief) = given(step, "brief")
            && brief.as_array().is_some_and(|parts| !parts.is_empty())
        {
            parts.push(format!("details show {}", self.brief_words(Some(brief))?));
        }
        Ok(if parts.is_empty() {
            String::new()
        } else {
            format!(" · {}", parts.join(" · "))
        })
    }
}

/// `workspaceWords(db, id)`: "Works on", as the step editor said it — the item's own, no disk, or
/// the workspace by name.
fn workspace_words(deps: Deps<'_>, id: &Value) -> Outcome<String> {
    let choice =
        core_schemas_workspaces_rs::port::step_workspace_choice(id.clone()).map_err(thrown)?;
    match text(&choice, "pick") {
        Some("inherit") => return Ok("the item's own".to_owned()),
        Some("none") => return Ok("no disk".to_owned()),
        _ => {}
    }
    let workspace_id = field(&choice, "workspaceId")
        .cloned()
        .unwrap_or(Value::Null);
    let workspace = deps.find("getWorkspace", vec![workspace_id.clone()])?;
    Ok(match workspace {
        Some(workspace) => workspace_label(&workspace),
        None => format!("`{}`", template(Some(&workspace_id))),
    })
}

/// `workspaceLabel(workspace)`: a repository's name, a folder's path, else the kind.
fn workspace_label(workspace: &Value) -> String {
    let config = field(workspace, "config");
    match text(workspace, "kind") {
        Some("git-worktree") => template(config.and_then(|config| field(config, "name"))),
        Some("folder") => template(config.and_then(|config| field(config, "path"))),
        _ => template(field(workspace, "kind")),
    }
}

/// `modeWords(mode)`: how a step uses a repository, in the step editor's words.
fn mode_words(mode: Option<&Value>) -> &'static str {
    if is(mode, "read") {
        "reads only"
    } else {
        "works on a branch"
    }
}

/// `describeStep(step)`: who acts and what they do.
fn describe_step(step: &Value) -> String {
    if field(step, "isTerminal").is_some_and(crate::ported::js::truthy) {
        return "the end of the line".to_owned();
    }
    let action = || {
        let action = field(step, "entryAction");
        if nullish(action) {
            "nothing".to_owned()
        } else {
            template(action)
        }
    };
    match text(step, "type") {
        Some("user") => "waits for you".to_owned(),
        Some("builtin") => format!("EO runs {}", action()),
        _ => {
            let agent = field(step, "agent");
            let agent = if nullish(agent) {
                "nobody".to_owned()
            } else {
                template(agent)
            };
            format!("{agent} runs {}", action())
        }
    }
}

/// `changesOf(was, now)`: what changed about one step, field by field, its position left out.
fn changes_of(was: &Value, now: &Value) -> Vec<String> {
    let mut changes = Vec::new();
    if !same(field(was, "name"), field(now, "name")) {
        changes.push(format!("renamed to **{}**", template(field(now, "name"))));
    }
    let (before, after) = (describe_step(was), describe_step(now));
    if before != after {
        changes.push(format!("{before} → {after}"));
    }
    if !same(field(was, "planMode"), field(now, "planMode")) {
        changes.push(
            if field(now, "planMode").is_some_and(crate::ported::js::truthy) {
                "now plans first"
            } else {
                "no longer plans first"
            }
            .to_owned(),
        );
    }
    if !same(
        field(was, "instructionsSummary"),
        field(now, "instructionsSummary"),
    ) {
        changes.push("new instructions".to_owned());
    }
    changes
}

/// `holding(counts, stepId)`: what a step holds now, as a card's parenthetical.
fn holding(counts: &Value, step_id: &str) -> String {
    let count = field(counts, step_id)
        .and_then(Value::as_f64)
        .unwrap_or_default();
    if count == 0.0 {
        return String::new();
    }
    format!(
        " _({} ticket{} here now)_",
        number(count),
        if count == 1.0 { "" } else { "s" }
    )
}

/// `removalRefusal(draft, removed, counts)` (EO-209): a step dropped without being declared in
/// `removes`, or one declared there and kept in `steps`, refused with what was wrong first.
fn removal_refusal(draft: &Value, removed: &[Value], counts: &Value) -> Option<String> {
    let declared: Vec<&Value> = list(draft, "removes").iter().collect();
    let is_declared = |id: Option<&Value>| declared.iter().any(|named| same(Some(named), id));
    let undeclared: Vec<&Value> = removed
        .iter()
        .filter(|step| !is_declared(field(step, "id")))
        .collect();
    let contradicted: Vec<&Value> = list(draft, "steps")
        .iter()
        .filter(|step| is_declared(field(step, "id")))
        .collect();
    if undeclared.is_empty() && contradicted.is_empty() {
        return None;
    }
    let mut lines = vec![
        "This graph was refused rather than offered, over what it says it removes.".to_owned(),
        String::new(),
    ];
    if !undeclared.is_empty() {
        let these = if undeclared.len() == 1 { "it" } else { "them" };
        lines.push(format!(
            "Dropped without being declared: {}.",
            undeclared
                .iter()
                .map(|step| format!(
                    "**{}**{}",
                    template(field(step, "name")),
                    holding_phrase(counts, &template(field(step, "id")))
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        lines.push(String::new());
        lines.push(format!(
            "A draft is the whole board: every step it does not name is a step it removes. So removing one is something to \
             **declare** — its id in `removes` — rather than something to achieve by leaving it out. Otherwise forgetting a \
             step and deciding to delete it are the same gesture, and nobody approving the card can tell which one they are \
             being shown. If you meant to keep {these}, put {these} back in `steps`; if you meant to remove {these}, name \
             {these} in `removes` and propose the graph again."
        ));
        lines.push(String::new());
    }
    if !contradicted.is_empty() {
        lines.push(format!(
            "Kept and removed at once: {}, named in `removes` and also listed in `steps`.",
            contradicted
                .iter()
                .map(|step| format!("**{}**", template(field(step, "name"))))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        lines.push(String::new());
        lines.push(
            "A step in `steps` survives; a step in `removes` is deleted. Naming one in both says two incompatible things, and \
             neither of them is a graph anybody meant. Take it out of whichever list is wrong and propose again."
                .to_owned(),
        );
        lines.push(String::new());
    }
    Some(trim_end(&lines.join("\n")))
}

/// `traversalLimitWords(limit)` (EO-921): a route's traversal limit in a card's words.
fn traversal_limit_words(limit: &Value) -> String {
    if limit.is_null() || is_undefined(limit) {
        return "none".to_owned();
    }
    let count = limit.as_f64();
    format!(
        "{} time{} since a person last commented",
        template(Some(limit)),
        if count == Some(1.0) { "" } else { "s" }
    )
}

/// `renderRouteDiff(draft, before, steps)`: added, retargeted and dropped edges, and changed
/// limits, named by what a person sees rather than by id.
fn render_route_diff(routes: &[Value], before: &[Value], steps: &[Value]) -> Vec<String> {
    let name_of = |id: Option<&Value>| -> String {
        if is(id, USER_ATTENTION_TARGET) {
            return "You".to_owned();
        }
        if is(id, TERMINAL_TARGET) {
            return "the terminal step".to_owned();
        }
        steps
            .iter()
            .find(|step| same(field(step, "id"), id))
            .and_then(|step| field(step, "name"))
            .map_or_else(|| template(id), |name| template(Some(name)))
    };
    let key = |route: &Value| {
        format!(
            "{}\u{0}{}",
            template(field(route, "fromStepId")),
            template(field(route, "resultKey"))
        )
    };
    let mut before_by_key: HashMap<String, &Value> = HashMap::new();
    for route in before {
        before_by_key.insert(key(route), route);
    }
    let after_keys: HashSet<String> = routes.iter().map(key).collect();
    let mut lines = Vec::new();
    for route in routes {
        let was = before_by_key.get(&key(route)).copied();
        let limit =
            settled_traversal_limit(route, was.and_then(|was| field(was, "traversalLimit")));
        let from = name_of(field(route, "fromStepId"));
        let result = template(field(route, "resultKey"));
        let Some(was) = was else {
            lines.push(format!(
                "- {from} / {result} → {}{}",
                name_of(field(route, "target")),
                if limit.is_null() {
                    String::new()
                } else {
                    format!(" · limit: {}", traversal_limit_words(&limit))
                }
            ));
            continue;
        };
        if !same(field(was, "target"), field(route, "target")) {
            lines.push(format!(
                "- {from} / {result} → {} → {}",
                name_of(field(was, "target")),
                name_of(field(route, "target"))
            ));
        }
        if !same(field(was, "traversalLimit"), Some(&limit)) {
            lines.push(format!(
                "- {from} / {result} — limit: {} → {}",
                traversal_limit_words(field(was, "traversalLimit").unwrap_or(&Value::Null)),
                traversal_limit_words(&limit)
            ));
        }
    }
    for route in before {
        if !after_keys.contains(&key(route)) {
            lines.push(format!(
                "- {} / {} — no longer routed",
                name_of(field(route, "fromStepId")),
                template(field(route, "resultKey"))
            ));
        }
    }
    lines
}

/// `changeOf(db, definition)`: what a proposed definition does to the one its role has.
fn change_of(store: &Store, definition: &Value) -> Outcome<Value> {
    let existing = get_action_definition(
        store,
        &template(field(definition, "role")),
        &template(field(definition, "action")),
    )?;
    core_schemas_actiondefinition_rs::port::proposed_action_change(
        existing.unwrap_or_else(eo_js::undefined_value),
        definition.clone(),
    )
    .map_err(thrown)
}

/// `renderProposedAction(db, pipelineId, definition)` (EO-426): one proposed definition as the
/// card says it, a change naming the keys it adds and removes and the steps elsewhere it reaches.
fn render_proposed_action(
    store: &Store,
    pipeline_id: &str,
    definition: &Value,
) -> Outcome<Vec<String>> {
    let change = change_of(store, definition)?;
    let named = format!(
        "{} / {}",
        template(field(definition, "role")),
        template(field(definition, "action"))
    );
    let about = match field(definition, "description") {
        Some(Value::String(description)) if description.is_empty() => String::new(),
        description => format!(" — {}", template(description)),
    };
    let keys = list(definition, "results")
        .iter()
        .map(|result| {
            format!(
                "`{}` ({})",
                template(field(result, "key")),
                template(field(result, "label"))
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let properties = field(definition, "fields").and_then(|fields| field(fields, "properties"));
    let field_names = match properties {
        Some(properties @ (Value::Object(_) | Value::Array(_))) => object_keys(properties),
        _ => Vec::new(),
    };
    let mut returns = vec![format!("  Returns: {keys}")];
    if !field_names.is_empty() {
        returns.push(format!(
            "  Extra answer fields: {}",
            field_names
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    match text(&change, "kind") {
        Some("same") => {
            let mut lines = vec![format!("**Action** {named}{about}")];
            lines.extend(returns);
            lines.push(
                "  Already defined exactly this way; publishing changes nothing about it."
                    .to_owned(),
            );
            return Ok(lines);
        }
        Some("new") => {
            let mut lines = vec![format!("**New action** {named}{about}")];
            lines.extend(returns);
            return Ok(lines);
        }
        _ => {}
    }

    let quoted = |keys: &[Value]| {
        keys.iter()
            .map(|key| format!("`{}`", template(Some(key))))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut lines = vec![
        format!("**Changed action** {named}{about}"),
        "  Changes a definition this role already has.".to_owned(),
    ];
    lines.extend(returns);
    let (added, removed) = (list(&change, "added"), list(&change, "removed"));
    lines.push(if added.is_empty() && removed.is_empty() {
        "  Adds no result keys and removes none; its description, labels or fields change."
            .to_owned()
    } else {
        format!(
            "  Adds: {} · Removes: {}",
            if added.is_empty() {
                "nothing".to_owned()
            } else {
                quoted(added)
            },
            if removed.is_empty() {
                "nothing".to_owned()
            } else {
                quoted(removed)
            }
        )
    });
    let elsewhere: Vec<Value> = action_used_by(
        store,
        &template(field(definition, "role")),
        &template(field(definition, "action")),
    )?
    .into_iter()
    .filter(|used| {
        text(used, "pipelineId") != Some(pipeline_id) || field(used, "finishing").is_some()
    })
    .collect();
    if !elsewhere.is_empty() {
        lines.push(format!(
            "  Also used by: {}",
            elsewhere
                .iter()
                .map(describe_action_use)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(lines)
}

/// `renderDraft(db, pipelineId, output, options)`: the card a person reads before applying a
/// draft (`Ok(body)`), or why there is none (`Err(reason)`) — a diff rather than the whole graph,
/// with the items each changed step holds named.
pub fn render_draft(
    deps: Deps<'_>,
    pipeline_id: &str,
    output: &Value,
    options: &RenderDraftOptions,
) -> Outcome<Result<String, String>> {
    let store = deps.store;
    let Some(draft) = given(output, "draft").filter(|draft| crate::ported::js::truthy(draft))
    else {
        return Ok(Err("That turn proposed no changes.".to_owned()));
    };
    let creating = options.new_pipeline_name.as_deref();
    if creating.is_none() && get_pipeline(store, pipeline_id)?.is_none() {
        return Ok(Err("That pipeline no longer exists.".to_owned()));
    }

    let modules = list(output, "modules");
    let untested: Vec<&Value> = modules
        .iter()
        .filter(|module| list(module, "tests").is_empty())
        .collect();
    if !untested.is_empty() {
        return Ok(Err(format!(
            "{} {} no test cases. {PROPOSED_MODULE_NEEDS_TESTS}",
            untested
                .iter()
                .map(|module| format!("\"{}\"", template(field(module, "name"))))
                .collect::<Vec<_>>()
                .join(", "),
            if untested.len() == 1 { "has" } else { "have" }
        )));
    }

    let proposed_actions = list(output, "actions");
    let definitions = with_proposed_actions(deps, proposed_actions)?;
    if !definitions.ok {
        let mut lines = vec![
            "This draft was refused rather than offered, because an action definition it proposes cannot be saved:".to_owned(),
            String::new(),
        ];
        lines.extend(
            definitions
                .problems
                .iter()
                .map(|problem| format!("- {problem}")),
        );
        lines.push(String::new());
        lines.push(
            "_Nothing was written. Fix the definition in `actions` and propose the draft again._"
                .to_owned(),
        );
        return Ok(Err(lines.join("\n")));
    }

    let problems = validate_draft(
        deps,
        pipeline_id,
        draft,
        modules,
        &ValidateDraftOptions {
            actions: proposed_actions,
            unapproved_modules_as_present: options.unapproved_modules_as_present,
        },
    )?;
    let blocking: Vec<&Value> = problems
        .iter()
        .filter(|problem| text(problem, "severity") == Some("error"))
        .collect();
    if !blocking.is_empty() {
        let mut lines = vec![
            "This graph cannot be published as proposed:".to_owned(),
            String::new(),
        ];
        lines.extend(
            blocking
                .iter()
                .map(|problem| format!("- {}", template(field(problem, "message")))),
        );
        lines.push(String::new());
        lines.push("_Fix these and propose it again._".to_owned());
        return Ok(Err(lines.join("\n")));
    }

    let agents = list_agents(store)?;
    let binder = draft_agent_binder(store, pipeline_id)?;
    let routes = list(draft, "routes");
    let draft_steps = list(draft, "steps");
    let mut card = Card {
        deps,
        agents,
        binder,
        step_names: Value::Null,
        routes,
    };
    let before: Vec<Value> = list_steps_for_pipeline(store, pipeline_id)?
        .into_iter()
        .filter(|step| !field(step, "offBoard").is_some_and(crate::ported::js::truthy))
        .map(|step| {
            let agent = if is(field(&step, "type"), "agent") {
                card.agent_name(field(&step, "agentId").unwrap_or(&Value::Null))
            } else {
                Value::Null
            };
            let mut named = match step {
                Value::Object(fields) => fields,
                _ => Map::new(),
            };
            named.insert("agent".into(), agent);
            Value::Object(named)
        })
        .collect();
    let mut before_by_id: HashMap<String, &Value> = HashMap::new();
    for step in &before {
        before_by_id.insert(template(field(step, "id")), step);
    }
    let mut names: Vec<(Value, Value)> = Vec::new();
    for step in before.iter().chain(draft_steps) {
        let id = field(step, "id")
            .cloned()
            .unwrap_or_else(eo_js::undefined_value);
        let name = field(step, "name")
            .cloned()
            .unwrap_or_else(eo_js::undefined_value);
        match names.iter_mut().find(|(held, _)| *held == id) {
            Some(entry) => entry.1 = name,
            None => names.push((id, name)),
        }
    }
    card.step_names = json!({
        "$map": names.into_iter().map(|(id, name)| json!([id, name])).collect::<Vec<_>>()
    });
    let after_ids: HashSet<String> = draft_steps
        .iter()
        .map(|step| template(field(step, "id")))
        .collect();
    let before_routes = list_routes_for_pipeline(store, pipeline_id)?;

    let counts = item_counts(store)?;
    let mut lines = vec![template(field(draft, "rationale")), String::new()];
    if let Some(creating) = creating {
        lines.push(format!("**New pipeline** {creating}"));
        lines.push(String::new());
    }

    let added: Vec<&Value> = draft_steps
        .iter()
        .filter(|step| !before_by_id.contains_key(&template(field(step, "id"))))
        .collect();
    let removed: Vec<Value> = before
        .iter()
        .filter(|step| !after_ids.contains(&template(field(step, "id"))))
        .cloned()
        .collect();
    let catalog = list_modules(store)?;
    let mut changed: Vec<&Value> = Vec::new();
    for step in draft_steps {
        let Some(was) = before_by_id.get(&template(field(step, "id"))) else {
            continue;
        };
        if !changes_of(was, &card.named(step)?).is_empty()
            || !card.settings_of(step, was, &catalog, modules)?.is_empty()
        {
            changed.push(step);
        }
    }

    if let Some(refusal) = removal_refusal(draft, &removed, &counts) {
        return Ok(Err(refusal));
    }

    let run_by = |step: &Value| {
        if is(field(step, "type"), "agent")
            && !field(step, "isTerminal").is_some_and(crate::ported::js::truthy)
        {
            format!(" ({})", describe_step(step))
        } else {
            String::new()
        }
    };
    if !added.is_empty() {
        lines.push("**Added**".to_owned());
        lines.push(String::new());
        for step in &added {
            lines.push(format!(
                "- {} — {}{}",
                template(field(step, "name")),
                describe_step(&card.named(step)?),
                card.limits_of(step)?
            ));
        }
        lines.push(String::new());
    }
    if !changed.is_empty() {
        lines.push("**Changed**".to_owned());
        lines.push(String::new());
        for step in &changed {
            let Some(was) = before_by_id.get(&template(field(step, "id"))) else {
                continue;
            };
            let now = card.named(step)?;
            let sentence = changes_of(was, &now);
            let who = if describe_step(was) == describe_step(&now) {
                run_by(&now)
            } else {
                String::new()
            };
            lines.push(format!(
                "- {}{who}{}{}",
                template(field(was, "name")),
                if sentence.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", sentence.join("; "))
                },
                holding(&counts, &template(field(step, "id")))
            ));
            for change in card.settings_of(step, was, &catalog, modules)? {
                lines.push(format!("  - {change}"));
            }
        }
        lines.push(String::new());
    }
    if !removed.is_empty() {
        lines.push("**Removed**".to_owned());
        lines.push(String::new());
        for step in &removed {
            lines.push(format!(
                "- {}{}{}",
                template(field(step, "name")),
                run_by(step),
                holding(&counts, &template(field(step, "id")))
            ));
        }
        lines.push(String::new());
    }

    let every_step: Vec<Value> = draft_steps.iter().chain(&before).cloned().collect();
    let route_lines = render_route_diff(routes, &before_routes, &every_step);
    if !route_lines.is_empty() {
        lines.push("**Routing**".to_owned());
        lines.push(String::new());
        lines.extend(route_lines.iter().cloned());
        lines.push(String::new());
    }

    let pipeline = get_pipeline(store, pipeline_id)?;
    let entry_was = pipeline
        .as_ref()
        .and_then(|pipeline| field(pipeline, "entryStepId"))
        .cloned()
        .unwrap_or(Value::Null);
    let entry = field(draft, "entryStepId");
    let entry_moved = !same(Some(&entry_was), entry);
    if entry_moved {
        let name = draft_steps
            .iter()
            .find(|step| same(field(step, "id"), entry))
            .and_then(|step| field(step, "name"))
            .filter(|name| !nullish(Some(name)))
            .or(entry);
        lines.push(format!("**Work now enters at** {}", template(name)));
        lines.push(String::new());
    }
    let pipeline_field = |key: &str| pipeline.as_ref().and_then(|pipeline| field(pipeline, key));
    let renamed = creating.is_none()
        && given(draft, "name").is_some()
        && !same(field(draft, "name"), pipeline_field("name"));
    if renamed {
        lines.push(format!("**Renamed to** {}", template(field(draft, "name"))));
        lines.push(String::new());
    }
    let entry_rules = given(draft, "entryRules");
    let rules_changed = match entry_rules {
        None => false,
        Some(rules) => {
            let held = if creating.is_none() {
                or(pipeline_field("entryRules"), || json!([]))
            } else {
                json!([])
            };
            stringify(Some(rules)) != stringify(Some(&held))
        }
    };
    if let Some(rules) = entry_rules.filter(|_| rules_changed) {
        let module_names: Vec<Value> = list_modules(store)?
            .iter()
            .map(|module| {
                json!([
                    field(module, "id").cloned().unwrap_or(Value::Null),
                    field(module, "name").cloned().unwrap_or(Value::Null)
                ])
            })
            .collect();
        let module_names = json!({ "$map": module_names });
        let rules = rules.as_array().map(Vec::as_slice).unwrap_or_default();
        let mut words = Vec::new();
        for rule in rules {
            words.push(template(Some(
                &core_entryrules_rs::port::entry_rule_words(
                    rule.clone(),
                    Some(entry_rule_kinds()),
                    Some(module_names.clone()),
                )
                .map_err(thrown)?,
            )));
        }
        lines.push(if rules.is_empty() {
            "**Entry rules removed** — work enters with nothing asked of it".to_owned()
        } else {
            format!("**To enter, work needs** {}", words.join(", "))
        });
        lines.push(String::new());
    }
    let icon = given(draft, "icon");
    let icon_changed =
        icon.is_some() && (creating.is_some() || !same(icon, pipeline_field("icon")));
    if icon_changed {
        lines.push(if creating.is_some() {
            format!("**Icon** {}", template(icon))
        } else {
            let was = pipeline_field("icon");
            format!(
                "**Icon** {} → {}",
                if nullish(was) {
                    "the default".to_owned()
                } else {
                    template(was)
                },
                template(icon)
            )
        });
        lines.push(String::new());
    }
    let restored = given(draft, "restoredFrom");
    if let Some(restored) = restored {
        let version = template(Some(restored));
        lines.push(format!(
            "**Restores version {version}** — publishing files it as a new version, and puts back who each person step waited on in v{version}."
        ));
        lines.push(String::new());
    }

    let new_agents = list(output, "agents");
    for agent in new_agents {
        let summary = core_domain_rs::port::summarize_instructions(
            text(agent, "instructions").unwrap_or_default().to_owned(),
        )
        .map_err(thrown)?;
        lines.push(format!(
            "**New agent** {} ({}, {}) — {}",
            template(field(agent, "name")),
            template(field(agent, "role")),
            template(field(agent, "provider")),
            if summary.is_null() {
                "no summary".to_owned()
            } else {
                template(Some(&summary))
            }
        ));
    }
    if !new_agents.is_empty() {
        lines.push(String::new());
    }
    let runtimes = list(output, "runtimes");
    for runtime in runtimes {
        lines.push(format!(
            "**Needs runtime** {} — {}",
            template(field(runtime, "id")),
            template(field(runtime, "why"))
        ));
    }
    if !runtimes.is_empty() {
        lines.push(String::new());
    }
    for module in modules {
        let manifest = field(module, "manifest").unwrap_or(&Value::Null);
        let needs = field(manifest, "needs").unwrap_or(&Value::Null);
        let mut wants: Vec<String> = list(needs, "bin")
            .iter()
            .chain(list(needs, "env"))
            .map(joined_element)
            .collect();
        if field(needs, "network").is_some_and(crate::ported::js::truthy) {
            wants.push("network".to_owned());
        }
        lines.push(format!(
            "**New module** {} — {}",
            template(field(module, "name")),
            template(field(module, "description"))
        ));
        lines.push(format!(
            "  Needs: {} · returns {}",
            if wants.is_empty() {
                "nothing outside the worktree".to_owned()
            } else {
                wants.join(", ")
            },
            list(manifest, "results")
                .iter()
                .map(joined_element)
                .collect::<Vec<_>>()
                .join(", ")
        ));
        lines.push(format!(
            "  Why a module: {}",
            template(field(module, "why"))
        ));
        lines.push(format!(
            "  Tests: {}",
            list(module, "tests")
                .iter()
                .map(|test| template(field(test, "description")))
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    if !modules.is_empty() {
        lines.push(String::new());
    }

    let mut action_lines = Vec::new();
    for definition in &definitions.definitions {
        action_lines.extend(render_proposed_action(store, pipeline_id, definition)?);
    }
    if !action_lines.is_empty() {
        lines.extend(action_lines);
        lines.push(String::new());
    }
    let mut changes_an_action = false;
    for definition in &definitions.definitions {
        if text(&change_of(store, definition)?, "kind") != Some("same") {
            changes_an_action = true;
            break;
        }
    }

    let warnings: Vec<&Value> = problems
        .iter()
        .filter(|problem| text(problem, "severity") == Some("warning"))
        .collect();
    if !warnings.is_empty() {
        lines.push("**Worth knowing**".to_owned());
        lines.push(String::new());
        lines.extend(
            warnings
                .iter()
                .map(|problem| format!("- {}", template(field(problem, "message")))),
        );
        lines.push(String::new());
    }

    let pipeline_changed = renamed || icon_changed || rules_changed || restored.is_some();
    if added.is_empty()
        && changed.is_empty()
        && removed.is_empty()
        && route_lines.is_empty()
        && !entry_moved
        && !changes_an_action
        && !pipeline_changed
    {
        return Ok(Err(
            "That draft is identical to the pipeline as it stands, so there is nothing to apply."
                .to_owned(),
        ));
    }
    Ok(Ok(trim_end(&lines.join("\n"))))
}

// ── Context ─────────────────────────────────────────────────────────

/// `architectAgent(db)`: the system agent, where one is dispatchable (enabled, not archived).
pub fn architect_agent(store: &Store) -> Outcome<Option<Value>> {
    Ok(list_agents(store)?.into_iter().find(|agent| {
        text(agent, "role") == Some(SYSTEM_ROLE)
            && field(agent, "enabled") == Some(&Value::Bool(true))
            && field(agent, "archivedAt") == Some(&Value::Null)
    }))
}

/// `itemCounts(db)`: the live items each step holds now, archived ones left out.
pub fn item_counts(store: &Store) -> Outcome<Value> {
    store.read(|connection| {
        let mut counts = Map::new();
        for row in all(
            connection,
            "SELECT step_id FROM items WHERE items.archived_at IS NULL",
            &[],
        )? {
            let step = crate::core::store::sql::js(&row[0]);
            let Value::String(step) = step else { continue };
            let held = counts
                .get(&step)
                .and_then(Value::as_u64)
                .unwrap_or_default();
            counts.insert(step, json!(held + 1));
        }
        Ok(Value::Object(counts))
    })
}

/// `holdingPhrase(counts, stepId)`: the count as a clause inside a sentence, zero said in words.
pub fn holding_phrase(counts: &Value, step_id: &str) -> String {
    let count = field(counts, step_id)
        .and_then(Value::as_f64)
        .unwrap_or_default();
    if count == 0.0 {
        return ", holding nothing".to_owned();
    }
    format!(
        ", holding {} ticket{}",
        number(count),
        if count == 1.0 { "" } else { "s" }
    )
}
