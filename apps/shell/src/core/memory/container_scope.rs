//! A container's memory scope (EO-596, ARCHITECTURE.md §7.5), as `memory/containerScope.ts` has
//! it: what is true only while the work filed under one container item is in progress. Asked of
//! the item type's container flag and the item's parent, never of a type's word (invariant 13).

use serde_json::{Value, json};

use crate::core::store::Outcome;
use crate::core::unported::Deps;

use super::js::{get, is_null, items, js_number, map_get, number, set_has, thrown, truthy};

/// `containerScopeOf(db, item)`: the container scope a run on this item is given, where its parent
/// is a container item on a project; `null` otherwise.
pub fn container_scope_of(deps: Deps<'_>, item: &Value) -> Outcome<Value> {
    let parent_id = match get(item, "parentId") {
        Some(Value::Null) => return Ok(Value::Null),
        Some(Value::String(id)) => id.clone(),
        _ => return Ok(Value::Null),
    };
    let Some(parent) = deps.get_item(&parent_id)? else {
        return Ok(Value::Null);
    };
    if !truthy(&parent, "container") || is_null(&parent, "projectId") {
        return Ok(Value::Null);
    }
    let name = core_memory_rs::port::container_scope_name(parent.clone()).map_err(thrown)?;
    Ok(json!({ "scope": { "kind": "container", "id": parent["id"] }, "name": name }))
}

/// `containerWorkFinishedAt(db, containerId)`: the moment the last of the items filed under the
/// container arrived on its terminal step; `null` while any is unfinished, or none is filed.
pub fn container_work_finished_at(deps: Deps<'_>, container_id: &str) -> Outcome<Value> {
    let children = deps.ask("listChildItemsIncludingArchived", vec![json!(container_id)])?;
    let children = items(Some(&children));
    if children.is_empty() {
        return Ok(Value::Null);
    }
    let finished = deps.ask("finishedItemIds", vec![Value::Array(children.to_vec())])?;
    if children
        .iter()
        .any(|child| !set_has(Some(&finished), get(child, "id").unwrap_or(&Value::Null)))
    {
        return Ok(Value::Null);
    }
    let ids: Vec<Value> = children
        .iter()
        .map(|child| get(child, "id").cloned().unwrap_or(Value::Null))
        .collect();
    let entered = deps.ask("stepEntryTimes", vec![Value::Array(ids)])?;
    let latest = children
        .iter()
        .map(|child| {
            map_get(Some(&entered), get(child, "id").unwrap_or(&Value::Null)).map_or_else(
                || number(child, "updatedAt"),
                |at| eo_js::Js::of(at).to_number(),
            )
        })
        .fold(f64::NEG_INFINITY, |max, at| {
            if at.is_nan() || max.is_nan() {
                f64::NAN
            } else {
                max.max(at)
            }
        });
    Ok(js_number(latest))
}

/// `containerOfScope(db, containerId)`: the container item a container scope names, where it is
/// one.
pub fn container_of_scope(deps: Deps<'_>, container_id: &str) -> Outcome<Value> {
    Ok(match deps.get_item(container_id)? {
        Some(item) if truthy(&item, "container") => item,
        _ => Value::Null,
    })
}
