//! `packages/engine/src/pipelineValidation.ts`, native: `validatePipeline`, and the two
//! exports that share its webhook classification, `webhookReach` and `outsideReachByStep`.
//!
//! The pipeline graph is data (invariant 7): a `qa` step inserted between two others, with the
//! routes into and out of it, is judged here as any step is, and nothing in this file names a
//! step. The registry, the module catalogue and the item types arrive as data, `Map`s as JSON
//! carries them. `webhookReach`'s `moduleOf` is the one callback, a closure here.
//!
//! `hasBlockingProblem` is `rust/pipelinevalidation-rs`'s; the sentences the core already
//! has ports for (`stepHoldsItemsMessage`, `timeLimitBoundProblem`, `moduleInputProblems`,
//! `moduleAtPin`) are reused from theirs.

use crate::entry_rules::entry_rule_problems;
use crate::js::{
    JsResult, de_opt_number, defined, field, is, is_null, join, key, map_get, map_has, map_pairs,
    text, truthy,
};
use crate::step_brief::brief_problems;
use eo_js::Js;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

// recorded-literal: the constants USER_ATTENTION_TARGET and TERMINAL_TARGET from @eo/core
const USER_ATTENTION_TARGET: &str = "user_attention";
const TERMINAL_TARGET: &str = "terminal";
// recorded-literal: the constant WAITING_RESULT from @eo/core
const WAITING_RESULT: &str = "waiting";
// recorded-literal: the constant VERIFICATION_FAILED_RESULT from @eo/core
const VERIFICATION_FAILED_RESULT: &str = "verification_failed";
// recorded-literal: the constant ENGINE_RESULTS from @eo/core
const ENGINE_RESULTS: [&str; 4] = [
    "needs_user_input",
    "escalation",
    "verification_failed",
    "unchanged_since_approval",
];
// recorded-literal: the constant DEFAULT_MODULE_TIMEOUT_MS from @eo/core
const DEFAULT_MODULE_TIMEOUT_MS: f64 = 600_000.0;
// recorded-literal: the constant MIN_WATCH_INTERVAL_MINUTES from @eo/core
const MIN_WATCH_INTERVAL_MINUTES: f64 = 1.0;

/// `error` blocks the save; `warning` is worth saying.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// `WorkflowProblem`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowProblem {
    pub severity: Severity,
    pub state_id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_key: Option<Value>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holds_items: Option<Value>,
}

impl WorkflowProblem {
    fn new(severity: Severity, state_id: Value, message: String) -> Self {
        WorkflowProblem {
            severity,
            state_id,
            result_key: None,
            message,
            holds_items: None,
        }
    }

    fn error(state_id: Value, message: String) -> Self {
        Self::new(Severity::Error, state_id, message)
    }

    fn warning(state_id: Value, message: String) -> Self {
        Self::new(Severity::Warning, state_id, message)
    }

    fn on(mut self, result_key: Value) -> Self {
        self.result_key = defined(result_key);
        self
    }
}

/// `ValidatePipelineInput`. A field the TypeScript defaults is `None` here and defaulted the
/// same way.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatePipelineInput {
    pub steps: Vec<Value>,
    pub routes: Vec<Value>,
    #[serde(default = "crate::js::undefined")]
    pub entry_step_id: Value,
    #[serde(default)]
    pub agents: Vec<Value>,
    #[serde(default = "crate::js::undefined")]
    pub project_id: Value,
    #[serde(default = "empty_object")]
    pub item_count_by_step: Value,
    #[serde(default)]
    pub archived_count_by_step: Option<Value>,
    #[serde(default)]
    pub existing_steps: Vec<Value>,
    #[serde(default)]
    pub modules: Option<Vec<Value>>,
    #[serde(default)]
    pub steps_elsewhere: Option<Vec<Value>>,
    #[serde(default)]
    pub incoming_hand_offs: Option<Vec<Value>>,
    #[serde(default, deserialize_with = "de_opt_number")]
    pub run_timeout_ms: Option<f64>,
    pub registry: Value,
    #[serde(default)]
    pub entry_reached_by_webhook: Option<bool>,
    #[serde(default)]
    pub side_effecting_servers_by_step: Option<Value>,
    #[serde(default)]
    pub webhook_unattended: Option<bool>,
    #[serde(default)]
    pub trial_granted_module_ids: Option<Vec<Value>>,
    #[serde(default)]
    pub module_versions: Option<Value>,
    #[serde(default)]
    pub entry_rules: Option<Vec<Value>>,
    #[serde(default)]
    pub item_types: Option<Value>,
}

fn empty_object() -> Value {
    json!({})
}

/// An id-keyed lookup of the steps (`new Map(steps.map(step => [step.id, step]))`).
struct ById<'v>(HashMap<String, &'v Value>);

impl<'v> ById<'v> {
    fn of(steps: &'v [Value]) -> JsResult<Self> {
        let mut map = HashMap::new();
        for step in steps {
            map.insert(key(&Js::of(step).get("id")?), step);
        }
        Ok(ById(map))
    }
    fn get(&self, id: &Js<'_>) -> Option<&'v Value> {
        self.0.get(&key(id)).copied()
    }
    fn has(&self, id: &Js<'_>) -> bool {
        self.0.contains_key(&key(id))
    }
}

fn by_position(steps: &[Value]) -> JsResult<Vec<&Value>> {
    let mut ordered: Vec<&Value> = steps.iter().collect();
    eo_js::sort_by_number_field(&mut ordered, "position")?;
    Ok(ordered)
}

fn outgoing<'r>(routes: &'r [Value], step: &Value) -> JsResult<Vec<&'r Value>> {
    let id = Js::of(step).get("id")?.to_value();
    let mut out = Vec::new();
    for route in routes {
        if Js::of(route).get("fromStepId")?.strict_eq(&Js::of(&id)) {
            out.push(route);
        }
    }
    Ok(out)
}

/// `onwardFrom`: where an item on this step goes next, by the rule the scheduler follows.
fn onward_from(step: &Value, ordered: &[&Value], routes: &[Value]) -> JsResult<Vec<Value>> {
    let outgoing = outgoing(routes, step)?;
    if outgoing.is_empty() {
        let position = Js::of(step).get("position")?.to_value();
        for candidate in ordered {
            if eo_js::gt(&Js::of(candidate).get("position")?, &Js::of(&position)) {
                return Ok(vec![field(candidate, "id")?]);
            }
        }
        return Ok(Vec::new());
    }
    let mut targets = Vec::new();
    for route in outgoing {
        let target = Js::of(route).get("target")?.to_value();
        let target_js = Js::of(&target);
        if target_js.is_str(USER_ATTENTION_TARGET) {
            continue;
        }
        if target_js.is_str(TERMINAL_TARGET) {
            for candidate in ordered {
                if truthy(candidate, "isTerminal")? {
                    targets.push(field(candidate, "id")?);
                    break;
                }
            }
            continue;
        }
        targets.push(target);
    }
    Ok(targets)
}

/// `reachableFrom`: every step reachable from `start` by following routes.
fn reachable_from(start: &Value, steps: &[Value], routes: &[Value]) -> JsResult<HashSet<String>> {
    let ordered = by_position(steps)?;
    let by_id = ById::of(steps)?;
    let mut seen = HashSet::from([key(&Js::of(start))]);
    let mut queue = vec![start.clone()];
    while let Some(id) = queue.pop() {
        let Some(step) = by_id.get(&Js::of(&id)) else {
            continue;
        };
        if truthy(step, "isTerminal")? {
            continue;
        }
        for target in onward_from(step, &ordered, routes)? {
            let k = key(&Js::of(&target));
            if seen.contains(&k) || !by_id.has(&Js::of(&target)) {
                continue;
            }
            seen.insert(k);
            queue.push(target);
        }
    }
    Ok(seen)
}

/// `registry.builtins.get(action)?.[flag] === true`.
fn builtin_flag(registry: &Value, action: &Value, flag: &str) -> JsResult<bool> {
    if Js::of(action).is_null() {
        return Ok(false);
    }
    let builtins = field(registry, "builtins")?;
    Ok(match map_get(&builtins, &Js::of(action)) {
        Some(entry) if !Js::of(entry).is_nullish() => {
            Js::of(entry).get(flag)?.strict_eq(&Js::owned(json!(true)))
        }
        _ => false,
    })
}

/// `actionFactsFor` (`packages/core/src/registry/index.ts`): the role's own definition first,
/// then what its pack ships, then any pack's action of that name.
fn action_facts_for(registry: &Value, role: &Value, action: &Value) -> JsResult<Option<Value>> {
    let action = Js::of(action);
    let actions_of = |entry: &Value| -> JsResult<Option<Value>> {
        let entry = Js::of(entry);
        if entry.is_nullish() {
            return Ok(None);
        }
        let actions = entry.get("actions")?.to_value();
        Ok(map_get(&actions, &action).cloned())
    };
    let role_js = Js::of(role);
    let roles = field(registry, "roles")?;
    if !role_js.is_nullish() {
        let role_actions = field(registry, "roleActions")?;
        let own = match map_get(&role_actions, &role_js) {
            Some(defined) if !Js::of(defined).is_nullish() => map_get(defined, &action).cloned(),
            _ => None,
        };
        let own = match own.filter(|v| !Js::of(v).is_undefined()) {
            Some(own) => Some(own),
            None => match map_get(&roles, &role_js) {
                Some(entry) => actions_of(entry)?,
                None => None,
            },
        };
        if let Some(own) = own.filter(|v| !Js::of(v).is_undefined()) {
            return Ok(Some(own));
        }
    }
    for (_, entry) in map_pairs(&roles) {
        if let Some(shipped) = actions_of(&entry)?.filter(|v| !Js::of(v).is_undefined()) {
            return Ok(Some(shipped));
        }
    }
    Ok(None)
}

/// Port of `webhookReach` (EO-334, EO-435): whether running this step sends outside EO, or
/// creates work from what arrived. `module_of` is the module the step runs as its pin makes it,
/// `undefined` for none.
pub fn webhook_reach(
    step: &Value,
    registry: &Value,
    module_of: &dyn Fn(&Value) -> JsResult<Value>,
    side_effecting_servers_by_step: &Value,
) -> JsResult<Option<&'static str>> {
    let servers = if Js::of(side_effecting_servers_by_step).is_undefined() {
        Value::Object(Map::new())
    } else {
        side_effecting_servers_by_step.clone()
    };
    let step_id = Js::of(step).get("id")?.to_js_string();
    let listed = Js::of(&servers).get(&step_id)?.to_value();
    let listed = if Js::of(&listed).is_nullish() {
        json!([])
    } else {
        listed
    };
    if eo_js::gt(&Js::of(&listed).get("length")?, &Js::owned(json!(0))) {
        return Ok(Some("sends"));
    }
    if is(step, "type", "builtin")? {
        let action = field(step, "entryAction")?;
        return Ok(if builtin_flag(registry, &action, "sideEffects")? {
            Some("sends")
        } else {
            None
        });
    }
    if is(step, "type", "module")? && !is_null(step, "entryAction")? {
        let module = module_of(step)?;
        let manifest = if Js::of(&module).is_nullish() {
            Value::Null
        } else {
            field(&module, "manifest")?
        };
        if Js::of(&manifest).is_nullish() {
            return Ok(None);
        }
        if Js::of(&manifest)
            .get("sideEffects")?
            .strict_eq(&Js::owned(json!(true)))
        {
            return Ok(Some("sends"));
        }
        let needs = field(&manifest, "needs")?;
        if !Js::of(&needs).is_nullish()
            && Js::of(&needs)
                .get("create")?
                .strict_eq(&Js::owned(json!(true)))
        {
            return Ok(Some("creates"));
        }
    }
    Ok(None)
}

/// `moduleAtPin(module, version, versions).module`, as `rust/modulepins-rs` ports it.
fn module_at_pin(module: &Value, version: &Value, versions: Option<&Value>) -> JsResult<Value> {
    modulepins_rs::port::module_at_pin(
        module.clone(),
        version.clone(),
        versions.cloned().unwrap_or_else(crate::js::undefined),
    )
}

/// A module catalogue by id.
fn modules_by_id(modules: &[Value]) -> JsResult<HashMap<String, &Value>> {
    let mut map = HashMap::new();
    for module in modules {
        map.insert(key(&Js::of(module).get("id")?), module);
    }
    Ok(map)
}

/// The module a step runs as its pin makes it, or `undefined` (`ModuleOf`).
fn pinned_module(
    step: &Value,
    by_id: &HashMap<String, &Value>,
    versions: Option<&Value>,
    module_steps_only: bool,
) -> JsResult<Value> {
    if module_steps_only && !is(step, "type", "module")? {
        return Ok(crate::js::undefined());
    }
    let action = Js::of(step).get("entryAction")?.to_value();
    if Js::of(&action).is_null() {
        return Ok(crate::js::undefined());
    }
    let Some(module) = by_id.get(&key(&Js::of(&action))) else {
        return Ok(crate::js::undefined());
    };
    let pinned = module_at_pin(module, &field(step, "moduleVersion")?, versions)?;
    field(&pinned, "module")
}

/// Port of `outsideReachByStep` (EO-584): per step, whether it sends or creates outside EO.
pub fn outside_reach_by_step(input: &Value) -> JsResult<Value> {
    let this = Js::of(input);
    let modules = this.get("modules")?.to_value();
    let modules = if Js::of(&modules).is_undefined() {
        Vec::new()
    } else {
        Js::of(&modules).array_for("map", "input.modules")?.to_vec()
    };
    let by_id = modules_by_id(&modules)?;
    let versions = defined(this.get("moduleVersions")?.to_value());
    let registry = this.get("registry")?.to_value();
    let servers = this.get("sideEffectingServersByStep")?.to_value();
    let servers = if Js::of(&servers).is_nullish() {
        json!({})
    } else {
        servers
    };
    let module_of = |step: &Value| pinned_module(step, &by_id, versions.as_ref(), false);
    let mut reach = Map::new();
    for step in this.get("steps")?.array_for("map", "input.steps")?.to_vec() {
        if let Some(found) = webhook_reach(&step, &registry, &module_of, &servers)? {
            reach.insert(text(&step, "id")?, json!(found));
        }
    }
    Ok(Value::Object(reach))
}

fn plural_or_one(count: usize, one: String, many: String) -> String {
    if count == 1 { one } else { many }
}

/// Port of `validatePipeline` (U-06, KAN-57): what is wrong with a proposed pipeline.
pub fn validate_pipeline(input: &ValidatePipelineInput) -> JsResult<Vec<WorkflowProblem>> {
    let mut problems: Vec<WorkflowProblem> = Vec::new();
    let steps = &input.steps;
    let routes = &input.routes;
    let registry = &input.registry;
    let modules = input.modules.clone().unwrap_or_default();
    let steps_elsewhere = input.steps_elsewhere.clone().unwrap_or_default();
    let incoming = input.incoming_hand_offs.clone().unwrap_or_default();
    let run_timeout_ms = input.run_timeout_ms.unwrap_or(DEFAULT_MODULE_TIMEOUT_MS);
    let archived = input
        .archived_count_by_step
        .clone()
        .unwrap_or_else(empty_object);
    let servers = input
        .side_effecting_servers_by_step
        .clone()
        .unwrap_or_else(empty_object);
    let item_types = match &input.item_types {
        Some(types) => types.clone(),
        None => field(registry, "itemTypes")?,
    };

    if steps.is_empty() {
        return Ok(vec![WorkflowProblem::error(
            Value::Null,
            "A pipeline needs at least one step.".into(),
        )]);
    }

    let rules = Value::Array(input.entry_rules.clone().unwrap_or_default());
    let kinds = field(registry, "entryRuleKinds")?;
    let modules_value = Value::Array(modules.clone());
    let versions_value = input
        .module_versions
        .clone()
        .unwrap_or_else(crate::js::undefined);
    for message in
        entry_rule_problems(&rules, &item_types, &kinds, &modules_value, &versions_value)?
    {
        problems.push(WorkflowProblem::error(Value::Null, message));
    }
    for brief in brief_problems(&Value::Array(steps.clone()), &item_types)? {
        problems.push(WorkflowProblem::error(brief.step_id, brief.message));
    }

    let by_id = ById::of(steps)?;
    let elsewhere_by_id = ById::of(&steps_elsewhere)?;
    let mut seen_ids: HashSet<String> = HashSet::new();
    for step in steps {
        let id = field(step, "id")?;
        if !seen_ids.insert(key(&Js::of(&id))) {
            problems.push(WorkflowProblem::error(
                id.clone(),
                format!("Two steps share the id \"{}\".", Js::of(&id).to_js_string()),
            ));
        }
        let name = Js::of(step).get("name")?.to_js_string();
        if name.trim_matches(eo_js::is_js_whitespace).is_empty() {
            problems.push(WorkflowProblem::error(
                id,
                "Every step needs a name.".into(),
            ));
        }
    }

    let mut positions: HashSet<String> = HashSet::new();
    for step in steps {
        let position = Js::of(step).get("position")?.to_value();
        if !positions.insert(key(&Js::of(&position))) {
            problems.push(WorkflowProblem::error(
                field(step, "id")?,
                format!(
                    "Position {} is used twice — the column order would be ambiguous.",
                    Js::of(&position).to_js_string()
                ),
            ));
        }
    }

    for removed in &input.existing_steps {
        let removed_id = field(removed, "id")?;
        if seen_ids.contains(&key(&Js::of(&removed_id))) {
            continue;
        }
        let id_text = Js::of(&removed_id).to_js_string();
        let count = Js::of(&input.item_count_by_step).get(&id_text)?.to_value();
        let count = if Js::of(&count).is_nullish() {
            json!(0)
        } else {
            count
        };
        if eo_js::gt(&Js::of(&count), &Js::owned(json!(0))) {
            let archived_count = Js::of(&archived).get(&id_text)?.to_value();
            let archived_count = if Js::of(&archived_count).is_nullish() {
                json!(0)
            } else {
                archived_count
            };
            let holds_items = crate::js::object([
                ("stepId", removed_id.clone()),
                ("stepName", field(removed, "name")?),
                ("count", count),
                ("archived", archived_count),
            ]);
            let message = core_stepholds_rs::port::step_holds_items_message(holds_items.clone())?;
            let mut problem = WorkflowProblem::error(removed_id.clone(), message);
            problem.holds_items = Some(holds_items);
            problems.push(problem);
        }

        let mut stranded: Vec<&Value> = Vec::new();
        for hand_off in &incoming {
            if Js::of(hand_off)
                .get("target")?
                .strict_eq(&Js::of(&removed_id))
            {
                stranded.push(hand_off);
            }
        }
        if !stranded.is_empty() {
            let named = stranded
                .iter()
                .map(|h| {
                    Ok(format!(
                        "{} · {}",
                        text(h, "pipelineName")?,
                        text(h, "label")?
                    ))
                })
                .collect::<JsResult<Vec<_>>>()?
                .join(", ");
            let removed_name = text(removed, "name")?;
            let message = plural_or_one(
                stranded.len(),
                format!(
                    "\"{removed_name}\" is where {named} hands work to. Repoint that route in {} before removing it.",
                    text(stranded[0], "pipelineName")?
                ),
                format!(
                    "\"{removed_name}\" is where {named} hand work to. Repoint those routes in their own pipelines before removing it."
                ),
            );
            problems.push(WorkflowProblem::error(removed_id, message));
        }
    }

    // ── Routes
    let mut seen_results: HashSet<String> = HashSet::new();
    for route in routes {
        let from = field(route, "fromStepId")?;
        let result_key = field(route, "resultKey")?;
        let result_text = Js::of(&result_key).to_js_string();
        if !by_id.has(&Js::of(&from)) {
            problems.push(
                WorkflowProblem::error(
                    from,
                    format!(
                        "A result \"{result_text}\" leaves a step that is not in this pipeline."
                    ),
                )
                .on(result_key),
            );
            continue;
        }
        let pair_key = format!("{}\u{0}{result_text}", Js::of(&from).to_js_string());
        if !seen_results.insert(pair_key) {
            problems.push(
                WorkflowProblem::error(
                    from.clone(),
                    format!(
                        "\"{result_text}\" is declared twice on this step — which one wins would depend on row order."
                    ),
                )
                .on(result_key.clone()),
            );
        }
        let target = Js::of(route).get("target")?.to_value();
        let target_js = Js::of(&target);
        if target_js.is_str(USER_ATTENTION_TARGET) || target_js.is_str(TERMINAL_TARGET) {
            continue;
        }
        if !by_id.has(&target_js) && !elsewhere_by_id.has(&target_js) {
            problems.push(
                WorkflowProblem::error(
                    from,
                    format!("\"{result_text}\" routes to a step that is in no pipeline."),
                )
                .on(result_key),
            );
        }
    }

    let routes_to_terminal = routes
        .iter()
        .map(|route| is(route, "target", TERMINAL_TARGET))
        .collect::<JsResult<Vec<_>>>()?
        .into_iter()
        .any(|b| b);
    let any_terminal = steps
        .iter()
        .map(|step| truthy(step, "isTerminal"))
        .collect::<JsResult<Vec<_>>>()?
        .into_iter()
        .any(|b| b);
    if routes_to_terminal && !any_terminal {
        problems.push(WorkflowProblem::error(
            Value::Null,
            "A result routes to the terminal step, but no step is marked terminal.".into(),
        ));
    }

    // ── Reachability
    let entry_js = Js::of(&input.entry_step_id);
    let entry = match (!entry_js.is_null())
        .then(|| by_id.get(&entry_js))
        .flatten()
    {
        Some(entry) => entry,
        None => by_position(steps)?[0],
    };
    let reachable = reachable_from(&field(entry, "id")?, steps, routes)?;
    for step in steps {
        if !reachable.contains(&key(&Js::of(step).get("id")?)) {
            problems.push(WorkflowProblem::warning(
                field(step, "id")?,
                format!(
                    "Nothing routes to \"{}\", so no ticket can ever reach it.",
                    text(step, "name")?
                ),
            ));
        }
    }

    let mut exits: Vec<String> = Vec::new();
    let mut add_exit = |k: String| {
        if !exits.contains(&k) {
            exits.push(k);
        }
    };
    for step in steps {
        if truthy(step, "isTerminal")? {
            add_exit(key(&Js::of(step).get("id")?));
        }
    }
    for route in routes {
        let target = Js::of(route).get("target")?.to_value();
        if by_id.has(&Js::of(route).get("fromStepId")?)
            && !by_id.has(&Js::of(&target))
            && elsewhere_by_id.has(&Js::of(&target))
        {
            add_exit(key(&Js::of(route).get("fromStepId")?));
        }
    }
    if exits.is_empty() {
        problems.push(WorkflowProblem::error(
            Value::Null,
            "No step is terminal, so nothing can ever finish — mark the last one terminal.".into(),
        ));
    } else if !exits.iter().any(|id| reachable.contains(id)) {
        problems.push(WorkflowProblem::error(
            Value::Null,
            "No terminal step can be reached from the first step — work would enter this pipeline and never finish.".into(),
        ));
    }

    let mut can_finish: HashSet<String> = HashSet::new();
    for step in steps {
        let onward = reachable_from(&field(step, "id")?, steps, routes)?;
        if exits.iter().any(|exit| onward.contains(exit)) {
            can_finish.insert(key(&Js::of(step).get("id")?));
        }
    }
    for step in steps {
        let id_key = key(&Js::of(step).get("id")?);
        if truthy(step, "isTerminal")?
            || !reachable.contains(&id_key)
            || can_finish.contains(&id_key)
        {
            continue;
        }
        problems.push(WorkflowProblem::error(
            field(step, "id")?,
            format!(
                "\"{}\" cannot reach a terminal step — a ticket arriving here would loop forever.",
                text(step, "name")?
            ),
        ));
    }

    // ── Steps
    let mut agent_by_id: HashMap<String, &Value> = HashMap::new();
    for agent in &input.agents {
        agent_by_id.insert(key(&Js::of(agent).get("id")?), agent);
    }
    let module_by_id = modules_by_id(&modules)?;
    let versions = input.module_versions.as_ref();
    let module_of = |step: &Value| pinned_module(step, &module_by_id, versions, true);
    let trial_granted: HashSet<String> = input
        .trial_granted_module_ids
        .clone()
        .unwrap_or_default()
        .iter()
        .map(|id| key(&Js::of(id)))
        .collect();

    for step in steps {
        let step_id = field(step, "id")?;
        let name = text(step, "name")?;
        if is(step, "type", "agent")? {
            let agent_id = Js::of(step).get("agentId")?.to_value();
            let agent = if Js::of(&agent_id).is_null() {
                None
            } else {
                agent_by_id.get(&key(&Js::of(&agent_id))).copied()
            };
            if Js::of(&agent_id).is_null() {
                problems.push(WorkflowProblem::error(
                    step_id.clone(),
                    format!("\"{name}\" is an agent step with no agent, so there is nobody to dispatch it to."),
                ));
            } else if let Some(agent) = agent {
                let agent_project = Js::of(agent).get("projectId")?.to_value();
                let agent_name = text(agent, "name")?;
                if !Js::of(&agent_project).is_null()
                    && !Js::of(&agent_project).strict_eq(&Js::of(&input.project_id))
                {
                    problems.push(WorkflowProblem::error(
                        step_id.clone(),
                        if Js::of(&input.project_id).is_null() {
                            format!("\"{name}\" names {agent_name}, which works for one project only, and this pipeline belongs to no project — choose a global agent.")
                        } else {
                            format!("\"{name}\" names {agent_name}, which works for another project than this pipeline's — choose this project's own agent or a global one.")
                        },
                    ));
                } else if !is_null(agent, "deletedAt")? || !is_null(agent, "archivedAt")? {
                    problems.push(WorkflowProblem::warning(
                        step_id.clone(),
                        format!(
                            "\"{name}\" names {agent_name}, which has been {} — tickets will wait there until the step names another agent.",
                            if is_null(agent, "deletedAt")? { "archived" } else { "deleted" }
                        ),
                    ));
                } else if !truthy(agent, "enabled")? {
                    problems.push(WorkflowProblem::warning(
                        step_id.clone(),
                        format!("\"{name}\" names {agent_name}, which is disabled — tickets will wait there until it is enabled or the step names another agent."),
                    ));
                }
            } else {
                problems.push(WorkflowProblem::error(
                    step_id.clone(),
                    format!("\"{name}\" names an agent this installation does not have, so there is nobody to dispatch it to. Choose another agent for it."),
                ));
            }
            let entry_action = field(step, "entryAction")?;
            if !Js::of(&entry_action).truthy() {
                problems.push(WorkflowProblem::warning(
                    step_id.clone(),
                    format!("\"{name}\" has an agent but no entry action, so the engine will not know what to ask for."),
                ));
            } else if let Some(agent) = agent {
                let role = field(agent, "role")?;
                let action_text = Js::of(&entry_action).to_js_string();
                match action_facts_for(registry, &role, &entry_action)? {
                    None => {
                        let agent_name = text(agent, "name")?;
                        let role = Js::of(&role).to_js_string();
                        problems.push(WorkflowProblem::error(
                            step_id.clone(),
                            format!(
                                "\"{name}\" asks {agent_name} for \"{action_text}\", but {agent_name}'s kind, \"{role}\", has no \"{action_text}\" action — choose an agent of a kind that has it, or define \"{action_text}\" for \"{role}\"."
                            ),
                        ));
                    }
                    Some(action) => {
                        let results = Js::of(&action)
                            .get("results")?
                            .array_for("map", "results")?
                            .to_vec();
                        problems.extend(action_result_problems(
                            step,
                            routes,
                            &action_text,
                            &results,
                        )?);
                    }
                }
            }
        }

        if is(step, "type", "builtin")? {
            let entry_action = field(step, "entryAction")?;
            let builtins = field(registry, "builtins")?;
            let declared = if Js::of(&entry_action).is_null() {
                None
            } else {
                map_get(&builtins, &Js::of(&entry_action))
                    .filter(|v| !Js::of(v).is_undefined())
                    .cloned()
            };
            match declared {
                Some(declared) => {
                    let results = Js::of(&declared)
                        .get("results")?
                        .array_for("join", "results")?
                        .to_vec();
                    let subject = Js::of(&entry_action).to_js_string();
                    problems.extend(result_problems(step, routes, &subject, &results)?);
                }
                None => {
                    let message = if Js::of(&entry_action).is_null() {
                        format!("\"{name}\" runs a built-in function but does not say which.")
                    } else {
                        let keys: Vec<Value> =
                            map_pairs(&builtins).into_iter().map(|(k, _)| k).collect();
                        format!(
                            "\"{name}\" runs \"{}\", which is not one of EO's built-in functions ({}).",
                            Js::of(&entry_action).to_js_string(),
                            join(&keys, ", ")
                        )
                    };
                    problems.push(WorkflowProblem::error(step_id.clone(), message));
                }
            }
        }

        if is(step, "type", "module")? {
            problems.extend(module_problems(
                step,
                routes,
                &module_by_id,
                versions,
                &trial_granted,
            )?);
        }
        problems.extend(decision_problems(step, routes)?);
        problems.extend(time_limit_problems(step, run_timeout_ms)?);
        problems.extend(watch_problems(step, registry, &module_of)?);
        problems.extend(waiting_route_problems(step, routes)?);
    }

    for step in steps {
        if truthy(step, "isTerminal")? && !is(step, "type", "user")? {
            problems.push(WorkflowProblem::error(
                field(step, "id")?,
                format!(
                    "\"{}\" is terminal, so nothing runs there — a step that both finishes work and does work would never be dispatched.",
                    text(step, "name")?
                ),
            ));
        }
    }

    if entry_js.is_null() {
        problems.push(WorkflowProblem::error(
            Value::Null,
            "No step is marked as where work enters this pipeline.".into(),
        ));
    } else if !by_id.has(&entry_js) {
        problems.push(WorkflowProblem::error(
            Value::Null,
            "Work enters at a step that is not in this pipeline.".into(),
        ));
    } else if by_id
        .get(&entry_js)
        .map(|step| truthy(step, "isTerminal"))
        .transpose()?
        == Some(true)
    {
        problems.push(WorkflowProblem::error(
            input.entry_step_id.clone(),
            "Work cannot enter at a terminal step — it would arrive finished.".into(),
        ));
    }

    if input.entry_reached_by_webhook.unwrap_or(false)
        && !entry_js.is_null()
        && by_id.has(&entry_js)
    {
        problems.extend(webhook_side_effect_problems(
            &input.entry_step_id,
            steps,
            routes,
            registry,
            &module_of,
            &servers,
            input.webhook_unattended.unwrap_or(false),
        )?);
    }

    Ok(problems)
}

/// `webhookSideEffectProblems` (EO-334, EO-405, EO-435): what a stranger's event reaches
/// before a person reads it.
fn webhook_side_effect_problems(
    entry_step_id: &Value,
    steps: &[Value],
    routes: &[Value],
    registry: &Value,
    module_of: &dyn Fn(&Value) -> JsResult<Value>,
    servers: &Value,
    unattended: bool,
) -> JsResult<Vec<WorkflowProblem>> {
    let mut problems = Vec::new();
    let ordered = by_position(steps)?;
    let by_id = ById::of(steps)?;
    let mut seen = HashSet::from([key(&Js::of(entry_step_id))]);
    let mut queue = vec![entry_step_id.clone()];
    while let Some(id) = queue.pop() {
        let Some(step) = by_id.get(&Js::of(&id)) else {
            continue;
        };
        let name = text(step, "name")?;
        let step_id = field(step, "id")?;
        match webhook_reach(step, registry, module_of, servers)? {
            Some("sends") => problems.push(if unattended {
                WorkflowProblem::warning(
                    step_id,
                    format!("Items arriving by webhook reach {name} without a person reading them first."),
                )
            } else {
                WorkflowProblem::error(
                    step_id,
                    format!("Cases arriving by webhook go straight to {name}. Add an approve step before {name}."),
                )
            }),
            Some(_) => problems.push(if unattended {
                WorkflowProblem::warning(
                    step_id,
                    format!("{name} creates work from what a webhook sent, with nobody asked in between."),
                )
            } else {
                WorkflowProblem::error(
                    step_id,
                    format!("{name} creates work from what a webhook sent, with nobody asked in between. Add an approve step before {name}."),
                )
            }),
            None => {}
        }
        if is(step, "type", "user")? || truthy(step, "isTerminal")? {
            continue;
        }
        for target in onward_from(step, &ordered, routes)? {
            let k = key(&Js::of(&target));
            if seen.contains(&k) || !by_id.has(&Js::of(&target)) {
                continue;
            }
            seen.insert(k);
            queue.push(target);
        }
    }
    Ok(problems)
}

/// `timeLimitProblems` (EO-162).
fn time_limit_problems(step: &Value, run_timeout_ms: f64) -> JsResult<Vec<WorkflowProblem>> {
    if is_null(step, "timeoutMs")? {
        return Ok(Vec::new());
    }
    let step_id = field(step, "id")?;
    if !is(step, "type", "module")? {
        return Ok(vec![WorkflowProblem::error(
            step_id,
            format!(
                "\"{}\" sets a time limit, which only a module step has anything to apply one to.",
                text(step, "name")?
            ),
        )]);
    }
    let bound = core_limits_rs::port::time_limit_bound_problem(crate::js::object([
        ("stepName", field(step, "name")?),
        ("timeoutMs", field(step, "timeoutMs")?),
        ("runTimeoutMs", crate::js::num(run_timeout_ms)),
    ]))?;
    Ok(bound
        .map(|message| vec![WorkflowProblem::error(step_id, message)])
        .unwrap_or_default())
}

/// `Number.isFinite(value)`: a number, and finite.
fn is_finite_number(value: &Js<'_>) -> bool {
    matches!(value.kind(), eo_js::Kind::Number(n) if n.is_finite())
}

/// `watchProblems` (EO-456, EO-505, EO-571).
fn watch_problems(
    step: &Value,
    registry: &Value,
    module_of: &dyn Fn(&Value) -> JsResult<Value>,
) -> JsResult<Vec<WorkflowProblem>> {
    if is_null(step, "watch")? {
        return run_once_problems(step, registry, module_of);
    }
    let step_id = field(step, "id")?;
    let name = text(step, "name")?;
    if !is(step, "type", "builtin")? && !is(step, "type", "module")? {
        return Ok(vec![WorkflowProblem::error(
            step_id,
            format!(
                "\"{name}\" is set to keep checking, which only a step EO runs or a step a script runs can do."
            ),
        )]);
    }
    let mut problems = Vec::new();
    let this = Js::of(step);
    let watch = this.get("watch")?;
    let every = watch.destructure("everyMinutes")?;
    let give_up = watch.destructure("giveUpAfterHours")?;
    if !is_finite_number(&every) || every.to_number() < MIN_WATCH_INTERVAL_MINUTES {
        problems.push(WorkflowProblem::error(
            step_id.clone(),
            format!(
                "\"{name}\" checks every {} minutes, and a step that keeps checking may check at most once a minute.",
                every.to_js_string()
            ),
        ));
    }
    if !is_finite_number(&give_up) || give_up.to_number() <= 0.0 {
        problems.push(WorkflowProblem::error(
            step_id.clone(),
            format!(
                "\"{name}\" gives up after {} hours, so it would stop before it had checked at all. Give it a time in hours above nought.",
                give_up.to_js_string()
            ),
        ));
    }
    let action = field(step, "entryAction")?;
    if is(step, "type", "builtin")?
        && !Js::of(&action).is_null()
        && map_has(&field(registry, "builtins")?, &Js::of(&action))
        && !builtin_flag(registry, &action, "watch")?
    {
        problems.push(WorkflowProblem::error(
            step_id.clone(),
            format!(
                "\"{name}\" is set to keep checking, but \"{}\" does not say it can wait — it runs once. Turn keep checking off, or pick a function made to be checked.",
                Js::of(&action).to_js_string()
            ),
        ));
    }
    if is(step, "type", "module")? && !Js::of(&action).is_null() {
        let module = module_of(step)?;
        if !Js::of(&module).is_undefined()
            && !Js::of(&field(&module, "manifest")?)
                .get("watch")?
                .strict_eq(&Js::owned(json!(true)))
        {
            problems.push(WorkflowProblem::error(
                step_id,
                format!(
                    "\"{name}\" is set to keep checking, but \"{}\" does not say it can wait — its manifest does not declare `watch: true`. Turn keep checking off, or pick a module made to be checked.",
                    text(&module, "name")?
                ),
            ));
        }
    }
    Ok(problems)
}

/// `runOnceProblems` (EO-505): a step that runs once, running something that waits.
fn run_once_problems(
    step: &Value,
    registry: &Value,
    module_of: &dyn Fn(&Value) -> JsResult<Value>,
) -> JsResult<Vec<WorkflowProblem>> {
    let action = field(step, "entryAction")?;
    if Js::of(&action).is_null() {
        return Ok(Vec::new());
    }
    let name = text(step, "name")?;
    if is(step, "type", "builtin")? && builtin_flag(registry, &action, "watch")? {
        return Ok(vec![WorkflowProblem::error(
            field(step, "id")?,
            format!(
                "\"{name}\" runs \"{}\", which answers \"{WAITING_RESULT}\" until it has a result, but \"{name}\" runs once — nothing would ever ask it again, and every item would park on its first run. Turn keep checking on for \"{name}\".",
                Js::of(&action).to_js_string()
            ),
        )]);
    }
    if is(step, "type", "module")? {
        let module = module_of(step)?;
        if !Js::of(&module).is_undefined()
            && Js::of(&field(&module, "manifest")?)
                .get("watch")?
                .strict_eq(&Js::owned(json!(true)))
        {
            return Ok(vec![WorkflowProblem::error(
                field(step, "id")?,
                format!(
                    "\"{name}\" runs \"{}\", whose manifest declares `watch: true` — it answers \"{WAITING_RESULT}\" until it has a result — but \"{name}\" runs once, so nothing would ever ask it again and every item would park on its first run. Turn keep checking on for \"{name}\".",
                    text(&module, "name")?
                ),
            )]);
        }
    }
    Ok(Vec::new())
}

/// `waitingRouteProblems` (EO-456, EO-505).
fn waiting_route_problems(step: &Value, routes: &[Value]) -> JsResult<Vec<WorkflowProblem>> {
    let mut problems = Vec::new();
    for route in outgoing(routes, step)? {
        if !is(route, "resultKey", WAITING_RESULT)? {
            continue;
        }
        problems.push(
            WorkflowProblem::error(
                field(step, "id")?,
                format!(
                    "\"{}\" routes \"{WAITING_RESULT}\", which is what a check says while it is still waiting — it never moves the item, so the route could never be taken.",
                    text(step, "name")?
                ),
            )
            .on(field(route, "resultKey")?),
        );
    }
    Ok(problems)
}

/// `moduleProblems` (KAN-104, EO-78, EO-353, EO-583, EO-770).
fn module_problems(
    step: &Value,
    routes: &[Value],
    module_by_id: &HashMap<String, &Value>,
    versions: Option<&Value>,
    trial_granted: &HashSet<String>,
) -> JsResult<Vec<WorkflowProblem>> {
    let step_id = field(step, "id")?;
    let name = text(step, "name")?;
    let action = field(step, "entryAction")?;
    if Js::of(&action).is_null() {
        return Ok(vec![WorkflowProblem::error(
            step_id,
            format!("\"{name}\" runs a module but does not say which."),
        )]);
    }
    let pinned = match module_by_id.get(&key(&Js::of(&action))) {
        Some(catalogued) => Some(module_at_pin(
            catalogued,
            &field(step, "moduleVersion")?,
            versions,
        )?),
        None => None,
    };
    let module = match &pinned {
        Some(pinned) => field(pinned, "module")?,
        None => crate::js::undefined(),
    };
    if !Js::of(&module).truthy() {
        return Ok(vec![WorkflowProblem::error(
            step_id,
            format!(
                "\"{name}\" runs a module this installation does not have (\"{}\").",
                Js::of(&action).to_js_string()
            ),
        )]);
    }
    let module_name = text(&module, "name")?;
    if !is_null(&module, "archivedAt")? {
        return Ok(vec![WorkflowProblem::error(
            step_id,
            format!("\"{name}\" runs \"{module_name}\", which has been deleted."),
        )]);
    }
    let version = field(step, "moduleVersion")?;
    let version = if Js::of(&version).is_nullish() {
        Value::Null
    } else {
        version
    };
    let version_js = Js::of(&version);
    let missing = pinned
        .as_ref()
        .map(|pinned| {
            Js::of(pinned)
                .get("missing")
                .map(|m| m.strict_eq(&Js::owned(json!(true))))
        })
        .transpose()?
        .unwrap_or(false);
    if missing && !version_js.is_null() {
        return Ok(vec![WorkflowProblem::error(
            step_id,
            format!(
                "\"{name}\" runs v{} of \"{module_name}\", which \"{module_name}\" does not have — it was never filed, or is no longer kept. Pick a version Settings → Modules lists.",
                version_js.to_js_string()
            ),
        )]);
    }
    let granted = trial_granted.contains(&key(&Js::of(&module).get("id")?));
    let unapproved = is_null(&module, "approvedAt")? && !granted;
    if !version_js.is_null()
        && unapproved
        && let Some(versions) = versions.filter(|v| !Js::of(v).is_undefined())
    {
        let module_id = field(&module, "id")?;
        let mut another = false;
        for each in Js::of(versions).array_for("some", "moduleVersions")? {
            let each_js = Js::of(each);
            if each_js.get("moduleId")?.strict_eq(&Js::of(&module_id))
                && !each_js.get("number")?.strict_eq(&version_js)
                && !each_js.get("approvedAt")?.is_null()
            {
                another = true;
                break;
            }
        }
        return Ok(vec![WorkflowProblem::error(
            step_id,
            format!(
                "\"{name}\" runs v{} of \"{module_name}\", which has not been approved. Read it in Settings → Modules and approve it{} — approving runs its tests, and it needs at least one, all passing.",
                version_js.to_js_string(),
                if another {
                    ", or pin a version that was approved"
                } else {
                    " before a step runs it"
                }
            ),
        )]);
    }
    if unapproved {
        return Ok(vec![WorkflowProblem::error(
            step_id,
            format!(
                "\"{module_name}\" has not been approved. Read it in Settings → Modules and approve it before a step runs it — approving runs its tests, and it needs at least one, all passing."
            ),
        )]);
    }

    let manifest = field(&module, "manifest")?;
    let input_problems = core_schemas_modules_rs::port::module_input_problems(
        manifest.clone(),
        field(step, "inputs")?,
    )?;
    let mut problems: Vec<WorkflowProblem> = Js::of(&input_problems)
        .array_for("map", "inputProblems")?
        .iter()
        .map(|message| {
            WorkflowProblem::error(
                step_id.clone(),
                format!(
                    "\"{name}\" runs \"{module_name}\": {}",
                    Js::of(message).to_js_string()
                ),
            )
        })
        .collect();
    let results = Js::of(&manifest)
        .get("results")?
        .array_for("join", "results")?
        .to_vec();
    problems.extend(result_problems(step, routes, &module_name, &results)?);
    Ok(problems)
}

/// `resultProblems` (EO-77): a builtin's or a module's routes against what it can return.
fn result_problems(
    step: &Value,
    routes: &[Value],
    subject: &str,
    results: &[Value],
) -> JsResult<Vec<WorkflowProblem>> {
    let mut problems = Vec::new();
    let declared: HashSet<String> = results.iter().map(|r| key(&Js::of(r))).collect();
    let outgoing = outgoing(routes, step)?;
    let step_id = field(step, "id")?;
    let listed = join(results, ", ");

    for route in &outgoing {
        let result_key = field(route, "resultKey")?;
        let result_js = Js::of(&result_key);
        if declared.contains(&key(&result_js))
            || result_js.is_str(VERIFICATION_FAILED_RESULT)
            || result_js.is_str(WAITING_RESULT)
        {
            continue;
        }
        problems.push(
            WorkflowProblem::error(
                step_id.clone(),
                format!(
                    "\"{}\" is not a result \"{subject}\" can return ({listed}).",
                    result_js.to_js_string()
                ),
            )
            .on(result_key.clone()),
        );
    }

    if outgoing.is_empty() {
        if results.len() > 1 {
            problems.push(WorkflowProblem::warning(
                step_id,
                format!(
                    "\"{}\" declares no routes, so all of {listed} walk to the next step — a failure would advance like a success.",
                    text(step, "name")?
                ),
            ));
        }
        return Ok(problems);
    }

    for result in results {
        let result_js = Js::of(result);
        let mut routed = false;
        for route in &outgoing {
            if Js::of(route).get("resultKey")?.strict_eq(&result_js) {
                routed = true;
                break;
            }
        }
        if routed || result_js.is_str(WAITING_RESULT) {
            continue;
        }
        problems.push(
            WorkflowProblem::warning(
                step_id.clone(),
                format!(
                    "\"{subject}\" can return \"{}\", which has no route — a ticket getting that result would park and ask you.",
                    result_js.to_js_string()
                ),
            )
            .on(result.clone()),
        );
    }
    Ok(problems)
}

/// `actionResultProblems` (EO-423): an agent step's routes against what its action declares.
fn action_result_problems(
    step: &Value,
    routes: &[Value],
    action: &str,
    results: &[Value],
) -> JsResult<Vec<WorkflowProblem>> {
    let mut problems = Vec::new();
    let keys = results
        .iter()
        .map(|result| field(result, "key"))
        .collect::<JsResult<Vec<_>>>()?;
    let mut declared: Vec<Value> = Vec::new();
    let mut declared_keys: HashSet<String> = HashSet::new();
    for k in &keys {
        if declared_keys.insert(key(&Js::of(k))) {
            declared.push(k.clone());
        }
    }
    let outgoing = outgoing(routes, step)?;
    let step_id = field(step, "id")?;
    let listed = join(&keys, ", ");

    for route in &outgoing {
        let result_key = field(route, "resultKey")?;
        let result_js = Js::of(&result_key);
        if declared_keys.contains(&key(&result_js))
            || ENGINE_RESULTS.iter().any(|engine| result_js.is_str(engine))
            || result_js.is_str(WAITING_RESULT)
        {
            continue;
        }
        problems.push(
            WorkflowProblem::error(
                step_id.clone(),
                format!(
                    "\"{}\" is not a result the \"{action}\" action can return ({listed}).",
                    result_js.to_js_string()
                ),
            )
            .on(result_key.clone()),
        );
    }

    let name = text(step, "name")?;
    for k in declared {
        let k_js = Js::of(&k);
        let mut routed = false;
        for route in &outgoing {
            if Js::of(route).get("resultKey")?.strict_eq(&k_js) {
                routed = true;
                break;
            }
        }
        if routed {
            continue;
        }
        problems.push(
            WorkflowProblem::error(
                step_id.clone(),
                format!(
                    "The \"{action}\" action can return \"{}\", which \"{name}\" does not route — an item getting that result would have nowhere to go. Route it to a step, or to {USER_ATTENTION_TARGET} to ask a person.",
                    k_js.to_js_string()
                ),
            )
            .on(k.clone()),
        );
    }
    Ok(problems)
}

/// `decisionProblems` (EO-310): a human step's results against its routes.
fn decision_problems(step: &Value, routes: &[Value]) -> JsResult<Vec<WorkflowProblem>> {
    let mut problems = Vec::new();
    let outgoing = outgoing(routes, step)?;
    let step_id = field(step, "id")?;
    let name = text(step, "name")?;
    let results = Js::of(step)
        .get("results")?
        .array_for("map", "step.results")?
        .to_vec();

    if !is(step, "type", "user")? {
        if !results.is_empty() {
            problems.push(WorkflowProblem::error(
                step_id,
                format!(
                    "\"{name}\" declares results for a person to choose between, but it is not a step a person acts on — {} reports its own result. Make it a step a person does, or remove them.",
                    if is(step, "type", "agent")? { "an agent" } else { "what runs there" }
                ),
            ));
        }
        return Ok(problems);
    }

    let mut declared: Vec<(String, Value)> = Vec::new();
    for result in &results {
        let k = Js::of(result).get("key")?.to_value();
        let k_key = key(&Js::of(&k));
        if !declared.iter().any(|(seen, _)| *seen == k_key) {
            declared.push((k_key, result.clone()));
            continue;
        }
        let k_text = Js::of(&k).to_js_string();
        problems.push(
            WorkflowProblem::error(
                step_id.clone(),
                format!(
                    "\"{name}\" offers \"{k_text}\" twice. Both buttons send the same answer, so the second one's own words and whether it asks for a reason could never be the ones that applied — and which of them a person saw would depend on row order. Give it a result key of its own, or take it off the step."
                ),
            )
            .on(k),
        );
    }

    for (_, result) in &declared {
        let k = field(result, "key")?;
        let mut routed = false;
        for route in &outgoing {
            if Js::of(route).get("resultKey")?.strict_eq(&Js::of(&k)) {
                routed = true;
                break;
            }
        }
        if routed {
            continue;
        }
        problems.push(
            WorkflowProblem::error(
                step_id.clone(),
                format!(
                    "\"{name}\" offers \"{}\", but nothing says where it sends the item — the button would do nothing. Route it, or take it off the step.",
                    text(result, "label")?
                ),
            )
            .on(k),
        );
    }

    for route in &outgoing {
        let result_key = field(route, "resultKey")?;
        let result_text = Js::of(&result_key).to_js_string();
        let offered = declared
            .iter()
            .find(|(seen, _)| *seen == key(&Js::of(&result_key)))
            .map(|(_, result)| result);
        let Some(offered) = offered else {
            let message = if declared.is_empty() {
                format!(
                    "\"{result_text}\" routes out of \"{name}\", but nobody there can choose it: the step offers nothing to press. Give it that result, or remove the branch."
                )
            } else {
                let keys = declared
                    .iter()
                    .map(|(_, result)| field(result, "key"))
                    .collect::<JsResult<Vec<_>>>()?;
                format!(
                    "\"{result_text}\" routes out of \"{name}\", which does not offer it ({}). Give it that result, or remove the branch.",
                    join(&keys, ", ")
                )
            };
            problems.push(WorkflowProblem::error(step_id.clone(), message).on(result_key));
            continue;
        };
        if is(route, "target", USER_ATTENTION_TARGET)? {
            problems.push(
                WorkflowProblem::error(
                    step_id.clone(),
                    format!(
                        "\"{name}\" offers \"{}\" and routes it to a person's attention, which is where the item already is — pressing it would leave the item exactly where it stands, so EO refuses it every time. Point it at a step.",
                        text(offered, "label")?
                    ),
                )
                .on(result_key),
            );
        }
    }
    Ok(problems)
}

/// Port of `hasBlockingProblem`, over native problems.
pub fn has_blocking_problem(problems: &[WorkflowProblem]) -> bool {
    problems
        .iter()
        .any(|problem| problem.severity == Severity::Error)
}
