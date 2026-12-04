//! `items:decide` (`ipc/domainCommands.ts`'s `decideItemChecked` and `decideItem`, EO-310): a
//! person, or the system agent standing in for them on a trial item (EO-585), pressing one of the
//! results a human step declares. The route says where it goes, resolved as an agent's verdict is
//! (`ipc/decisions.ts`'s `resolveDecisionRoute`); every refusal is settled before anything is
//! written; the person's words go in before the transition; and only `transitionItem` writes the
//! step (invariant 1).
//!
//! Approving a suggestion (EO-331, an `eo:pipeline_change` item) applies its document and
//! publishes the pipeline, which is the backend's pipeline transfer and publish: whether it can be
//! (`suggestionRefusal`, before the route) and the publish (`settleSuggestion`, after the person's
//! words and before the move) are asked of the pack as `suggestions.*` (F1b), at the points the
//! TypeScript asks them (`SuggestionDoors`); the core's own pack answers both since W8 C4a
//! (`pipelines::suggestions`), so nothing waits on Node between the comment and the transition. Sending one back, which writes nothing
//! but the comment addressed to its author (`suggestionMentions`), asks neither.

use serde_json::{Value, json};

use super::checks::{Acting, Decide};
use super::commands::{active_run, field, item_or_throw, text};
use super::live::{Doors, LiveSupervisor};
use super::moves::{item_entry_refusal, served_door};
use crate::core::repo::{self, StoreUnported, Unwired};
use crate::core::store::sql::{bound, first, js};
use crate::core::store::{Outcome, Store, Thrown, comments, transitions};
use crate::core::supervisor::seams::Pack;
use crate::core::trials::on_behalf::{acting_agent_for, stand_in_body};
use crate::core::unported::Deps;

/// `decide.ts`'s `decisionRefusal`, the gated port (CORE.md rule 6: used, not rewritten),
/// included by path as `record/gated.rs` includes its ports.
#[allow(dead_code, unused, clippy::all, clippy::pedantic, clippy::unwrap_used)]
#[path = "../../../../../rust/decide-rs/src/port.rs"]
mod decide_port;

/// `SUGGESTION_PACK_SLUG`, `SUGGESTION_ITEM_TYPE_SLUG` and `SUGGESTION_APPROVED`
/// (`packages/core/src/suggestions.ts`).
const SUGGESTION_PACK_SLUG: &str = "eo";
const SUGGESTION_ITEM_TYPE_SLUG: &str = "pipeline_change";
const SUGGESTION_APPROVED: &str = "approved";

/// `USER_ATTENTION_TARGET` and `TERMINAL_TARGET` (`packages/core`): the two route sentinels.
const USER_ATTENTION_TARGET: &str = "user_attention";
const TERMINAL_TARGET: &str = "terminal";

fn refuse(problem: String) -> Value {
    json!({
        "decided": false,
        "toStepId": null,
        "toStepName": null,
        "toPipelineId": null,
        "commentId": null,
        "problem": problem,
    })
}

/// `getItemForSuggestion(db, item.id) !== null`: the item is one of the record's suggestions.
fn is_suggestion(store: &Store, item: &Value) -> Outcome<bool> {
    let Value::String(type_id) = field(item, "typeId") else {
        return Ok(false);
    };
    let row = store.read(|connection| {
        first(
            connection,
            "SELECT pack_slug, slug FROM item_types WHERE item_types.id = ?1",
            &[bound(type_id)],
        )
    })?;
    Ok(row.is_some_and(|row| {
        js(&row[0]) == json!(SUGGESTION_PACK_SLUG)
            && js(&row[1]) == json!(SUGGESTION_ITEM_TYPE_SLUG)
    }))
}

/// `handOffTargets(db, item, step, routes)` (EO-58, EO-327): the steps of other pipelines this
/// decision may land on — the ones another pipeline has, and for an item on an older version the
/// retired ones its own routes still name.
fn hand_off_targets(
    store: &Store,
    item: &Value,
    step: &Value,
    routes: &[Value],
) -> Outcome<Vec<Value>> {
    let pipeline_id = text(field(step, "pipelineId"));
    let mut current = crate::core::roles::pipeline_judgements::list_steps_elsewhere(
        store,
        &pipeline_id,
        field(item, "projectId"),
    )?;
    let Some(bound_graph) =
        store.read(|connection| repo::versions::bound_graph_for_item(connection, item))?
    else {
        return Ok(current);
    };
    let mut known: Vec<Value> = current
        .iter()
        .chain(
            field(&bound_graph, "steps")
                .as_array()
                .into_iter()
                .flatten(),
        )
        .map(|candidate| field(candidate, "id").clone())
        .collect();
    let mut retired = Vec::new();
    for route in routes {
        let target = field(route, "target");
        if known.contains(target)
            || target == &json!(TERMINAL_TARGET)
            || target == &json!(USER_ATTENTION_TARGET)
        {
            continue;
        }
        known.push(target.clone());
        let found =
            store.read(|connection| repo::pipelines::get_step(connection, &text(target)))?;
        if let Some(found) = found
            && field(&found, "pipelineId") != field(step, "pipelineId")
        {
            retired.push(found);
        }
    }
    current.extend(retired);
    Ok(current)
}

/// `resolveDecisionRoute(db, item, step, resultKey)` (EO-310): `resolveRoute` over the item's own
/// version's graph, as an agent's verdict is resolved.
fn resolve_decision_route(
    store: &Store,
    item: &Value,
    step: &Value,
    result_key: &str,
) -> Outcome<Value> {
    let graph = store.read(|connection| repo::versions::graph_for_item(connection, item))?;
    let routes = field(&graph, "routes")
        .as_array()
        .cloned()
        .unwrap_or_default();
    let elsewhere = hand_off_targets(store, item, step, &routes)?;
    routing_rs::port::resolve_route(json!({
        "step": step,
        "steps": field(&graph, "steps"),
        "routes": routes,
        "result": result_key,
        "stepsElsewhere": elsewhere,
    }))
    .map_err(Thrown)
}

/// `decideItem` (EO-310, EO-585, EO-610, EO-736), one run of the door
/// (`decideItemChecked` runs it until its module entry rules have their verdicts).
pub async fn decide_item(
    store: &Store,
    supervisor: &dyn LiveSupervisor,
    doors: &dyn Doors,
    pack: &dyn Pack,
    input: &Decide,
) -> Outcome<Value> {
    let item_id = input.item_id.as_str();
    let item = item_or_throw(store, item_id)?;

    // `actingAgentFor`: the system agent pressing it, checked against the database.
    let stand_in = acting_agent_for(
        Deps::new(store, &StoreUnported::new(store, &Unwired)),
        input.acting_agent_id.as_ref().map(|id| json!(id)).as_ref(),
    )?;
    if let Some(problem) = stand_in.get("problem") {
        return Ok(refuse(text(problem)));
    }
    let agent = field(&stand_in, "agent").clone();
    // `refusedOnGroupStep`: asked only of a request a door stamped, which the core never is;
    // its `actingCaller` reads the local person, except for a stand-in on a trial item.
    if input.acting != Acting::Absent {
        return Err(served_door("items:decide"));
    }
    if agent.is_null() || field(&item, "trialAt").is_null() {
        super::moves::local_person_id(store)?;
    }

    let step = store.read(|connection| repo::versions::step_for_item(connection, &item))?;
    let mut judged = serde_json::Map::new();
    if let Some(step) = &step {
        judged.insert("step".into(), step.clone());
    }
    judged.insert("resultKey".into(), json!(input.result_key));
    judged.insert("comment".into(), json!(input.comment));
    if let Some(refusal) = decide_port::decision_refusal(Value::Object(judged)).map_err(Thrown)? {
        return Ok(refuse(refusal));
    }
    let Some(step) = step else {
        return Err(Thrown(
            "decisionRefusal let a decision through on no step".into(),
        ));
    };
    let Some(decided) = field(&step, "results").as_array().and_then(|results| {
        results
            .iter()
            .find(|result| field(result, "key") == &json!(input.result_key))
            .cloned()
    }) else {
        return Err(Thrown(
            "decisionRefusal let through a key the step does not declare".into(),
        ));
    };

    let active = active_run(store, item_id)?;
    if supervisor.item_lock_held(item_id) || active.is_some() {
        return Ok(refuse(
            "An agent is working on this item right now, and deciding would move it out from under that run. Wait for it to \
             finish, or cancel it, and decide again. Nothing has changed."
                .into(),
        ));
    }

    // A suggestion is decided like anything else, and approving one publishes (EO-331): asked
    // before the route and before any write, so a change EO cannot apply is a refusal on the
    // button.
    let suggestion = is_suggestion(store, &item)?;
    let approving = suggestion && input.result_key == SUGGESTION_APPROVED;
    if approving {
        let unpublishable = pack
            .call(
                "suggestions",
                "refusal",
                json!({ "itemId": item_id, "resultKey": input.result_key }),
                None,
            )
            .await
            .map_err(Thrown)?;
        if let Value::String(unpublishable) = unpublishable {
            return Ok(refuse(unpublishable));
        }
    }

    let outcome = resolve_decision_route(store, &item, &step, &input.result_key)?;
    let kind = field(&outcome, "kind")
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if kind == "step" {
        let refused = item_entry_refusal(
            store,
            doors,
            "route",
            &item,
            &text(field(&outcome, "pipelineId")),
            &text(field(&outcome, "stepId")),
        )?;
        if let Some(refused) = refused {
            return Ok(refuse(refused));
        }
    }
    let label = text(field(&decided, "label"));
    if kind == "user_attention" {
        return Ok(refuse(format!(
            "\"{label}\" is routed to a person's attention, which is where this item already is — taking it would leave \
             the item exactly where it stands. Ask the assistant to point that result at a step. Nothing has changed."
        )));
    }
    if kind != "step" {
        let why = if field(&outcome, "reason") == &json!("no_terminal") {
            "it finishes the pipeline, and no step is marked terminal"
        } else {
            "nothing routes it out of this step"
        };
        return Ok(refuse(format!(
            "\"{label}\" has nowhere to go: {why}. Ask the assistant to route it. Nothing has changed."
        )));
    }

    // `actingCaller(db, undefined)`: the local person, whose row must be there.
    let person = super::moves::local_person_id(store)?;
    let note = crate::ported::js_trim(&input.comment).to_owned();
    // `suggestionMentions`: a send-back reaches the suggestion's author, unless that is the
    // person deciding.
    let audience = match field(&item, "createdBy") {
        Value::String(author) if suggestion && *author != person => {
            vec![json!({ "type": "human", "personId": author })]
        }
        _ => Vec::new(),
    };
    let body = if agent.is_null() {
        note
    } else {
        let said = if note.is_empty() {
            format!("Decided \"{label}\".")
        } else {
            note
        };
        stand_in_body(&item, &said, "decided")
    };
    let comment_id = if body.is_empty() {
        Value::Null
    } else {
        let author = if agent.is_null() {
            json!({ "type": "human" })
        } else {
            json!({ "type": "agent", "agentId": field(&agent, "id") })
        };
        let kind = if field(&decided, "tone") == &json!("success") {
            "approval"
        } else {
            "rejection"
        };
        let mut posted = json!({ "itemId": item_id, "author": author, "kind": kind, "body": body });
        if !audience.is_empty() {
            posted["mentions"] = Value::Array(audience);
        }
        field(&comments::post_comment(store, &posted)?, "id").clone()
    };

    // What approving one does, after the person's words and before the move: the document
    // applied and published (`settleSuggestion`).
    if approving {
        pack.call(
            "suggestions",
            "settle",
            json!({ "itemId": item_id, "resultKey": input.result_key }),
            None,
        )
        .await
        .map_err(Thrown)?;
    }

    let to_step_id = text(field(&outcome, "stepId"));
    let to_step = store.read(|connection| repo::pipelines::get_step(connection, &to_step_id))?;
    let reason = if agent.is_null() {
        format!("decided \"{label}\"")
    } else {
        format!("decided \"{label}\" on the person's behalf")
    };
    transitions::transition_item(
        store,
        &json!({
            "itemId": item_id,
            "toStepId": to_step_id,
            "toPipelineId": field(&outcome, "pipelineId"),
            "resultKey": input.result_key,
            "actor": if agent.is_null() { json!("human") } else { field(&agent, "id").clone() },
            "reason": reason,
        }),
    )?;
    supervisor.notify_state_change(None);
    store.push("items:changed", json!({ "itemId": item_id }));
    Ok(json!({
        "decided": true,
        "toStepId": to_step_id,
        "toStepName": to_step.map_or(Value::Null, |step| field(&step, "name").clone()),
        "toPipelineId": field(&outcome, "pipelineId"),
        "commentId": comment_id,
        "problem": null,
    }))
}
