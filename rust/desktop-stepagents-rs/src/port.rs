//! The Rust port of `apps/desktop/src/main/stepAgents.ts`: how a kind becomes an agent on a
//! project, and how a draft's step names one (EO-875, EO-876, EO-877).
//!
//! A faithful translation: agents and steps are read with JS semantics (`eo_js`), so a value
//! the types never promised answers (or throws) as the original does. `kindBinder` returns a
//! function and stays in TypeScript.

#![forbid(unsafe_code)]

/// `isPreviewAgent`, `staffsItem`, `staffingAgents`, `stepAgentOf` and `stepAgentKind`, as
/// `rust/core-domain-rs` ports them.
#[path = "../../core-domain-rs/src/port.rs"]
pub mod domain;

use crate::js::utf16_string;
use eo_js::{Js, Kind, is_js_whitespace, undefined_value};
use serde_json::{Map, Value, json};

/// What an assistant draft's step that names no agent this installation has is given.
const UNKNOWN_AGENT_ID: &str = "unknown-agent";

type R<T> = Result<T, String>;

/// `candidates.find((agent) => !isPreviewAgent(agent)) ?? candidates[0]`.
fn pick(candidates: &[&Value]) -> R<Option<Value>> {
    for agent in candidates {
        if !domain::is_preview_agent((*agent).clone())? {
            return Ok(Some((*agent).clone()));
        }
    }
    Ok(candidates.first().copied().cloned())
}

/// The agents of the kind that are not archived (nor deleted, where `deleted` asks it) and
/// whose scope reaches the item, in the order the filter reads them.
fn kept<'v>(agents: &'v Js<'_>, kind: &Js<'_>, item: &Value, deleted: bool) -> R<Vec<&'v Value>> {
    agents.filter("agents", |agent| {
        Ok(of_kind_kept(agent, kind, deleted)?
            && domain::staffs_item(agent.to_value(), item.clone())?)
    })
}

/// `agent.role === kind && agent.archivedAt === null`, and `agent.deletedAt === null` too
/// where `deleted` asks it.
fn of_kind_kept(agent: &Js<'_>, kind: &Js<'_>, deleted: bool) -> R<bool> {
    Ok(agent.get("role")?.strict_eq(kind)
        && agent.get("archivedAt")?.is_null()
        && (!deleted || agent.get("deletedAt")?.is_null()))
}

/// The item a kind is bound for: `{ previewAt, projectId }`.
fn item_for(preview: bool, project_id: &Value) -> Value {
    json!({ "previewAt": if preview { json!(1) } else { Value::Null }, "projectId": project_id })
}

/// Port of `agentForKind` (`apps/desktop/src/main/stepAgents.ts:24`).
pub fn agent_for_kind(
    agents: Value,
    kind: Value,
    project_id: Value,
    options: Value,
) -> Result<Option<Value>, String> {
    if Js::of(&kind).is_null() {
        return Ok(None);
    }
    // `options = {}`: an absent `preview` is not `true`.
    let options = Js::of(&options);
    let preview =
        !options.is_undefined() && matches!(options.get("preview")?.kind(), Kind::Bool(true));
    let item = item_for(preview, &project_id);
    let live = domain::staffing_agents(agents.clone(), kind.clone(), item.clone())?;
    let live: Vec<&Value> = live.as_array().into_iter().flatten().collect();
    if !live.is_empty() {
        return pick(&live);
    }
    let agents = Js::of(&agents);
    let kept = kept(&agents, &Js::of(&kind), &item, false)?;
    // A kept agent is an object (its `role` was read), so reading it cannot throw.
    let owned = |a: &&Value| Js::of(a).get("projectId").is_ok_and(|p| !p.is_null());
    let own: Vec<&Value> = kept.iter().copied().filter(owned).collect();
    pick(if own.is_empty() { &kept } else { &own })
}

/// Port of `kindCandidates` (`apps/desktop/src/main/stepAgents.ts:46`).
pub fn kind_candidates(agents: Value, kind: Value, project: Value) -> Result<Vec<Value>, String> {
    let (agents, item) = (Js::of(&agents), item_for(false, &project));
    let kept = kept(&agents, &Js::of(&kind), &item, true)?;
    let candidates: Vec<Value> = kept.into_iter().cloned().collect();
    let all = Value::Array(candidates.clone());
    let Some(first) = agent_for_kind(all, kind, project, undefined_value())? else {
        return Ok(candidates);
    };
    let first_id = Js::owned(Js::of(&first).get("id")?.to_value());
    // A candidate is an object (its `role` was read), so reading its `id` cannot throw.
    let other = |a: &Value| !Js::of(a).get("id").is_ok_and(|id| id.strict_eq(&first_id));
    let rest = candidates.into_iter().filter(other);
    Ok(std::iter::once(first).chain(rest).collect())
}

/// A `Set`/`Map` marker's elements: `{"$set": [..]}` / `{"$map": [..]}`.
fn collection<'v>(value: &Js<'v>, tag: &str) -> Option<&'v Value> {
    let o = value.input_json()?.as_object()?;
    if o.len() == 1 { o.get(tag) } else { None }
}

/// `for (const step of steps)`: an array's or a `Set`'s elements. A string's characters and a
/// `Map`'s pairs are no step, so they are skipped as the original skips them.
fn steps_of<'v>(steps: &Js<'v>) -> R<&'v [Value]> {
    let items = collection(steps, "$set").or(steps.input_json());
    match (items, steps.kind()) {
        (Some(Value::Array(a)), _) => Ok(a),
        (_, Kind::String(_)) => Ok(&[]),
        _ if collection(steps, "$map").is_some() => Ok(&[]),
        _ => Err("TypeError: steps is not iterable".into()),
    }
}

/// Port of `agentNamedForKind` (`apps/desktop/src/main/stepAgents.ts:62`).
pub fn agent_named_for_kind(
    agents: Value,
    steps: Value,
    kind: Value,
) -> Result<Option<Value>, String> {
    let kind = Js::of(&kind);
    if kind.is_null() {
        return Ok(None);
    }
    for step in steps_of(&Js::of(&steps))? {
        let agent = domain::step_agent_of(agents.clone(), step.clone())?;
        if !Js::of(&agent).is_undefined() && of_kind_kept(&Js::of(&agent), &kind, true)? {
            return Ok(Some(agent));
        }
    }
    Ok(None)
}

/// A key JS orders before the others: an array index, ascending.
fn array_index(key: &str) -> Option<u32> {
    let n = key.parse::<u32>().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

/// `{ ...value }`: own enumerable properties in JS property order (array indexes first,
/// ascending), a string's code units; a `Set` or `Map` has none.
fn spread(value: &Js<'_>) -> Map<String, Value> {
    let indexed = |values: Vec<Value>| (0..).map(|i: usize| i.to_string()).zip(values).collect();
    let marker = collection(value, "$set").or(collection(value, "$map"));
    let mut pairs: Vec<(String, Value)> = match value.kind() {
        Kind::Object(o) if marker.is_none() => {
            o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        }
        Kind::Array(a) => indexed(a.to_vec()),
        Kind::String(u) => indexed(u.iter().map(|c| utf16_string(&[*c])).collect()),
        _ => Vec::new(),
    };
    pairs.sort_by_key(|(key, _)| array_index(key).map_or(u64::MAX, u64::from));
    pairs.into_iter().collect()
}

/// Port of `withKind` (`apps/desktop/src/main/stepAgents.ts:81`).
pub fn with_kind(agents: Value, step: Value) -> Result<Value, String> {
    let mut out = spread(&Js::of(&step));
    out.insert("ownerRole".into(), domain::step_agent_kind(agents, step)?);
    Ok(Value::Object(out))
}

/// `name.trim()`, with JS's error for a value that has no `trim`.
fn trimmed(name: &Js<'_>, what: &str) -> R<String> {
    name.get("trim")?;
    let text = name
        .as_string()
        .ok_or(format!("TypeError: {what}.trim is not a function"))?;
    Ok(text.trim_matches(is_js_whitespace).to_owned())
}

/// Port of `agentNamed` (`apps/desktop/src/main/stepAgents.ts:125`).
pub fn agent_named(agents: Value, name: Value, project_id: Value) -> Result<Value, String> {
    let name = Js::of(&name);
    if name.is_null() {
        return Ok(Value::Null);
    }
    let wanted = trimmed(&name, "name")?;
    let agents = Js::of(&agents);
    let mut named = agents.filter("agents", |agent| {
        Ok(agent.get("deletedAt")?.is_null()
            && trimmed(&agent.get("name")?, "agent.name")? == wanted)
    })?;
    if named.is_empty() {
        return Ok(Value::from(UNKNOWN_AGENT_ID));
    }
    let project_id = Js::of(&project_id);
    let rank = |agent: &Value| -> R<f64> {
        let agent = Js::of(agent);
        let project = agent.get("projectId")?;
        let place = match (project.is_null(), project.strict_eq(&project_id)) {
            (true, _) => 1.0,
            (false, true) => 0.0,
            (false, false) => 3.0,
        };
        let live = agent.get("archivedAt")?.is_null() && agent.get("enabled")?.truthy();
        Ok(place + if live { 0.0 } else { 0.5 })
    };
    eo_js::sort(&mut named, |a, b| Ok(rank(a)? - rank(b)?))?;
    Ok(Js::of(named[0]).get("id")?.to_value())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value::Null as N;

    fn ag(id: &str, role: &str, project: Value, on: bool) -> Value {
        json!({ "id": id, "name": format!(" {id} "), "role": role, "enabled": on, "archivedAt": null, "deletedAt": null, "config": {}, "projectId": project })
    }

    fn id(agent: R<Option<Value>>) -> Value {
        agent.map_or(json!("threw"), |a| a.map_or(N, |a| a["id"].clone()))
    }

    #[test]
    fn binds_a_kind_own_before_global_and_live_before_disabled() {
        let all = json!([ag("g", "impl", N, true), ag("o", "impl", json!("p"), true)]);
        let all = json!([all[0], all[1], ag("d", "impl", json!("p"), false)]);
        let bound = |p, opts| id(agent_for_kind(all.clone(), json!("impl"), p, opts));
        assert_eq!(bound(json!("p"), undefined_value()), "o");
        assert_eq!(bound(N, json!({"preview": true})), "g");
        assert_eq!(bound(N, N), "threw");
        assert_eq!(id(agent_for_kind(all.clone(), N, N, N)), N);
        let ids = kind_candidates(all, json!("impl"), json!("p")).map(|c| json!(c));
        let ids = ids.map(|c| [c[0]["id"].clone(), c[1]["id"].clone(), c[2]["id"].clone()]);
        assert_eq!(ids, Ok([json!("o"), json!("g"), json!("d")]));
    }

    #[test]
    fn names_agents_by_step_and_by_name() {
        let all = json!([ag("a", "impl", N, true), ag("b", "rev", json!("p"), false)]);
        let steps = json!({"$set": [{ "type": "agent", "agentId": "b" }, { "type": "agent", "agentId": "a" }]});
        let for_kind = |steps, k| id(agent_named_for_kind(all.clone(), steps, json!(k)));
        assert_eq!(for_kind(steps, "impl"), "a");
        assert_eq!(for_kind(json!("xy"), "impl"), N);
        let kind = |step| json!(with_kind(all.clone(), step)).to_string();
        let (step, want) = (
            json!({ "type": "agent", "agentId": "b", "1": 0 }),
            r#"{"Ok":{"1":0,"type":"agent","agentId":"b","ownerRole":"rev"}}"#,
        );
        assert_eq!(kind(step), want);
        let want = r#"{"Ok":{"0":"a","1":"b","ownerRole":null}}"#;
        assert_eq!(kind(json!("ab")), want);
        let named = |name| agent_named(all.clone(), name, json!("p")).unwrap_or(json!("threw"));
        assert_eq!(named(json!(" b")), "b");
        assert_eq!(named(json!("zz")), UNKNOWN_AGENT_ID);
        assert_eq!(named(json!({ "$undefined": true })), "threw");
    }
}
