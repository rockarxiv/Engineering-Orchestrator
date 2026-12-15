//! The memory a dispatch is given (EO-478, ARCHITECTURE.md, "What an agent is given"): the
//! database half of `memory/selection.ts`, as `memory/dispatchMemory.ts` has it.
//!
//! `deliverMemory` is synchronous when no selection is needed, and otherwise makes one
//! `memory_select` side call inside the run being dispatched. The side call is W7d's (side calls
//! move with the supervisor), so here the delivery is two halves around it: [`deliver_memory`]
//! answers at once, or with the side call to make ([`Delivery::Selecting`]); and
//! [`deliver_selected`] finishes with its answer, reading the entries again as the TypeScript does
//! after its await.

use serde_json::{Map, Value, json};

use crate::core::store::{Outcome, Thrown};
use crate::core::unported::Deps;

use super::container_scope::container_scope_of;
use super::js::{get, is_null, items, length, less, number, strict_eq, text, thrown, truthy};

// recorded-literal: MEMORY_DELIVERED_EVENT from @eo/core
const MEMORY_DELIVERED_EVENT: &str = "memory_delivered";
// recorded-literal: MEMORY_SELECT_TIMEOUT_MS from @eo/core
const MEMORY_SELECT_TIMEOUT_MS: i64 = 20_000;
// recorded-literal: MAX_SELECTED_MEMORIES from @eo/core
const MAX_SELECTED_MEMORIES: usize = 8;

/// `MEMORY_SELECT_SYSTEM` (`memory/selection.ts`): what the selection's small model is told.
pub const MEMORY_SELECT_SYSTEM: &str = "You choose which memory entries an AI agent should be shown before it starts a task.\n\nYou are given the task and a list of memory entries, each with an id. Answer with the ids of the entries that will clearly help with this task — at most 8, and none at all if none clearly will.\n\nBe conservative. An entry helps only where the action will do what the entry is about. The task names its action; in a conversation, the action is what the latest message asks for. Work out what that action will do and match on that, not on words the task and an entry happen to share, nor on what the work is about: an entry about running the test suite helps an action that will run the tests, whether or not the task mentions tests, and does not help an action that reads work already done and judges it, however much the task talks about tests. Leave out an entry that is merely related. The agent can still read every entry with a tool; what you choose is what it reads first.\n\nAnswer only with the ids, exactly as given.";

/// `memoryScopesFor(db, item, { worksInWorkspace })`: the item's project, the workspace its step
/// works in where it works in one, and the container it is filed under.
pub fn memory_scopes_for(deps: Deps<'_>, item: &Value, options: &Value) -> Outcome<Value> {
    let place = deps.ask("skillRunScope", vec![item.clone()])?;
    let mut scopes = Vec::new();
    let project = if is_null(&place, "projectId") {
        None
    } else {
        deps.find(
            "getProject",
            vec![get(&place, "projectId").cloned().unwrap_or(Value::Null)],
        )?
    };
    if let Some(project) = &project {
        scopes.push(
            json!({ "scope": { "kind": "project", "id": project["id"] }, "name": project["name"] }),
        );
    }
    if truthy(options, "worksInWorkspace") && !is_null(&place, "workspaceId") {
        let workspace = deps.find(
            "getWorkspace",
            vec![get(&place, "workspaceId").cloned().unwrap_or(Value::Null)],
        )?;
        if let Some(workspace) = workspace {
            let label = deps.ask("workspaceLabel", vec![workspace.clone()])?;
            scopes.push(
                json!({ "scope": { "kind": "workspace", "id": workspace["id"] }, "name": label }),
            );
        }
    }
    let container = container_scope_of(deps, item)?;
    if project.is_some() && !container.is_null() {
        scopes.push(container);
    }
    Ok(Value::Array(scopes))
}

/// `memoryReadScopes(scopes)`: the scopes as the `eo` server is told them.
pub fn memory_read_scopes(scopes: &Value) -> Value {
    Value::Array(
        items(Some(scopes))
            .iter()
            .map(|info| {
                let mut read = get(info, "scope")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                read.insert(
                    "name".into(),
                    get(info, "name").cloned().unwrap_or(Value::Null),
                );
                Value::Object(read)
            })
            .collect(),
    )
}

fn author_of(comment: &Value, agent_names: &Map<String, Value>) -> Value {
    match text(comment, "authorType") {
        Some("human") => json!("a person"),
        Some("agent") => {
            let named = if truthy(comment, "authorId") {
                text(comment, "authorId").and_then(|id| agent_names.get(id))
            } else {
                None
            };
            named.cloned().unwrap_or_else(|| json!("an agent"))
        }
        Some("engine") => json!("EO"),
        _ => get(comment, "authorType").cloned().unwrap_or(Value::Null),
    }
}

/// `memoryTaskFor(db, item, agent, action, conversation)`: what the selection is told the task
/// is — on a step, the item and the comments since the agent last ran; in a conversation, the
/// latest message.
pub fn memory_task_for(
    deps: Deps<'_>,
    item: &Value,
    agent: &Value,
    action: &str,
    conversation: bool,
) -> Outcome<Value> {
    let item_id = get(item, "id").cloned().unwrap_or(Value::Null);
    let agent_id = get(agent, "id");
    let listed = deps.ask("listCommentsForItem", vec![item_id.clone()])?;
    let comments: Vec<&Value> = items(Some(&listed))
        .iter()
        .filter(|comment| {
            !(text(comment, "authorType") == Some("agent")
                && strict_eq(get(comment, "authorId"), agent_id))
        })
        .collect();
    if conversation {
        let latest = comments
            .iter()
            .rev()
            .find(|comment| text(comment, "authorType") == Some("human"))
            .or_else(|| comments.last());
        let message = latest
            .and_then(|comment| get(comment, "body"))
            .filter(|body| !body.is_null())
            .or_else(|| get(item, "title"))
            .cloned()
            .unwrap_or(Value::Null);
        return Ok(json!({ "kind": "conversation", "latestMessage": message }));
    }
    let runs = deps.ask("listRunsForItem", vec![item_id])?;
    let prior = desktop_supervisor_rs::port::last_run_of(
        runs,
        agent_id.cloned().unwrap_or_else(eo_js::undefined_value),
    )
    .map_err(thrown)?;
    let prior = (!crate::core::unported::is_undefined(&prior) && !prior.is_null()).then_some(prior);
    let since: Vec<&Value> = match &prior {
        Some(run) if !is_null(run, "endedAt") => {
            let ended = number(run, "endedAt");
            let run_id = text(run, "id").unwrap_or_default();
            comments
                .into_iter()
                .filter(|comment| {
                    let at = number(comment, "createdAt");
                    at > ended
                        || (at == ended && less(run_id, text(comment, "id").unwrap_or_default()))
                })
                .collect()
        }
        _ => comments,
    };
    let agents = deps.ask("listAgents", Vec::new())?;
    let mut names = Map::new();
    for listed in items(Some(&agents)) {
        names.insert(
            super::js::string(listed, "id"),
            get(listed, "name").cloned().unwrap_or(Value::Null),
        );
    }
    Ok(json!({
        "kind": "step",
        "title": get(item, "title").cloned().unwrap_or(Value::Null),
        "body": get(item, "body").filter(|body| !body.is_null()).cloned().unwrap_or_else(|| json!("")),
        "action": action,
        "comments": since
            .iter()
            .map(|comment| json!({ "author": author_of(comment, &names), "body": get(comment, "body").cloned().unwrap_or(Value::Null) }))
            .collect::<Vec<_>>(),
    }))
}

/// What a delivery answered at once, or the selection it needs first.
#[derive(Debug, Clone, PartialEq)]
pub enum Delivery {
    /// `{ section, event, choice }`: no selection was needed.
    Delivered(Value),
    /// The `memory_select` side call to make (W7d's), and what [`deliver_selected`] needs back.
    Selecting(Selecting),
}

/// A selection asked for: the side call's request, and the candidates it was asked about.
#[derive(Debug, Clone, PartialEq)]
pub struct Selecting {
    /// `sideCall(request)`'s argument, its schema named (`MemorySelectionSchema`).
    pub request: Value,
    candidates: Vec<Value>,
}

/// `writtenOnItem(entry, item)`: a run on this item wrote the entry (EO-611).
fn written_on_item(entry: &Value, item: &Value) -> bool {
    let source = get(entry, "source").unwrap_or(&Value::Null);
    text(source, "type") == Some("run") && strict_eq(get(source, "itemId"), get(item, "id"))
}

fn active_candidates(deps: Deps<'_>, input: &Value) -> Outcome<Vec<Value>> {
    let scopes: Vec<Value> = items(get(input, "scopes"))
        .iter()
        .map(|info| get(info, "scope").cloned().unwrap_or(Value::Null))
        .collect();
    let item = get(input, "item").unwrap_or(&Value::Null);
    let active = deps.ask("activeMemoriesIn", vec![Value::Array(scopes)])?;
    Ok(items(Some(&active))
        .iter()
        .filter(|entry| !written_on_item(entry, item))
        .cloned()
        .collect())
}

fn last_delivered(deps: Deps<'_>, input: &Value, entries: &[Value]) -> Outcome<Value> {
    let ids: Vec<Value> = entries
        .iter()
        .map(|entry| get(entry, "id").cloned().unwrap_or(Value::Null))
        .collect();
    deps.ask(
        "lastDeliveredAt",
        vec![
            Value::Array(ids),
            get(input, "runId").cloned().unwrap_or(Value::Null),
        ],
    )
}

fn total_chars(entries: &[Value]) -> usize {
    entries
        .iter()
        .map(|entry| text(entry, "body").map_or(0, length))
        .sum()
}

fn finish(input: &Value, choice: Value, current: &[Value]) -> Outcome<Value> {
    let section = desktop_memory_rs::port::render_memory_section(json!({
        "scopes": get(input, "scopes").cloned().unwrap_or(Value::Null),
        "candidates": current,
        "choice": choice,
        "now": get(input, "now").cloned().unwrap_or(Value::Null),
    }))
    .map_err(thrown)?;
    let mut event = json!({
        "type": MEMORY_DELIVERED_EVENT,
        "entryIds": items(get(&choice, "delivered")).iter().map(|entry| get(entry, "id").cloned().unwrap_or(Value::Null)).collect::<Vec<_>>(),
        "candidateCount": current.len(),
        "mode": choice["mode"],
        "selectionRan": choice["selectionRan"],
        "reason": choice["reason"],
    });
    if let Some(ordering) =
        get(&choice, "ordering").filter(|ordering| eo_js::Js::of(ordering).truthy())
    {
        event["ordering"] = ordering.clone();
    }
    Ok(json!({ "section": section, "event": event, "choice": choice }))
}

/// `deliverMemory(input)`, up to the selection: what a dispatch is given when nothing has to be
/// chosen (no candidates, or all of them within the threshold), else the side call to make.
pub fn deliver_memory(deps: Deps<'_>, input: &Value) -> Outcome<Delivery> {
    let candidates = active_candidates(deps, input)?;
    let threshold = number(input, "thresholdChars");
    if candidates.is_empty() {
        let choice =
            json!({ "delivered": [], "mode": "none", "selectionRan": false, "reason": null });
        return finish(input, choice, &candidates).map(Delivery::Delivered);
    }
    #[expect(clippy::cast_precision_loss, reason = "a count of characters")]
    if total_chars(&candidates) as f64 <= threshold {
        let choice = json!({ "delivered": candidates, "mode": "all", "selectionRan": false, "reason": null });
        return finish(input, choice, &candidates).map(Delivery::Delivered);
    }
    let scopes = get(input, "scopes").cloned().unwrap_or(Value::Null);
    let project_id = items(Some(&scopes))
        .iter()
        .find(|info| get(info, "scope").and_then(|scope| text(scope, "kind")) == Some("project"))
        .and_then(|info| {
            get(info, "scope")
                .and_then(|scope| get(scope, "id"))
                .cloned()
        })
        .unwrap_or(Value::Null);
    let item = get(input, "item").cloned().unwrap_or(Value::Null);
    let task = memory_task_for(
        deps,
        &item,
        get(input, "agent").unwrap_or(&Value::Null),
        text(input, "action").unwrap_or_default(),
        truthy(input, "conversation"),
    )?;
    let selection =
        desktop_memory_rs::port::selection_input(task, Value::Array(candidates.clone()), scopes)
            .map_err(thrown)?;
    let request = json!({
        "purpose": "memory_select",
        "backend": get(input, "backend").cloned().unwrap_or(Value::Null),
        "schema": "MemorySelectionSchema",
        "system": MEMORY_SELECT_SYSTEM,
        "input": selection,
        "itemId": get(&item, "id").cloned().unwrap_or(Value::Null),
        "projectId": project_id,
        "timeoutMs": MEMORY_SELECT_TIMEOUT_MS,
        "insideRunId": get(input, "runId").cloned().unwrap_or(Value::Null),
    });
    Ok(Delivery::Selecting(Selecting {
        request,
        candidates,
    }))
}

/// The rest of `deliverMemory(input)` once the side call answered (`SideCallResult`), or threw:
/// the selection's choice, then the entries read again and the delivery held to them as they are
/// now (EO-478 review).
pub fn deliver_selected(
    deps: Deps<'_>,
    input: &Value,
    selecting: Selecting,
    answer: Outcome<Value>,
) -> Outcome<Value> {
    let threshold = number(input, "thresholdChars");
    let candidates = selecting.candidates;
    // `selectAmong`: a throw is a failed call, and a failed call a fallback.
    let answer = match answer {
        Ok(answer) => answer,
        Err(Thrown(message)) => json!({ "ok": false, "reason": "error", "message": message }),
    };
    let chosen = if truthy(&answer, "ok") {
        let ids: Vec<&Value> = get(&answer, "value")
            .map(|value| items(get(value, "ids")))
            .unwrap_or_default()
            .iter()
            .take(MAX_SELECTED_MEMORIES)
            .collect();
        let delivered: Vec<Value> = candidates
            .iter()
            .filter(|entry| ids.iter().any(|id| strict_eq(Some(id), get(entry, "id"))))
            .take(MAX_SELECTED_MEMORIES)
            .cloned()
            .collect();
        json!({ "delivered": delivered, "mode": "selected", "selectionRan": true, "reason": null })
    } else {
        let delivered = fallback_within(deps, input, &candidates, threshold)?;
        json!({
            "delivered": delivered,
            "mode": "fallback",
            "selectionRan": false,
            "reason": format!("{}: {}", super::js::string(&answer, "reason"), super::js::string(&answer, "message")),
            "ordering": "recently_delivered",
        })
    };
    let current = active_candidates(deps, input)?;
    let delivered: Vec<Value> = if text(&chosen, "mode") == Some("fallback") {
        fallback_within(deps, input, &current, threshold)?
    } else {
        items(get(&chosen, "delivered"))
            .iter()
            .filter_map(|picked| {
                current
                    .iter()
                    .find(|entry| strict_eq(get(entry, "id"), get(picked, "id")))
                    .cloned()
            })
            .collect()
    };
    let mut choice = chosen;
    choice["delivered"] = Value::Array(delivered);
    finish(input, choice, &current)
}

fn fallback_within(
    deps: Deps<'_>,
    input: &Value,
    entries: &[Value],
    threshold: f64,
) -> Outcome<Vec<Value>> {
    let delivered = last_delivered(deps, input, entries)?;
    desktop_memory_rs::port::fallback_within(Value::Array(entries.to_vec()), delivered, threshold)
        .map_err(thrown)
}
