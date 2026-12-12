//! The Rust port of `packages/core/src/domain.ts`: who may run an item, what a step's agent
//! is, and the small derivations every reader of agents, routes and specs shares.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers (or throws) as the original does.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind, is_js_whitespace, sort_by_number_field, undefined_value};
use serde_json::{Value, json};

/// The key in `agents.config` that runs an agent sandboxed.
const AGENT_SANDBOXED_KEY: &str = "sandboxed";
/// The role of the agent that runs EO itself.
const SYSTEM_ROLE: &str = "system";
/// An agent row that names no backend yet.
const UNBOUND_BACKEND: &str = "";
/// The mark on an agent row that exists only so a preview could walk.
const PREVIEW_AGENT_KEY: &str = "eoPreviewAgent";
/// The system agent's actions whose item is one chat.
const THREAD_PER_CONVERSATION_ACTIONS: [&str; 2] = ["assist", "scenario"];
// recorded-literal: the constant CRITERIA_KEYWORD from @eo/core
const CRITERIA_KEYWORD: &str = "x-eo-criteria";

fn config_flag(agent: &Js<'_>, key: &str) -> Result<bool, String> {
    Ok(is_true(&agent.get("config")?.get(key)?))
}

/// `value === true`.
fn is_true(value: &Js<'_>) -> bool {
    matches!(value.kind(), Kind::Bool(true))
}

/// Port of `agentSandboxed` (`packages/core/src/domain.ts:89`).
pub fn agent_sandboxed(agent: Value) -> Result<bool, String> {
    config_flag(&Js::of(&agent), AGENT_SANDBOXED_KEY)
}

/// `agent.enabled && agent.archivedAt === null`, which yields `enabled` itself when falsy.
fn dispatchable(agent: &Js<'_>) -> Result<Value, String> {
    let enabled = agent.get("enabled")?;
    if !enabled.truthy() {
        return Ok(enabled.to_value());
    }
    Ok(Value::Bool(agent.get("archivedAt")?.is_null()))
}

/// Port of `isDispatchable` (`packages/core/src/domain.ts:107`).
pub fn is_dispatchable(agent: Value) -> Result<Value, String> {
    dispatchable(&Js::of(&agent))
}

/// Port of `isSystemAgent` (`packages/core/src/domain.ts:119`).
pub fn is_system_agent(agent: Value) -> Result<bool, String> {
    let agent = Js::of(&agent);
    if agent.is_nullish() {
        return Ok(false);
    }
    Ok(agent.get("role")?.is_str(SYSTEM_ROLE))
}

fn bound(agent: &Js<'_>) -> Result<bool, String> {
    Ok(!agent.get("provider")?.is_str(UNBOUND_BACKEND))
}

/// Port of `isBoundAgent` (`packages/core/src/domain.ts:147`).
pub fn is_bound_agent(agent: Value) -> Result<bool, String> {
    bound(&Js::of(&agent))
}

/// Port of `isPreviewAgent` (`packages/core/src/domain.ts:179`).
pub fn is_preview_agent(agent: Value) -> Result<bool, String> {
    config_flag(&Js::of(&agent), PREVIEW_AGENT_KEY)
}

fn serves(agent: &Js<'_>, item: &Js<'_>) -> Result<bool, String> {
    Ok(agent.get("projectId")?.is_null()
        || agent.get("projectId")?.strict_eq(&item.get("projectId")?))
}

/// Port of `servesProject` (`packages/core/src/domain.ts:193`).
pub fn serves_project(agent: Value, item: Value) -> Result<bool, String> {
    serves(&Js::of(&agent), &Js::of(&item))
}

fn staffs(agent: &Js<'_>, item: &Js<'_>) -> Result<bool, String> {
    Ok(serves(agent, item)?
        && (!item.get("previewAt")?.is_null() || !config_flag(agent, PREVIEW_AGENT_KEY)?))
}

/// Port of `staffsItem` (`packages/core/src/domain.ts:213`).
pub fn staffs_item(agent: Value, item: Value) -> Result<bool, String> {
    staffs(&Js::of(&agent), &Js::of(&item))
}

/// `isDispatchable(agent) && agent.role === role && staffsItem(agent, item)`.
fn live_of_kind(agent: &Js<'_>, role: &Js<'_>, item: &Js<'_>) -> Result<bool, String> {
    Ok(Js::owned(dispatchable(agent)?).truthy()
        && agent.get("role")?.strict_eq(role)
        && staffs(agent, item)?)
}

/// Port of `projectHasOwnAgent` (`packages/core/src/domain.ts:230`).
pub fn project_has_own_agent(agents: Value, role: Value, item: Value) -> Result<bool, String> {
    let (role, item) = (Js::of(&role), Js::of(&item));
    Js::of(&agents).some("agents", |agent| {
        Ok(!agent.get("projectId")?.is_null() && live_of_kind(agent, &role, &item)?)
    })
}

/// Port of `staffingAgents` (`packages/core/src/domain.ts:252`).
pub fn staffing_agents(agents: Value, role: Value, item: Value) -> Result<Value, String> {
    let (role, item) = (Js::of(&role), Js::of(&item));
    if role.is_null() {
        return Ok(json!([]));
    }
    let agents = Js::of(&agents);
    let eligible = agents.filter("agents", |agent| live_of_kind(agent, &role, &item))?;
    let mut own = Vec::new();
    for agent in &eligible {
        if !Js::of(agent).get("projectId")?.is_null() {
            own.push(*agent);
        }
    }
    let chosen = if own.is_empty() { eligible } else { own };
    Ok(Value::Array(chosen.into_iter().cloned().collect()))
}

fn agent_of<'v>(agents: &'v Js<'_>, step: &Js<'_>) -> Result<Option<&'v Value>, String> {
    if !step.get("type")?.is_str("agent") || step.get("agentId")?.is_null() {
        return Ok(None);
    }
    let agent_id = step.get("agentId")?;
    agents.find("agents", |agent| Ok(agent.get("id")?.strict_eq(&agent_id)))
}

/// Port of `stepAgentOf` (`packages/core/src/domain.ts:267`).
pub fn step_agent_of(agents: Value, step: Value) -> Result<Value, String> {
    let agents = Js::of(&agents);
    Ok(agent_of(&agents, &Js::of(&step))?.map_or_else(undefined_value, Clone::clone))
}

/// Port of `stepAgentKind` (`packages/core/src/domain.ts:280`).
pub fn step_agent_kind(agents: Value, step: Value) -> Result<Value, String> {
    let agents = Js::of(&agents);
    let agent = Js::opt(agent_of(&agents, &Js::of(&step))?);
    if agent.is_nullish() {
        return Ok(Value::Null);
    }
    let role = agent.get("role")?;
    Ok(if role.is_nullish() {
        Value::Null
    } else {
        role.to_value()
    })
}

/// Port of `stepAgentRefusal` (`packages/core/src/domain.ts:299`).
pub fn step_agent_refusal(agent: Value, item: Value) -> Result<Option<String>, String> {
    let (agent, item) = (Js::of(&agent), Js::of(&item));
    let refusal = if !agent.get("deletedAt")?.is_null() {
        Some("deleted")
    } else if !agent.get("archivedAt")?.is_null() {
        Some("archived")
    } else if !agent.get("enabled")?.truthy() {
        Some("disabled")
    } else if !serves(&agent, &item)? {
        Some("other_project")
    } else if !staffs(&agent, &item)? {
        Some("preview_only")
    } else {
        None
    };
    Ok(refusal.map(String::from))
}

/// Port of `stepAgentProblem` (`packages/core/src/domain.ts:337`).
pub fn step_agent_problem(
    agents: Value,
    step: Value,
    pipeline_project_id: Value,
) -> Result<Option<String>, String> {
    let (agents, step) = (Js::of(&agents), Js::of(&step));
    let pipeline_project_id = Js::of(&pipeline_project_id);
    if !step.get("type")?.is_str("agent") {
        return Ok(None);
    }
    if step.get("agentId")?.is_null() {
        return Ok(Some(
            "No agent is chosen for this step, so nothing runs here until one is.".into(),
        ));
    }
    let Some(agent) = agent_of(&agents, &step)? else {
        return Ok(Some("This step names an agent EO no longer has, so nothing runs here until it names another.".into()));
    };
    let agent = Js::of(agent);
    if agent.is_undefined() {
        return Ok(Some("This step names an agent EO no longer has, so nothing runs here until it names another.".into()));
    }
    let name = || -> Result<String, String> { Ok(agent.get("name")?.to_js_string()) };
    if !agent.get("deletedAt")?.is_nullish() {
        return Ok(Some(format!(
            "{} has been deleted, so nothing runs here until the step names another agent.",
            name()?
        )));
    }
    if !agent.get("archivedAt")?.is_null() {
        return Ok(Some(format!(
            "{} is archived, so nothing runs here until the step names another agent.",
            name()?
        )));
    }
    if !agent.get("enabled")?.truthy() {
        return Ok(Some(format!(
            "{} is disabled, so nothing runs here until it is enabled or the step names another agent.",
            name()?
        )));
    }
    // Absent is a listing from before agents had projects: global.
    let agent_project_id = agent.get("projectId")?;
    if !agent_project_id.is_nullish() && !agent_project_id.strict_eq(&pipeline_project_id) {
        return Ok(Some(if pipeline_project_id.is_null() {
            format!(
                "{} works for one project only, and this pipeline belongs to none, so the step must name a global agent before it runs anything.",
                name()?
            )
        } else {
            format!(
                "{} works for another project, so nothing runs here until the step names another agent.",
                name()?
            )
        }));
    }
    if !bound(&agent)? {
        return Ok(Some(format!(
            "{} has no backend on this machine, so nothing runs here until one is chosen for it on the Agents screen.",
            name()?
        )));
    }
    Ok(None)
}

/// Port of `summarizeInstructions` (`packages/core/src/domain.ts:378`).
pub fn summarize_instructions(instructions: String) -> Result<Value, String> {
    for raw in instructions.split('\n') {
        let line = raw.trim_matches(is_js_whitespace);
        if line.is_empty() || line.starts_with("<!--") || line.starts_with('#') {
            continue;
        }
        return Ok(Value::from(line));
    }
    Ok(Value::Null)
}

/// Port of `isThreadPerConversationAction` (`packages/core/src/domain.ts:431`).
pub fn is_thread_per_conversation_action(action: Value) -> Result<bool, String> {
    let action = Js::of(&action);
    Ok(!action.is_nullish()
        && THREAD_PER_CONVERSATION_ACTIONS
            .iter()
            .any(|known| action.is_str(known)))
}

/// SameValueZero, the equality `Map` keys use.
fn same_value_zero(a: &Js<'_>, b: &Js<'_>) -> bool {
    let nan = |v: &Js<'_>| matches!(v.kind(), Kind::Number(n) if n.is_nan());
    a.strict_eq(b) || (nan(a) && nan(b))
}

/// Port of `resultsFromRoutes` (`packages/core/src/domain.ts:972`).
pub fn results_from_routes(step: Value, routes: Value) -> Result<Value, String> {
    let step = Js::of(&step);
    if !step.get("type")?.is_str("user") {
        return Ok(json!([]));
    }
    let results = step.get("results")?;
    let empty = json!([]);
    let results = if results.is_nullish() {
        Js::of(&empty)
    } else {
        results
    };
    let Kind::Array(results) = results.kind() else {
        return Err("TypeError: (step.results ?? []).map is not a function".into());
    };
    // `new Map(...)`: a later declaration of the same key replaces the earlier one.
    let mut declared: Vec<(Value, &Value)> = Vec::new();
    for result in results {
        declared.push((Js::of(result).get("key")?.to_value(), result));
    }
    let step_id = step.get("id")?;
    let routes = Js::of(&routes);
    let mut leaving = routes.filter("routes", |route| {
        Ok(route.get("fromStepId")?.strict_eq(&step_id))
    })?;
    sort_by_number_field(&mut leaving, "position")?;
    let mut out = Vec::with_capacity(leaving.len());
    for route in leaving {
        let route = Js::of(route);
        let key = route.get("resultKey")?;
        let found = declared
            .iter()
            .rev()
            .find(|(k, _)| same_value_zero(&Js::of(k), &key))
            .map(|(_, result)| Js::of(result));
        let kept = match found {
            Some(result) if !result.is_nullish() => result.get("requiresComment")?.to_value(),
            _ => undefined_value(),
        };
        let requires_comment = if Js::of(&kept).is_nullish() {
            Value::Bool(!route.get("tone")?.is_str("success"))
        } else {
            kept
        };
        out.push(json!({
            "key": key.to_value(),
            "label": route.get("label")?.to_value(),
            "tone": route.get("tone")?.to_value(),
            "requiresComment": requires_comment,
        }));
    }
    Ok(Value::Array(out))
}

/// `Object.entries(value)` for the values JSON holds: `(name, value)` pairs.
fn object_entries(value: &Js<'_>) -> Result<Vec<(String, Value)>, String> {
    Ok(match value.kind() {
        Kind::Undefined | Kind::Null => {
            return Err("TypeError: Cannot convert undefined or null to object".into());
        }
        Kind::Object(o) => o.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Kind::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Kind::String(units) => units
            .iter()
            .enumerate()
            .map(|(i, u)| (i.to_string(), eo_js_unit(*u)))
            .collect(),
        Kind::Bool(_) | Kind::Number(_) => Vec::new(),
    })
}

/// One UTF-16 code unit as a JS string value (a lone surrogate as its marker).
fn eo_js_unit(unit: u16) -> Value {
    String::from_utf16(&[unit]).map_or_else(|_| json!({ "$utf16": [unit] }), Value::String)
}

/// `required.includes(name)`, with the errors a missing or wrong `required` throws.
fn required_includes(required: &Js<'_>, name: &str) -> Result<bool, String> {
    match required.kind() {
        Kind::Undefined | Kind::Null => Err(format!(
            "TypeError: Cannot read properties of {} (reading 'includes')",
            if required.is_null() {
                "null"
            } else {
                "undefined"
            }
        )),
        Kind::Array(a) => Ok(a.iter().any(|v| Js::of(v).is_str(name))),
        Kind::String(units) => {
            let needle: Vec<u16> = name.encode_utf16().collect();
            Ok(needle.is_empty() || units.windows(needle.len()).any(|w| w == needle.as_slice()))
        }
        _ => Err("TypeError: shape.required.includes is not a function".into()),
    }
}

/// Port of `criteriaField` (`packages/core/src/schemas/specShape.ts:224`) by way of
/// `specFields`: the name of the criteria field, every field read as `specFields` reads it.
fn criteria_field(shape: &Js<'_>) -> Result<Option<String>, String> {
    let entries = object_entries(&shape.get("properties")?)?;
    let mut fields = Vec::with_capacity(entries.len());
    for (name, property) in entries {
        let property = Js::of(&property);
        // `property.title ?? label.toLowerCase()`, then `kindOf(property)`.
        property.get("title")?;
        property.get("type")?;
        required_includes(&shape.get("required")?, &name)?;
        let criteria = is_true(&property.get(CRITERIA_KEYWORD)?);
        fields.push((name, criteria));
    }
    Ok(fields
        .into_iter()
        .find_map(|(name, criteria)| criteria.then_some(name)))
}

/// Port of `acceptanceCriteriaOf` (`packages/core/src/domain.ts:1220`).
pub fn acceptance_criteria_of(item: Value, shape: Value) -> Result<Value, String> {
    let (item, shape) = (Js::of(&item), Js::of(&shape));
    let field = if shape.is_undefined() {
        None
    } else {
        criteria_field(&shape)?
    };
    let spec = item.get("spec")?;
    let raw = if spec.is_nullish() {
        Js::UNDEFINED
    } else {
        spec.get(field.as_deref().unwrap_or("acceptance_criteria"))?
    };
    let Kind::Array(raw) = raw.kind() else {
        return Ok(json!([]));
    };
    let kept = raw.iter().filter(|entry| {
        Js::of(entry)
            .as_string()
            .is_some_and(|s| !s.trim_matches(is_js_whitespace).is_empty())
    });
    Ok(Value::Array(kept.cloned().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(project: Value, preview: bool) -> Value {
        json!({ "role": "dev", "enabled": true, "archivedAt": null, "deletedAt": null, "projectId": project, "config": { "eoPreviewAgent": preview } })
    }

    #[test]
    fn project_agents_outrank_global_ones() {
        let agents = json!([agent(json!(null), false), agent(json!("p"), false)]);
        let item = json!({ "previewAt": null, "projectId": "p" });
        let chosen = staffing_agents(agents.clone(), json!("dev"), item.clone()).unwrap();
        assert_eq!(chosen.as_array().unwrap().len(), 1);
        assert!(project_has_own_agent(agents, json!("dev"), item).unwrap());
    }

    #[test]
    fn preview_agents_only_staff_previews() {
        let item = json!({ "previewAt": null, "projectId": null });
        assert!(!staffs_item(agent(json!(null), true), item.clone()).unwrap());
        assert_eq!(
            step_agent_refusal(agent(json!(null), true), item).unwrap(),
            Some("preview_only".into())
        );
    }

    #[test]
    fn dispatchable_yields_a_falsy_enabled_as_is() {
        assert_eq!(is_dispatchable(json!({ "enabled": 0 })).unwrap(), json!(0));
        assert!(is_dispatchable(json!(null)).is_err());
    }

    #[test]
    fn results_keep_declared_requires_comment() {
        let step = json!({ "id": "s", "type": "user", "results": [{ "key": "ok", "requiresComment": true }] });
        let routes = json!([
            { "fromStepId": "s", "resultKey": "no", "label": "No", "tone": "danger", "position": 2 },
            { "fromStepId": "s", "resultKey": "ok", "label": "Ok", "tone": "success", "position": 1 },
        ]);
        let out = results_from_routes(step, routes).unwrap();
        assert_eq!(out[0]["key"], "ok");
        assert_eq!(out[0]["requiresComment"], true);
        assert_eq!(out[1]["requiresComment"], true);
    }

    #[test]
    fn criteria_read_the_declared_field() {
        let shape = json!({ "properties": { "bar": { "type": "array", "x-eo-criteria": true } }, "required": [] });
        let item = json!({ "spec": { "bar": ["a", " ", 3], "acceptance_criteria": ["x"] } });
        assert_eq!(
            acceptance_criteria_of(item.clone(), shape).unwrap(),
            json!(["a"])
        );
        assert_eq!(
            acceptance_criteria_of(item, undefined_value()).unwrap(),
            json!(["x"])
        );
        assert!(acceptance_criteria_of(json!({}), json!({ "properties": null })).is_err());
    }

    #[test]
    fn summaries_skip_markers_and_headings() {
        let text = "<!-- v1 -->\n# Title\n\n  Reviews code.  \nmore".to_owned();
        assert_eq!(
            summarize_instructions(text).unwrap(),
            json!("Reviews code.")
        );
        assert_eq!(summarize_instructions(String::new()).unwrap(), Value::Null);
    }
}
